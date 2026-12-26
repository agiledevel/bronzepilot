import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { parse } from "yaml";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { isRecord } from "./lib/validation.ts";
import { renderChecksums } from "./lib/artifacts.ts";
import { requiredAssetExtensions } from "./lib/release.ts";

const revision = "0123456789abcdef0123456789abcdef01234567";
let root: string;
function record(value: unknown): Record<string, unknown> {
  if (!isRecord(value)) throw new Error("Expected a workflow mapping.");
  return value;
}
function workflow(path: string): Record<string, unknown> {
  return record(parse(readFileSync(path, "utf8")));
}
function job(document: Record<string, unknown>, name: string): Record<string, unknown> {
  return record(record(document.jobs)[name]);
}
function steps(value: Record<string, unknown>): Record<string, unknown>[] {
  if (!Array.isArray(value.steps)) throw new Error("Expected workflow steps.");
  return value.steps.map((step: unknown) => record(step));
}
function runDraft(uploadFail = false): { status: number | null; output: string } {
  const draft = job(workflow(".github/workflows/release.yml"), "draft");
  const commands = steps(draft).flatMap((step) => (typeof step.run === "string" ? [step.run] : []));
  if (commands.length === 0) throw new Error("The draft has no shell steps.");
  const script = commands.map((command) => `set -euo pipefail\n${command}`).join("\n");
  const result = spawnSync("bash", ["-e", "-o", "pipefail", "-c", script], {
    cwd: root,
    encoding: "utf8",
    timeout: 10_000,
    maxBuffer: 65_536,
    env: {
      PATH: `${join(root, "bin")}:${process.env.PATH ?? ""}`,
      HOME: root,
      RUNNER_TEMP: root,
      RELEASE_TAG: "v0.1.0",
      RELEASE_SHA: revision,
      RELEASE_REVISION: revision,
      RELEASE_VERSION: "0.1.0",
      GITHUB_OUTPUT: join(root, "github-output"),
      TEST_UPLOAD_FAIL: uploadFail ? "1" : "0",
    },
  });
  if (result.error !== undefined) throw result.error;
  return { status: result.status, output: `${result.stdout}${result.stderr}` };
}
type BoundaryFiles = { readonly staging: string; readonly list: string };

/** Runs only the local shell steps, with a test mutation immediately before the final step. */
function runAtWriteBoundary(mutate: (files: BoundaryFiles) => void): {
  status: number | null;
  output: string;
} {
  const draft = job(workflow(".github/workflows/release.yml"), "draft");
  const commands = steps(draft).flatMap((step) => (typeof step.run === "string" ? [step.run] : []));
  const last = commands.at(-1);
  if (commands.length < 2 || last === undefined) {
    throw new Error("Expected separate preparation and local publisher steps.");
  }
  const run = (script: string) => {
    const result = spawnSync("bash", ["-e", "-o", "pipefail", "-c", script], {
      cwd: root,
      encoding: "utf8",
      timeout: 10_000,
      maxBuffer: 65_536,
      env: {
        PATH: `${join(root, "bin")}:${process.env.PATH ?? ""}`,
        HOME: root,
        RUNNER_TEMP: root,
        RELEASE_TAG: "v0.1.0",
        RELEASE_SHA: revision,
        RELEASE_REVISION: revision,
        RELEASE_VERSION: "0.1.0",
        GITHUB_OUTPUT: join(root, "github-output"),
      },
    });
    if (result.error !== undefined) throw result.error;
    return { status: result.status, output: `${result.stdout}${result.stderr}` };
  };
  const prepared = run(
    commands
      .slice(0, -1)
      .map((command) => `set -euo pipefail\n${command}`)
      .join("\n"),
  );
  if (prepared.status !== 0) throw new Error(`Preparation failed: ${prepared.output}`);
  expect(calls()).toEqual([]);
  const entries = readdirSync(root, { withFileTypes: true });
  const directories = entries.filter(
    (entry) => entry.isDirectory() && existsSync(join(root, entry.name, "SHA256SUMS.txt")),
  );
  if (directories.length !== 1 || directories[0] === undefined)
    throw new Error("Expected one staged manifest.");
  const staging = join(root, directories[0].name);
  const lists = entries.filter(
    (entry) =>
      entry.isFile() && readFileSync(join(root, entry.name), "utf8").includes("SHA256SUMS.txt"),
  );
  if (lists.length > 1) throw new Error("Ambiguous attachment list.");
  const list = join(root, lists[0]?.name ?? "unused-attachment-list.txt");
  mutate({ staging, list });
  expect(calls()).toEqual([]);
  return run(last);
}

