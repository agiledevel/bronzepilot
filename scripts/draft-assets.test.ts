import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import {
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
import { join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { renderChecksums } from "./lib/artifacts.ts";
import { assembleDraftAssets, readDraftTargets, verifyDraftAssets } from "./lib/draft-assets.ts";
import { requiredAssetExtensions } from "./lib/release.ts";

const targets = [
  "x86_64-unknown-linux-gnu",
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-pc-windows-msvc",
] as const;
const revision = "0123456789abcdef0123456789abcdef01234567";
const version = "0.1.0";
let root: string;

function digest(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
}
function installers(target: string) {
  return requiredAssetExtensions(target).map((extension) => {
    const file = `${target}-synthetic${extension}`;
    const bytes = `synthetic ${file}`;
    return { file, bytes: Buffer.byteLength(bytes), sha256: digest(bytes), contents: bytes };
  });
}
function writeArtifact(
  target: string,
  options: {
    mode?: string;
    sourceRevision?: string;
    sourceVersion?: string;
    extensions?: readonly string[];
  } = {},
): void {
  const directory = join(root, "downloads", `release-${target}`);
  mkdirSync(directory, { recursive: true });
  const files = installers(target).filter(
    (file) =>
      options.extensions === undefined ||
      options.extensions.some((extension) => file.file.endsWith(extension)),
  );
  for (const file of files) writeFileSync(join(directory, file.file), file.contents);
  writeFileSync(join(directory, `${target}-SHA256SUMS.txt`), renderChecksums(files));
  writeFileSync(
    join(directory, `${target}-provenance.json`),
    `${JSON.stringify(
      {
        schemaVersion: 1,
        mode: options.mode ?? "release",
        target,
        source: {
          repository: "agiledevel/bronzepilot",
          revision: options.sourceRevision ?? revision,
          version: options.sourceVersion ?? version,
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
          buildIdentity: options.sourceRevision ?? revision,
          releaseConfig: ".github/tauri.release.conf.json",
          releaseConfigSha256: "a".repeat(64),
          tauriConfigSha256: "b".repeat(64),
          applicationSha256: "c".repeat(64),
          helperSha256: "d".repeat(64),
        },
        installers: files.map(({ file, bytes, sha256 }) => ({ file, bytes, sha256 })),
      },
      null,
      2,
    )}\n`,
  );
}
function select(value: string): string {
  const file = join(root, ".github", "release-targets", `${version}.txt`);
  mkdirSync(join(root, ".github", "release-targets"), { recursive: true });
  writeFileSync(file, value);
  return file;
}
function input(selection: string) {
  return {
    downloads: join(root, "downloads"),
    selectionFile: selection,
    output: join(root, "staging"),
    preview: join(root, "preview.md"),
    notes: join(root, "notes.md"),
    revision,
    version,
  };
}
function expectedFiles(selected: readonly string[]): string[] {
  return [
    "CHANGELOG.md",
    ...selected.flatMap((target) => [
      `${target}-SHA256SUMS.txt`,
      `${target}-provenance.json`,
      ...installers(target).map((file) => file.file),
    ]),
  ].sort();
}
function verifier(directory: string, mode: string, target: string): string {
  return execFileSync(
    process.execPath,
    [
      resolve("scripts/verify-artifacts.ts"),
      "--directory",
      directory,
      "--mode",
      mode,
      "--revision",
      revision,
      "--version",
      version,
      "--targets",
      target,
    ],
    { encoding: "utf8", timeout: 10_000, maxBuffer: 65_536 },
  );
}

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "bronzepilot-draft-contract-"));
  for (const target of targets) writeArtifact(target);
  writeFileSync(join(root, "preview.md"), "Preview scope\n");
  writeFileSync(join(root, "notes.md"), "Synthetic notes\n");
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

