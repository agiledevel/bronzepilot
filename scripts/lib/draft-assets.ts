import { createHash } from "node:crypto";
import {
  constants,
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  opendirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
  type Dirent,
  type Stats,
} from "node:fs";
import { basename, join } from "node:path";

import {
  parseChecksums,
  renderChecksums,
  sha256File,
  type ArtifactInstaller,
} from "./artifacts.ts";
import { validatePackageVersion, validateSourceRevision } from "./release.ts";
import { readSidecar, verifyArtifactDirectory, type VerifiedFile } from "./verify-artifacts.ts";

/**
 * The four declared matrix triples. A draft may attach any nonempty subset of
 * them; the reviewed selection file, not this list, decides which are offered.
 */
export const DECLARED_TARGETS: readonly string[] = [
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-pc-windows-msvc",
  "x86_64-unknown-linux-gnu",
];
const DECLARED = new Set<string>(DECLARED_TARGETS);

/** The reviewed release notes attachment, prepared from the preview and git-cliff output. */
export const CHANGELOG_NAME = "CHANGELOG.md";
/** The one manifest that covers every other attachment exactly once. */
export const MANIFEST_NAME = "SHA256SUMS.txt";

const SELECTION_MAX_BYTES = 512;
const NOTES_MAX_BYTES = 1_048_576;
/** One matrix directory holds at most three installers, one checksum file and one sidecar. */
const MAX_TARGET_ENTRIES = 5;
const MAX_MANIFEST_ENTRIES = 15;
const MAX_NAME_BYTES = 255;
/** GitHub rewrites other names on upload, so only plain ASCII names may be attached. */
const UPLOAD_NAME = /^[A-Za-z0-9][A-Za-z0-9._+-]*$/u;

/** The inputs that define one draft: the matrix, the reviewed selection, and the notes sources. */
export interface DraftSource {
  readonly downloads: string;
  readonly selectionFile: string;
  readonly notes: string;
  readonly preview: string;
  readonly revision: string;
  readonly version: string;
}

/** Inputs for an offline draft assembled from four isolated matrix downloads. */
export interface DraftAssetInput extends DraftSource {
  readonly output: string;
}

/** One attachment the draft must carry, with the identity its bytes must match. */
interface ExpectedFile extends VerifiedFile {
  /** The verified source file, or `undefined` for the notes, which are generated. */
  readonly source: string | undefined;
}

/** Everything a draft must contain, derived only from the selection, downloads and notes. */
export interface DraftPlan {
  /** The exact notes bytes: the preview followed by the generated release notes. */
  readonly changelog: string;
  /** Every attachment except the manifest, sorted by file name. */
  readonly expected: readonly ExpectedFile[];
}

interface VerifiedDirectory {
  readonly target: string;
  readonly directory: string;
  readonly files: readonly VerifiedFile[];
}

/**
 * Reads the reviewed draft selection for one version.
 *
 * The file must be named `<version>.txt`, be a regular file of at most 512
 * bytes, and list one declared triple per line with an optional final newline.
 * Blank lines, whitespace, case variants, wildcards, paths, repeats and unknown
 * names are rejected, so an unlisted system can never be attached. The result is
 * sorted.
 */
export async function readDraftTargets(file: string, version: string): Promise<readonly string[]> {
  const expectedName = `${validatePackageVersion(version)}.txt`;
  if (basename(file) !== expectedName) {
    throw new Error(`The draft selection must be named ${expectedName}.`);
  }
  let info: Stats;
  try {
    info = lstatSync(file);
  } catch (error) {
    throw new Error("The draft selection is missing or unreadable.", { cause: error });
  }
  if (!info.isFile()) throw new Error("The draft selection must be a regular file.");
  if (info.size > SELECTION_MAX_BYTES) {
    throw new Error(`The draft selection is larger than ${SELECTION_MAX_BYTES} bytes.`);
  }
  const text = readFileSync(file, "utf8");
  const body = text.endsWith("\n") ? text.slice(0, -1) : text;
  const selected: string[] = [];
  for (const line of body.split("\n")) {
    if (!DECLARED.has(line)) {
      throw new Error("The draft selection must list only declared targets, one per line.");
    }
    if (selected.includes(line)) throw new Error("The draft selection repeats a target.");
    selected.push(line);
  }
  return selected.sort();
}

/** Lists a directory and stops at the first entry beyond the limit. */
function boundedEntries(directory: string, limit: number): Dirent[] {
  const handle = opendirSync(directory);
  const entries: Dirent[] = [];
  try {
    for (let entry = handle.readSync(); entry !== null; entry = handle.readSync()) {
      if (entries.length >= limit) {
        throw new Error(`${basename(directory)} contains more than ${limit} entries.`);
      }
      entries.push(entry);
    }
  } finally {
    handle.closeSync();
  }
  return entries;
}