/** Rebuilds the manifest from its current membership and staged bytes for coordinated-fault tests. */
function refreshManifest(staging: string, extra?: string): void {
  const path = join(staging, "SHA256SUMS.txt");
  const names = readFileSync(path, "utf8")
    .trimEnd()
    .split("\n")
    .map((line) => line.slice(66));
  if (extra !== undefined) names.push(extra);
  names.sort();
  writeFileSync(
    path,
    names
      .map(
        (name) =>
          `${createHash("sha256")
            .update(readFileSync(join(staging, name)))
            .digest("hex")}  ${name}\n`,
      )
      .join(""),
  );
}

/** Records the independent checker invocation; optionally fails before the fake publisher. */
function installChecksumProbe(fail: boolean): void {
  const path = join(root, "bin", "sha256sum");
  writeFileSync(
    path,
    `#!/bin/sh\nprintf '%s\\n' "$PWD" "$@" > "$RUNNER_TEMP/check-observation"\nif [ -f "$RUNNER_TEMP/calls.jsonl" ]; then exit 91; fi\n${fail ? "exit 17" : 'exec /usr/bin/sha256sum "$@"'}\n`,
  );
  chmodSync(path, 0o755);
}

/** Records a checker call without reading a manifest or invoking a real checksum tool. */
function installOrderingProbe(fail: boolean): void {
  const path = join(root, "bin", "sha256sum");
  writeFileSync(
    path,
    `#!/bin/sh\nprintf '%s\\n' "$PWD" "$@" > "$RUNNER_TEMP/ordering-observation"\nexit ${fail ? "17" : "0"}\n`,
  );
  chmodSync(path, 0o755);
}

function calls(): string[][] {
  const path = join(root, "calls.jsonl");
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .trim()
    .split("\n")
    .map((line) => {
      const value: unknown = JSON.parse(line);
      if (!Array.isArray(value) || !value.every((item: unknown) => typeof item === "string"))
        throw new Error("Invalid captured arguments.");
      return value;
    });
}
function fixture(): void {
  rmSync(root, { recursive: true, force: true });
  mkdirSync(root);
  mkdirSync(join(root, "bin"));
  mkdirSync(join(root, "docs"));
  mkdirSync(join(root, "release-assets"));
  mkdirSync(join(root, ".github", "release-targets"), { recursive: true });
  symlinkSync(resolve("scripts"), join(root, "scripts"), "dir");
  writeFileSync(join(root, "docs", "release-preview.md"), "Preview scope\n");
  writeFileSync(join(root, "release-notes.md"), "Synthetic notes\n");
  writeFileSync(join(root, ".github", "release-targets", "0.1.0.txt"), "x86_64-pc-windows-msvc\n");
  const gh = join(root, "bin", "gh");
  writeFileSync(
    gh,
    `#!${process.execPath}\nimport { appendFileSync } from "node:fs";\nappendFileSync("calls.jsonl", JSON.stringify(process.argv.slice(2)) + "\\n");\nprocess.exit(process.env.TEST_UPLOAD_FAIL === "1" ? 17 : 0);\n`,
  );
  chmodSync(gh, 0o755);
  for (const target of [
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
  ]) {
    const directory = join(root, "release-assets", `release-${target}`);
    mkdirSync(directory);
    const installers = requiredAssetExtensions(target).map((extension) => {
      const file = `${target}-synthetic${extension}`;
      const contents = `synthetic ${file}`;
      writeFileSync(join(directory, file), contents);
      return {
        file,
        bytes: Buffer.byteLength(contents),
        sha256: createHash("sha256").update(contents).digest("hex"),
      };
    });
    writeFileSync(join(directory, `${target}-SHA256SUMS.txt`), renderChecksums(installers));
    writeFileSync(
      join(directory, `${target}-provenance.json`),
      `${JSON.stringify({
        schemaVersion: 1,
        mode: "release",
        target,
        source: {
          repository: "agiledevel/bronzepilot",
          revision,
          version: "0.1.0",
          ref: "refs/tags/v0.1.0",
          event: "push",
        },
        workflow: {
          name: "Release preview",
          path: "agiledevel/bronzepilot/.github/workflows/release.yml@refs/heads/main",
          runId: "1",
          runAttempt: "1",
          serverUrl: "https://github.com",
        },
        build: {
          buildIdentity: revision,
          releaseConfig: ".github/tauri.release.conf.json",
          releaseConfigSha256: "a".repeat(64),
          tauriConfigSha256: "b".repeat(64),
          applicationSha256: "c".repeat(64),
          helperSha256: "d".repeat(64),
        },
        installers,
      })}\n`,
    );
  }
}
beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "bronzepilot-draft-workflow-"));
  fixture();
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