describe("reviewed draft targets", () => {
  it("accepts and sorts each of the 15 nonempty subsets, producing exact attachments and stable checksums", async () => {
    for (let mask = 1; mask < 16; mask += 1) {
      const chosen = targets.filter((_, index) => (mask & (1 << index)) !== 0);
      const selection = select(`${chosen.join("\n")}\n`);
      expect(await readDraftTargets(selection, version)).toEqual([...chosen].sort());
      const args = input(selection);
      const output = await assembleDraftAssets(args);
      const expected = expectedFiles(chosen);
      expect([...output].sort()).toEqual([...expected, "SHA256SUMS.txt"].sort());
      expect(readdirSync(args.output).sort()).toEqual([...expected, "SHA256SUMS.txt"].sort());
      const manifest = readFileSync(join(args.output, "SHA256SUMS.txt"), "utf8");
      const independent = expected
        .map((file) => `${digest(readFileSync(join(args.output, file)))}  ${file}\n`)
        .join("");
      expect(manifest).toBe(independent);
      expect(readFileSync(join(args.output, "CHANGELOG.md"), "utf8")).toBe(
        "Preview scope\nSynthetic notes\n",
      );
      expect(() =>
        execFileSync("sha256sum", ["--check", "SHA256SUMS.txt"], {
          cwd: args.output,
          timeout: 10_000,
          maxBuffer: 65_536,
        }),
      ).not.toThrow();
      await expect(verifyDraftAssets(args.output, expected)).resolves.toBeUndefined();
      rmSync(args.output, { recursive: true });
      select(`${[...chosen].reverse().join("\n")}\n`);
      await assembleDraftAssets(args);
      expect(readFileSync(join(args.output, "SHA256SUMS.txt"), "utf8")).toBe(manifest);
      rmSync(args.output, { recursive: true });
    }
  });

  it("rejects missing, wrong-version, malformed, duplicate, nonregular and oversized selections", async () => {
    const valid = select(`${targets[0]}\n`);
    expect(await readDraftTargets(valid, version)).toEqual([targets[0]]);
    for (const text of [
      "",
      "\n",
      `${targets[0]}\n\n`,
      `${targets[0]}\n${targets[0]}\n`,
      ` ${targets[0]}`,
      targets[0].toUpperCase(),
      "*",
      "../escape",
      "unknown",
      "x".repeat(512),
      "x".repeat(513),
    ]) {
      const file = select(text);
      await expect(readDraftTargets(file, version)).rejects.toThrow(/.+/u);
      await expect(assembleDraftAssets(input(file))).rejects.toThrow(/.+/u);
      expect(existsSync(join(root, "staging"))).toBe(false);
    }
    select(`${targets[0]}\n`);
    await expect(readDraftTargets(valid, "0.2.0")).rejects.toThrow(/.+/u);
    rmSync(valid);
    await expect(readDraftTargets(valid, version)).rejects.toThrow(/.+/u);
    writeFileSync(join(root, "notes.md"), `${targets[0]}\n`);
    symlinkSync(join(root, "notes.md"), valid);
    await expect(readDraftTargets(valid, version)).rejects.toThrow(/.+/u);
  });

  it.each([
    { label: "empty", text: "", error: /declared targets/iu },
    { label: "blank line", text: `${targets[0]}\n\n`, error: /declared targets/iu },
    { label: "duplicate", text: `${targets[0]}\n${targets[0]}\n`, error: /repeat/iu },
    { label: "leading space", text: ` ${targets[0]}\n`, error: /declared targets/iu },
    { label: "trailing space", text: `${targets[0]} \n`, error: /declared targets/iu },
    { label: "tab", text: `${targets[0]}\t\n`, error: /declared targets/iu },
    { label: "carriage return", text: `${targets[0]}\r\n`, error: /declared targets/iu },
    { label: "non-ASCII", text: "é\n", error: /declared targets/iu },
    { label: "mixed case", text: targets[0].toUpperCase(), error: /declared targets/iu },
    { label: "wildcard", text: "*\n", error: /declared targets/iu },
    { label: "path", text: "../escape\n", error: /declared targets/iu },
    { label: "unknown target", text: "unknown\n", error: /declared targets/iu },
    { label: "512-byte invalid syntax", text: "x".repeat(512), error: /declared targets/iu },
    { label: "513-byte size limit", text: "x".repeat(513), error: /larger.*512/iu },
  ])("rejects $label with a valid regular-file control", async ({ text, error }) => {
    const path = select(`${targets[0]}\n`);
    await expect(readDraftTargets(path, version)).resolves.toEqual([targets[0]]);
    select(text);
    await expect(readDraftTargets(path, version)).rejects.toThrow(error);
  });

  it("rejects a wrong-version filename while identical valid bytes pass for their version", async () => {
    const path = select(`${targets[0]}\n`);
    await expect(readDraftTargets(path, version)).resolves.toEqual([targets[0]]);
    await expect(readDraftTargets(path, "0.2.0")).rejects.toThrow(/0\.2\.0\.txt/u);
  });

  it("rejects a symlink even when its target has the same valid bytes as the regular control", async () => {
    const path = select(`${targets[0]}\n`);
    await expect(readDraftTargets(path, version)).resolves.toEqual([targets[0]]);
    const target = join(root, "valid-selection.txt");
    writeFileSync(target, `${targets[0]}\n`);
    rmSync(path);
    symlinkSync(target, path);
    await expect(readDraftTargets(path, version)).rejects.toThrow(/regular file/iu);
  });

  it("rejects a missing selection after a matching regular-file control", async () => {
    const path = select(`${targets[0]}\n`);
    await expect(readDraftTargets(path, version)).resolves.toEqual([targets[0]]);
    rmSync(path);
    await expect(readDraftTargets(path, version)).rejects.toThrow(/missing|unreadable/iu);
  });
});

