import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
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
    const attachments = args.filter(
      (arg, index) =>
        /(?:\.exe|SHA256SUMS\.txt|provenance\.json|CHANGELOG\.md)$/u.test(arg) &&
        index !== notesIndex + 1,
    );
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