/** Verifies all four matrix downloads, selected or not, and returns them in declared order. */
async function verifyDownloads(
  downloads: string,
  revision: string,
  version: string,
): Promise<readonly VerifiedDirectory[]> {
  const expectedDirectories = new Set(DECLARED_TARGETS.map((target) => `release-${target}`));
  const roots = boundedEntries(downloads, DECLARED_TARGETS.length);
  for (const entry of roots) {
    if (!entry.isDirectory() || !expectedDirectories.has(entry.name)) {
      throw new Error("The matrix download root contains an unexpected entry.");
    }
  }
  const names = new Set(roots.map((entry) => entry.name));
  for (const target of DECLARED_TARGETS) {
    if (!names.has(`release-${target}`)) {
      throw new Error(`The matrix download is missing the release directory for ${target}.`);
    }
  }
  const verified: VerifiedDirectory[] = [];
  for (const target of DECLARED_TARGETS) {
    const directory = join(downloads, `release-${target}`);
    boundedEntries(directory, MAX_TARGET_ENTRIES);
    const results = await verifyArtifactDirectory({
      directory,
      mode: "release",
      revision,
      version,
      targets: [target],
    });
    const result = results.find((candidate) => candidate.target === target);
    if (result === undefined) throw new Error(`The ${target} download was not verified.`);
    verified.push({ target, directory, files: result.files });
  }
  return verified;
}

function sizeOf(path: string, label: string): number {
  try {
    return statSync(path).size;
  } catch (error) {
    throw new Error(`${label} is missing or unreadable.`, { cause: error });
  }
}

function requireUploadName(name: string): void {
  if (!UPLOAD_NAME.test(name) || Buffer.byteLength(name) > MAX_NAME_BYTES) {
    throw new Error("An attachment name is not a plain ASCII file name.");
  }
}

function digestText(text: string): string {
  return createHash("sha256").update(text).digest("hex");
}

function compareNames(left: string, right: string): number {
  if (left === right) return 0;
  return left < right ? -1 : 1;
}

/** Reads the preview and generated notes, bounding their combined size before loading them. */
function readNotes(preview: string, notes: string): string {
  if (sizeOf(preview, "The preview") + sizeOf(notes, "The release notes") > NOTES_MAX_BYTES) {
    throw new Error(`The combined release notes are larger than ${NOTES_MAX_BYTES} bytes.`);
  }
  return `${readFileSync(preview, "utf8")}${readFileSync(notes, "utf8")}`;
}

/**
 * Derives the complete expected draft from its independent inputs.
 *
 * Every matrix download is verified, selected or not, and the selection decides
 * which verified attachments belong. Nothing is read from a staging directory or
 * a list, so a later mutation can never widen the expected set. Throws on any
 * invalid source, identity, bound or name before anything is written.
 */
export async function planDraft(input: DraftSource): Promise<DraftPlan> {
  const revision = validateSourceRevision(input.revision);
  const version = validatePackageVersion(input.version);
  const targets = await readDraftTargets(input.selectionFile, version);
  const changelog = readNotes(input.preview, input.notes);
  const chosen = new Set(targets);
  const expected: ExpectedFile[] = [];
  for (const entry of await verifyDownloads(input.downloads, revision, version)) {
    if (!chosen.has(entry.target)) continue;
    for (const file of entry.files) {
      requireUploadName(file.file);
      expected.push({ ...file, source: join(entry.directory, file.file) });
    }
  }
  requireUploadName(CHANGELOG_NAME);
  expected.push({
    file: CHANGELOG_NAME,
    bytes: Buffer.byteLength(changelog),
    sha256: digestText(changelog),
    source: undefined,
  });
  expected.sort((left, right) => compareNames(left.file, right.file));
  if (new Set(expected.map((item) => item.file)).size !== expected.length) {
    throw new Error("The draft attachments repeat a file name.");
  }
  if (expected.length > MAX_MANIFEST_ENTRIES) {
    throw new Error("The draft has more attachments than the manifest allows.");
  }
  return { changelog, expected };
}

/** Requires a staged file to carry exactly the verified size and digest. */
async function requireIdentity(path: string, item: ExpectedFile): Promise<void> {
  if (statSync(path).size !== item.bytes || (await sha256File(path)) !== item.sha256) {
    throw new Error(`The staged copy of ${item.file} does not match its verified bytes.`);
  }
}