describe("matrix verification and final manifest", () => {
  it("accepts release and qualification sidecars through the unchanged verifier", () => {
    for (const target of targets) {
      const directory = join(root, "downloads", `release-${target}`);
      const count = requiredAssetExtensions(target).length;
      expect(verifier(directory, "release", target)).toContain(
        `Verified 1 targets and ${count} installers`,
      );
      rmSync(directory, { recursive: true });
      writeArtifact(target, { mode: "qualification" });
      expect(verifier(directory, "qualification", target)).toContain(
        `Verified 1 targets and ${count} installers`,
      );
    }
  });

  it.each([
    "missing directory",
    "extra directory",
    "extra root file",
    "extra file",
    "hidden file",
    "nested directory",
    "symlink",
    "swapped sidecar",
    "wrong mode",
    "wrong revision",
    "wrong version",
    "incomplete linux",
    "repeated format",
    "oversized sidecar",
    "altered installer",
  ])("rejects %s even when its target is not selected", async (fault) => {
    const selected = select(`${targets[3]}\n`);
    const baseline = input(selected);
    await assembleDraftAssets(baseline);
    rmSync(baseline.output, { recursive: true });
    const linux = targets[0];
    const directory = join(root, "downloads", `release-${linux}`);
    const sidecar = join(directory, `${linux}-provenance.json`);
    if (fault === "missing directory") rmSync(directory, { recursive: true });
    if (fault === "extra directory") mkdirSync(join(root, "downloads", "release-foreign"));
    if (fault === "extra root file") writeFileSync(join(root, "downloads", "extra"), "extra");
    if (fault === "extra file") writeFileSync(join(directory, "extra"), "extra");
    if (fault === "hidden file") writeFileSync(join(directory, ".hidden"), "extra");
    if (fault === "nested directory") mkdirSync(join(directory, "nested"));
    if (fault === "symlink") symlinkSync(join(root, "notes.md"), join(directory, "link"));
    if (fault === "swapped sidecar")
      writeFileSync(
        sidecar,
        readFileSync(
          join(root, "downloads", `release-${targets[3]}`, `${targets[3]}-provenance.json`),
        ),
      );
    if (["wrong mode", "wrong revision", "wrong version", "incomplete linux"].includes(fault)) {
      rmSync(directory, { recursive: true });
      writeArtifact(linux, {
        ...(fault === "wrong mode" ? { mode: "qualification" } : {}),
        ...(fault === "wrong revision" ? { sourceRevision: "f".repeat(40) } : {}),
        ...(fault === "wrong version" ? { sourceVersion: "0.2.0" } : {}),
        ...(fault === "incomplete linux" ? { extensions: [".deb"] } : {}),
      });
    }
    if (fault === "oversized sidecar") writeFileSync(sidecar, " ".repeat(65_537));
    if (fault === "repeated format") {
      const second = `${linux}-second.deb`;
      const contents = "second";
      writeFileSync(join(directory, second), contents);
      const provenance: unknown = JSON.parse(readFileSync(sidecar, "utf8"));
      if (
        typeof provenance !== "object" ||
        provenance === null ||
        !("installers" in provenance) ||
        !Array.isArray(provenance.installers)
      )
        throw new Error("Invalid synthetic provenance.");
      provenance.installers.push({
        file: second,
        bytes: contents.length,
        sha256: digest(contents),
      });
      writeFileSync(sidecar, JSON.stringify(provenance));
      writeFileSync(
        join(directory, `${linux}-SHA256SUMS.txt`),
        `${readFileSync(join(directory, `${linux}-SHA256SUMS.txt`), "utf8")}${digest(contents)}  ${second}\n`,
      );
    }
    if (fault === "altered installer")
      writeFileSync(join(directory, installers(linux)[0]?.file ?? "missing"), "altered bytes");
    await expect(assembleDraftAssets(input(selected))).rejects.toThrow(/.+/u);
    expect(existsSync(join(root, "staging"))).toBe(false);
  });

  it("bounds combined notes and rejects malformed source identities", async () => {
    const args = input(select(`${targets[0]}\n`));
    await assembleDraftAssets(args);
    rmSync(args.output, { recursive: true });
    writeFileSync(args.notes, "x".repeat(1_048_577));
    await expect(assembleDraftAssets(args)).rejects.toThrow(/.+/u);
    expect(existsSync(args.output)).toBe(false);
    writeFileSync(args.notes, "Synthetic notes\n");
    for (const invalid of [
      { revision: "main" },
      { revision: `${revision}^` },
      { version: "../0.1.0" },
    ]) {
      await expect(assembleDraftAssets({ ...args, ...invalid })).rejects.toThrow(/.+/u);
      expect(existsSync(args.output)).toBe(false);
    }
  });

  it("refuses existing output without changing it", async () => {
    const args = input(select(`${targets[0]}\n`));
    await assembleDraftAssets(args);
    const before = readFileSync(join(args.output, "SHA256SUMS.txt"), "utf8");
    await expect(assembleDraftAssets(args)).rejects.toThrow(/.+/u);
    expect(readFileSync(join(args.output, "SHA256SUMS.txt"), "utf8")).toBe(before);
  });

  it.each(["missing", "duplicate", "extra", "self", "stale", "changed notes", "changed sidecar"])(
    "rejects %s in the final payload",
    async (fault) => {
      const args = input(select(`${targets[0]}\n`));
      await assembleDraftAssets(args);
      const expected = expectedFiles([targets[0]]);
      await expect(verifyDraftAssets(args.output, expected)).resolves.toBeUndefined();
      const path = join(args.output, "SHA256SUMS.txt");
      const lines = readFileSync(path, "utf8").trimEnd().split("\n");
      if (fault === "missing") lines.pop();
      if (fault === "duplicate") lines.push(lines[0] ?? "");
      if (fault === "extra") lines.push(`${"a".repeat(64)}  extra`);
      if (fault === "self") lines.push(`${"a".repeat(64)}  SHA256SUMS.txt`);
      if (fault === "stale") lines[0] = `${"a".repeat(64)}  ${expected[0]}`;
      writeFileSync(path, `${lines.join("\n")}\n`);
      if (fault === "changed notes") writeFileSync(join(args.output, "CHANGELOG.md"), "changed");
      if (fault === "changed sidecar")
        writeFileSync(join(args.output, `${targets[0]}-provenance.json`), "changed");
      await expect(verifyDraftAssets(args.output, expected)).rejects.toThrow(/.+/u);
    },
  );
});