describe("release workflow boundaries", () => {
  it("keeps full gates, immutable source flow, isolated downloads and four-target builds", () => {
    const release = workflow(".github/workflows/release.yml");
    const source = job(release, "source");
    const draft = job(release, "draft");
    const triggers = record(release.on);
    expect(record(triggers.push).tags).toEqual(["v*"]);
    expect(record(record(record(triggers.workflow_dispatch).inputs).tag).required).toBe(true);
    expect(record(release.permissions).contents).toBe("read");
    expect(record(draft.permissions).contents).toBe("write");
    expect(job(release, "assets").needs).toBe("source");
    expect(draft.needs).toEqual(["source", "qa", "security", "native", "assets"]);
    expect(draft["timeout-minutes"]).toBe(10);
    expect(source["timeout-minutes"]).toBe(10);
    for (const name of ["qa", "security", "native", "assets"]) {
      expect(record(job(release, name).with).revision).toBe("${{ needs.source.outputs.revision }}");
    }
    const draftSteps = steps(draft);
    const download = draftSteps.find(
      (step) => typeof step.uses === "string" && step.uses.startsWith("actions/download-artifact@"),
    );
    expect(download?.uses).toBe(
      "actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333",
    );
    expect(
      steps(source).some(
        (step) => step.uses === "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
      ),
    ).toBe(true);
    expect(
      draftSteps.some(
        (step) => step.uses === "orhun/git-cliff-action@a9a95522b26fe6403f7bb24031f21fb573d0f5ff",
      ),
    ).toBe(true);
    expect(record(download?.with).pattern).toBe("release-*");
    expect(record(download?.with)["merge-multiple"]).not.toBe(true);
    expect(
      draftSteps.some(
        (step) =>
          typeof step.uses === "string" &&
          step.uses.startsWith("actions/setup-node@") &&
          record(step.with)["node-version-file"] === ".node-version",
      ),
    ).toBe(true);
    const sourceText = JSON.stringify(source);
    const draftText = JSON.stringify(draft);
    expect(sourceText).toContain("draft-assets");
    expect(sourceText.indexOf("draft-assets")).toBeGreaterThan(
      sourceText.indexOf("release-metadata.ts"),
    );
    expect(draftText).toContain("draft-assets");
    expect(sourceText).toContain("${{ inputs.tag || github.ref_name }}");
    expect(draftText).toContain("${{ needs.source.outputs.revision }}");
    expect(draftText).not.toContain("release-assets/*");
    expect(draftText).not.toContain("continue-on-error");
    const build = job(workflow(".github/workflows/build-assets.yml"), "assets");
    const matrix = record(record(build.strategy).matrix);
    if (!Array.isArray(matrix.include)) throw new Error("Missing shared build matrix.");
    expect(matrix.include.map((entry: unknown) => String(record(entry).target)).sort()).toEqual([
      "aarch64-apple-darwin",
      "x86_64-apple-darwin",
      "x86_64-pc-windows-msvc",
      "x86_64-unknown-linux-gnu",
    ]);
    const native = job(workflow(".github/workflows/native.yml"), "native");
    const nativeMatrix = JSON.stringify(record(record(native.strategy).matrix));
    for (const runner of ["ubuntu-22.04", "macos-15", "macos-15-intel", "windows-2022"])
      expect(nativeMatrix).toContain(runner);
    expect(record(job(release, "native").with).system).toBeUndefined();
    const qualification = workflow(".github/workflows/qualification.yml");
    expect(record(qualification.permissions).contents).toBe("read");
    expect(JSON.stringify(qualification)).not.toContain("gh release create");
  });

  it("uploads exactly the verified selected attachments with draft flags and the staged notes", () => {
    const result = runDraft();
    if (result.status !== 0) throw new Error(`Draft failed: ${result.output}`);
    const recorded = calls();
    expect(recorded).toHaveLength(1);
    const args = recorded[0] ?? [];
    expect(args.slice(0, 3)).toEqual(["release", "create", "v0.1.0"]);
    for (const flag of [
      "--verify-tag",
      "--draft",
      "--prerelease",
      "--target",
      revision,
      "--notes-file",
    ])
      expect(args).toContain(flag);
    const notesIndex = args.indexOf("--notes-file");
    const notes = args[notesIndex + 1];
    if (notes === undefined) throw new Error("Missing release notes path.");
    expect(readFileSync(resolve(root, notes), "utf8")).toBe("Preview scope\nSynthetic notes\n");
    const firstFlag = args.findIndex((arg) => arg.startsWith("--"));
    expect(firstFlag).toBeGreaterThan(3);
    const attachments = args.slice(3, firstFlag);
    expect(attachments.map((arg) => arg.split("/").at(-1) ?? "").sort()).toEqual(
      [
        "CHANGELOG.md",
        "SHA256SUMS.txt",
        "x86_64-pc-windows-msvc-SHA256SUMS.txt",
        "x86_64-pc-windows-msvc-provenance.json",
        "x86_64-pc-windows-msvc-synthetic.exe",
      ].sort(),
    );
  });

  it("publishes only the exact selected names and verified notes at the write boundary", () => {
    const result = runAtWriteBoundary(() => {});
    if (result.status !== 0) throw new Error(`Local publisher failed: ${result.output}`);
    const recorded = calls();
    expect(recorded).toHaveLength(1);
    const args = recorded[0] ?? [];
    const flag = args.findIndex((arg) => arg.startsWith("--"));
    expect(flag).toBeGreaterThan(3);
    expect(
      args
        .slice(3, flag)
        .map((arg) => basename(arg))
        .sort(),
    ).toEqual(
      [
        "CHANGELOG.md",
        "SHA256SUMS.txt",
        "x86_64-pc-windows-msvc-SHA256SUMS.txt",
        "x86_64-pc-windows-msvc-provenance.json",
        "x86_64-pc-windows-msvc-synthetic.exe",
      ].sort(),
    );
    const notes = args[args.indexOf("--notes-file") + 1];
    if (notes === undefined) throw new Error("Missing notes argument.");
    expect(readFileSync(resolve(root, notes), "utf8")).toBe("Preview scope\nSynthetic notes\n");
  });

  it("checks that the synthetic checksum probe records its directory and propagates failure", () => {
    const directory = join(root, "checksum-control");
    mkdirSync(directory);
    const bytes = "synthetic checksum control\n";
    writeFileSync(join(directory, "sample.txt"), bytes);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    writeFileSync(join(directory, "SHA256SUMS.txt"), `${sha256}  sample.txt\n`);
    const invoke = () =>
      spawnSync(join(root, "bin", "sha256sum"), ["--check", "SHA256SUMS.txt"], {
        cwd: directory,
        encoding: "utf8",
        timeout: 10_000,
        maxBuffer: 65_536,
        env: { RUNNER_TEMP: root, PATH: process.env.PATH ?? "" },
      });
    installChecksumProbe(false);
    const valid = invoke();
    expect(valid.error).toBeUndefined();
    expect(valid.status).toBe(0);
    expect(readFileSync(join(root, "check-observation"), "utf8").split("\n")).toEqual([
      directory,
      "--check",
      "SHA256SUMS.txt",
      "",
    ]);
    installChecksumProbe(true);
    const rejected = invoke();
    expect(rejected.error).toBeUndefined();
    expect(rejected.status).toBe(17);
    expect(calls()).toEqual([]);
  });

  it("runs the independent checksum check in staging before the fake publisher", () => {
    let staging = "";
    const result = runAtWriteBoundary((files) => {
      staging = files.staging;
      installChecksumProbe(false);
    });
    const observation = join(root, "check-observation");
    expect(existsSync(observation)).toBe(true);
    const lines = readFileSync(observation, "utf8").trimEnd().split("\n");
    expect(lines[0]).toBe(staging);
    expect(lines).toContain("SHA256SUMS.txt");
    expect(lines.some((arg) => arg === "--check" || arg === "-c")).toBe(true);
    expect(result.status).toBe(0);
    expect(calls()).toHaveLength(1);
  });

  it("stops before the fake publisher when the independent checker fails", () => {
    const valid = runAtWriteBoundary(() => {});
    expect(valid.status).toBe(0);
    expect(calls()).toHaveLength(1);
    fixture();
    const result = runAtWriteBoundary(() => installChecksumProbe(true));
    expect({
      checker: existsSync(join(root, "check-observation")),
      publishers: calls().length,
      failed: result.status !== 0,
    }).toEqual({ checker: true, publishers: 0, failed: true });
  });

  describe("validation before checksum consumption", () => {
    it("allows a valid exact payload through the fake checker and fake publisher", () => {
      let staging = "";
      const result = runAtWriteBoundary((files) => {
        staging = files.staging;
        installOrderingProbe(false);
      });
      const observation = join(root, "ordering-observation");
      expect(existsSync(observation)).toBe(true);
      const args = readFileSync(observation, "utf8").trimEnd().split("\n");
      expect(args[0]).toBe(staging);
      expect(args).toContain("SHA256SUMS.txt");
      expect(args.some((arg) => arg === "--check" || arg === "-c")).toBe(true);
      expect(result.status).toBe(0);
      const published = calls();
      expect(published).toHaveLength(1);
      const argv = published[0] ?? [];
      const end = argv.findIndex((arg) => arg.startsWith("--"));
      expect(
        argv
          .slice(3, end)
          .map((arg) => basename(arg))
          .sort(),
      ).toEqual(
        [
          "CHANGELOG.md",
          "SHA256SUMS.txt",
          "x86_64-pc-windows-msvc-SHA256SUMS.txt",
          "x86_64-pc-windows-msvc-provenance.json",
          "x86_64-pc-windows-msvc-synthetic.exe",
        ].sort(),
      );
      const notes = argv[argv.indexOf("--notes-file") + 1];
      if (notes === undefined) throw new Error("Missing notes argument.");
      expect(readFileSync(resolve(root, notes), "utf8")).toBe("Preview scope\nSynthetic notes\n");
    });

    it("stops the fake publisher if the checker fails on a valid payload", () => {
      const result = runAtWriteBoundary(() => installOrderingProbe(true));
      expect(existsSync(join(root, "ordering-observation"))).toBe(true);
      expect(result.status).not.toBe(0);
      expect(calls()).toEqual([]);
    });

    it.each([
      "oversized manifest with unapproved trailing entry",
      "unapproved manifest entry within the limit",
      "missing changelog checksum",
      "changed notes with coordinated manifest",
      "changed source installer",
      "symlinked manifest",
    ])("rejects %s before the checker can consume it", (fault) => {
      const result = runAtWriteBoundary(({ staging }) => {
        installOrderingProbe(false);
        const manifest = join(staging, "SHA256SUMS.txt");
        if (fault === "oversized manifest with unapproved trailing entry") {
          const original = readFileSync(manifest, "utf8");
          const size = Buffer.byteLength(original);
          if (size >= 65_536) throw new Error("Synthetic manifest must start below the bound.");
          const boundedPrefix = original + "\n".repeat(65_536 - size);
          if (Buffer.byteLength(boundedPrefix) !== 65_536)
            throw new Error("Invalid synthetic boundary.");
          writeFileSync(manifest, `${boundedPrefix}${"a".repeat(64)}  extra-synthetic.txt\n`);
        }
        if (fault === "unapproved manifest entry within the limit") {
          writeFileSync(
            manifest,
            `${readFileSync(manifest, "utf8")}${"a".repeat(64)}  extra-synthetic.txt\n`,
          );
        }
        if (fault === "missing changelog checksum") {
          writeFileSync(
            manifest,
            readFileSync(manifest, "utf8")
              .split("\n")
              .filter((line) => !line.endsWith("  CHANGELOG.md"))
              .join("\n"),
          );
        }
        if (fault === "changed notes with coordinated manifest") {
          writeFileSync(join(staging, "CHANGELOG.md"), "altered synthetic notes\n");
          refreshManifest(staging);
        }
        if (fault === "changed source installer") {
          writeFileSync(
            join(
              root,
              "release-assets",
              "release-x86_64-pc-windows-msvc",
              "x86_64-pc-windows-msvc-synthetic.exe",
            ),
            "altered source bytes",
          );
        }
        if (fault === "symlinked manifest") {
          const target = join(root, "synthetic-manifest.txt");
          copyFileSync(manifest, target);
          rmSync(manifest);
          symlinkSync(target, manifest);
        }
      });
      expect({
        checker: existsSync(join(root, "ordering-observation")),
        publishers: calls().length,
        failed: result.status !== 0,
      }).toEqual({ checker: false, publishers: 0, failed: true });
      if (
        fault === "oversized manifest with unapproved trailing entry" &&
        !/larger|size|limit|65536|64\s*ki?b/iu.test(result.output)
      ) {
        throw new Error("Expected a size-limit diagnostic for the oversized synthetic manifest.");
      }
    });
  });

  it("reports malformed downloaded provenance without disclosing its bytes or nested cause", () => {
    const valid = runAtWriteBoundary(() => {});
    expect(valid.status).toBe(0);
    expect(calls()).toHaveLength(1);
    fixture();
    const marker = "SYNTHETIC_PROVENANCE_MARKER_7f0";
    const target = "x86_64-pc-windows-msvc";
    const result = runAtWriteBoundary(() => {
      writeFileSync(
        join(root, "release-assets", `release-${target}`, `${target}-provenance.json`),
        marker,
      );
    });
    expect(result.status).not.toBe(0);
    expect(calls()).toEqual([]);
    expect(result.output).not.toContain(marker);
    expect(result.output).toContain(target);
    expect(result.output).toMatch(/invalid|malformed/iu);
    expect(result.output).toMatch(/json/iu);
  });

  it.each([
    "appended unselected name",
    "unlisted unselected file",
    "unselected attachment and list",
    "unselected attachment, list and manifest",
    "omitted selected installer",
    "omitted changelog attachment",
    "omitted changelog checksum",
    "omitted changelog checksum with altered notes",
    "altered notes with updated checksum",
    "altered installer with coordinated metadata",
    "altered installer alone",
    "altered notes alone",
  ])("rejects %s at the final write boundary", (fault) => {
    let mutationShouldFail = true;
    const result = runAtWriteBoundary(({ staging, list }) => {
      const windows = "x86_64-pc-windows-msvc";
      const mac = "aarch64-apple-darwin-synthetic.dmg";
      const manifest = join(staging, "SHA256SUMS.txt");
      if (fault === "appended unselected name") {
        if (existsSync(list)) writeFileSync(list, `${readFileSync(list, "utf8")}${mac}\n`);
        else {
          writeFileSync(list, `${mac}\n`);
          mutationShouldFail = false;
        }
      }
      if (fault === "unlisted unselected file")
        copyFileSync(
          join(root, "release-assets", "release-aarch64-apple-darwin", mac),
          join(staging, mac),
        );
      if (fault.startsWith("unselected attachment")) {
        copyFileSync(
          join(root, "release-assets", "release-aarch64-apple-darwin", mac),
          join(staging, mac),
        );
        writeFileSync(list, `${existsSync(list) ? readFileSync(list, "utf8") : ""}${mac}\n`);
        if (fault.endsWith("and manifest")) refreshManifest(staging, mac);
      }
      if (fault === "omitted selected installer" || fault === "omitted changelog attachment") {
        const removed =
          fault === "omitted selected installer" ? `${windows}-synthetic.exe` : "CHANGELOG.md";
        if (!existsSync(list)) {
          writeFileSync(list, "forged-list.txt\n");
          mutationShouldFail = false;
          return;
        }
        writeFileSync(
          list,
          readFileSync(list, "utf8")
            .split("\n")
            .filter((line) => line !== removed)
            .join("\n"),
        );
      }
      if (fault.includes("altered notes"))
        writeFileSync(join(staging, "CHANGELOG.md"), "altered synthetic notes\n");
      if (
        fault === "omitted changelog checksum" ||
        fault === "omitted changelog checksum with altered notes"
      ) {
        writeFileSync(
          manifest,
          readFileSync(manifest, "utf8")
            .split("\n")
            .filter((line) => !line.endsWith("  CHANGELOG.md"))
            .join("\n"),
        );
      }
      if (fault === "altered notes with updated checksum") refreshManifest(staging);
      if (fault === "altered installer alone")
        writeFileSync(join(staging, `${windows}-synthetic.exe`), "altered synthetic installer");
      if (fault === "altered installer with coordinated metadata") {
        const installer = `${windows}-synthetic.exe`;
        const bytes = "altered synthetic installer";
        const sha256 = createHash("sha256").update(bytes).digest("hex");
        writeFileSync(join(staging, installer), bytes);
        writeFileSync(join(staging, `${windows}-SHA256SUMS.txt`), `${sha256}  ${installer}\n`);
        const path = join(staging, `${windows}-provenance.json`);
        const provenance = record(JSON.parse(readFileSync(path, "utf8")));
        if (!Array.isArray(provenance.installers) || provenance.installers.length !== 1)
          throw new Error("Invalid synthetic provenance.");
        const entry = record(provenance.installers[0]);
        entry.bytes = Buffer.byteLength(bytes);
        entry.sha256 = sha256;
        writeFileSync(path, `${JSON.stringify(provenance, null, 2)}\n`);
        refreshManifest(staging);
      }
    });
    const captured = calls();
    const args = captured[0] ?? [];
    const flag = args.findIndex((arg) => arg.startsWith("--"));
    const published = args
      .slice(3, flag)
      .map((arg) => basename(arg))
      .sort();
    const validNames = [
      "CHANGELOG.md",
      "SHA256SUMS.txt",
      "x86_64-pc-windows-msvc-SHA256SUMS.txt",
      "x86_64-pc-windows-msvc-provenance.json",
      "x86_64-pc-windows-msvc-synthetic.exe",
    ].sort();
    expect(captured).toHaveLength(mutationShouldFail ? 0 : 1);
    expect(result.status === 0).toBe(!mutationShouldFail);
    expect(mutationShouldFail ? [] : published).toEqual(mutationShouldFail ? [] : validNames);
  });

  it.each([
    "invalid selection",
    "missing matrix directory",
    "altered installer",
    "stale output",
    "interrupted preparation",
  ])("does not create a draft for %s", (fault) => {
    const baseline = runDraft();
    if (baseline.status !== 0) throw new Error(`Draft failed: ${baseline.output}`);
    const captured = calls()[0] ?? [];
    const manifest = captured.find((arg) => basename(arg) === "SHA256SUMS.txt");
    if (manifest === undefined) throw new Error("Missing uploaded manifest.");
    const staging = dirname(resolve(root, manifest));
    const inside = relative(root, staging);
    if (inside === "" || inside.startsWith(".."))
      throw new Error("Staging must be inside the fixture.");
    fixture();
    if (fault === "stale output") mkdirSync(staging, { recursive: true });
    if (fault === "interrupted preparation") {
      const node = join(root, "bin", "node");
      writeFileSync(node, '#!/bin/sh\nkill -TERM "$PPID"\nexit 143\n');
      chmodSync(node, 0o755);
    }
    if (fault === "invalid selection")
      writeFileSync(join(root, ".github", "release-targets", "0.1.0.txt"), "*\n");
    if (fault === "missing matrix directory")
      rmSync(join(root, "release-assets", "release-x86_64-unknown-linux-gnu"), {
        recursive: true,
      });
    if (fault === "altered installer")
      writeFileSync(
        join(
          root,
          "release-assets",
          "release-x86_64-pc-windows-msvc",
          "x86_64-pc-windows-msvc-synthetic.exe",
        ),
        "altered",
      );
    const result = runDraft();
    expect(result.status).not.toBe(0);
    expect(calls()).toEqual([]);
  });

  it("propagates one failed upload without retry", () => {
    const result = runDraft(true);
    expect(result.status).not.toBe(0);
    expect(calls()).toHaveLength(1);
  });
});