/**
 * Verifies all matrix downloads and creates a fresh, checksummed draft staging directory.
 *
 * The plan is derived and checked before the output is created. The output must
 * not already exist. Only selected installers, their target checksum files and
 * provenance are copied, each re-hashed against its verified identity. The
 * changelog is the preview followed by the generated notes. A failure removes
 * the staging directory this call created and then rethrows.
 */
export async function assembleDraftAssets(input: DraftAssetInput): Promise<readonly string[]> {
  const plan = await planDraft(input);
  if (existsSync(input.output)) {
    throw new Error("The draft staging directory already exists and is never overwritten.");
  }
  mkdirSync(input.output, { mode: 0o700 });
  try {
    for (const item of plan.expected) {
      const destination = join(input.output, item.file);
      if (item.source === undefined) {
        writeFileSync(destination, plan.changelog, { flag: "wx" });
      } else {
        copyFileSync(item.source, destination, constants.COPYFILE_EXCL);
      }
      await requireIdentity(destination, item);
    }
    const manifest = renderChecksums(plan.expected);
    writeFileSync(join(input.output, MANIFEST_NAME), manifest, { flag: "wx" });
    return [...plan.expected.map((item) => item.file), MANIFEST_NAME].sort(compareNames);
  } catch (error) {
    rmSync(input.output, { recursive: true, force: true });
    throw error;
  }
}

/**
 * Rechecks a staged draft against the expected files before any upload.
 *
 * `expected` lists every attachment except the manifest. The directory must hold
 * exactly those files plus the manifest, all regular, and the manifest must be the
 * canonical sorted listing of their recomputed SHA-256 digests, with no missing,
 * repeated, extra, self or stale entries.
 */
export async function verifyDraftAssets(
  directory: string,
  expected: readonly string[],
): Promise<void> {
  const names = [...expected].sort(compareNames);
  if (new Set(names).size !== names.length || names.includes(MANIFEST_NAME)) {
    throw new Error("The expected draft files must be distinct and exclude the manifest.");
  }
  if (names.length > MAX_MANIFEST_ENTRIES) {
    throw new Error("The draft has more attachments than the manifest allows.");
  }
  for (const name of names) requireUploadName(name);
  const allowed = new Set([...names, MANIFEST_NAME]);
  const present = boundedEntries(directory, allowed.size);
  for (const entry of present) {
    if (!entry.isFile()) {
      throw new Error("The draft directory contains an entry that is not a file.");
    }
    if (!allowed.has(entry.name)) {
      throw new Error("The draft directory contains an unexpected file.");
    }
  }
  const found = new Set(present.map((entry) => entry.name));
  for (const name of allowed) {
    if (!found.has(name)) throw new Error(`The draft directory is missing ${name}.`);
  }

  const text = readSidecar(join(directory, MANIFEST_NAME), MANIFEST_NAME);
  const recorded = parseChecksums(text, MANIFEST_NAME);
  if (recorded.some((entry) => entry.file === MANIFEST_NAME)) {
    throw new Error("The manifest must not list itself.");
  }
  if (recorded.length !== names.length) {
    throw new Error("The manifest must list each attachment exactly once.");
  }
  const digests = new Map(recorded.map((entry) => [entry.file, entry.sha256]));
  const actual: ArtifactInstaller[] = [];
  for (const name of names) {
    const path = join(directory, name);
    const sha256 = await sha256File(path);
    const listed = digests.get(name);
    if (listed === undefined) throw new Error(`The manifest does not list ${name}.`);
    if (listed !== sha256) {
      throw new Error(`The manifest does not match the staged bytes of ${name}.`);
    }
    actual.push({ file: name, bytes: statSync(path).size, sha256 });
  }
  if (text !== renderChecksums(actual)) {
    throw new Error("The manifest is not the canonical sorted listing of the staged files.");
  }
}

/**
 * Verifies a staged draft at the final write boundary and returns its upload paths.
 *
 * The expected set comes from `planDraft`, never from the staging directory or
 * any list. The staged directory must match it exactly, and every staged file
 * must carry the verified size and digest, so a changed installer, checksum,
 * sidecar or notes file fails even when a coordinated manifest agrees. The
 * returned paths are sorted and include the manifest.
 */
export async function verifyDraftForPublication(
  input: DraftAssetInput,
): Promise<readonly string[]> {
  const plan = await planDraft(input);
  const names = plan.expected.map((item) => item.file);
  await verifyDraftAssets(input.output, names);
  for (const item of plan.expected) {
    await requireIdentity(join(input.output, item.file), item);
  }
  return [...names, MANIFEST_NAME].sort(compareNames).map((name) => join(input.output, name));
}
