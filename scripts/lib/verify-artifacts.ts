import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

import {
  parseChecksums,
  parseProvenance,
  requireInstallerFormats,
  sha256File,
  validateProvenanceFor,
  type ArtifactProvenance,
} from "./artifacts.ts";
import {
  requiredAssetExtensions,
  validatePackageVersion,
  validateSourceRevision,
  type ReleaseMode,
} from "./release.ts";

/** Largest provenance or checksum sidecar read; a real sidecar is a few kilobytes. */
export const MAX_SIDECAR_BYTES = 65_536;

/** A file whose bytes were read and matched against its recorded identity. */
export interface VerifiedFile {
  readonly file: string;
  readonly bytes: number;
  readonly sha256: string;
}

/** One target's verified directory: its provenance and every file it vouches for. */
export interface VerifiedTarget {
  readonly target: string;
  readonly provenance: ArtifactProvenance;
  /** The installers, then the target checksum file and the provenance sidecar. */
  readonly files: readonly VerifiedFile[];
}

/**
 * Reads a text sidecar only after its size is bounded, so an oversized file is
 * rejected before it is loaded.
 *
 * `label` names the file in errors; the content is never echoed.
 */
export function readSidecar(path: string, label: string): string {
  if (statSync(path).size > MAX_SIDECAR_BYTES) {
    throw new Error(`${label} is larger than ${MAX_SIDECAR_BYTES} bytes.`);
  }
  return readFileSync(path, "utf8");
}

/**
 * Parses a JSON sidecar without disclosing its bytes.
 *
 * A downloaded sidecar is untrusted, and a JSON syntax error quotes the input it
 * rejected. The error is replaced by a message that names only the file, and no
 * cause is attached, so neither the raw input nor a nested copy of the parser
 * message can reach workflow logs.
 */
export function parseJsonSidecar(text: string, label: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    throw new Error(`${label} is invalid JSON.`);
  }
}

/**
 * Verifies a flat artifact directory against the provenance of each listed target.
 *
 * Every regular file must be claimed by exactly one target, every installer must
 * match its recorded size and SHA-256, and every checksum line must agree with the
 * provenance. Missing, repeated, unexpected, non-regular or stale entries fail with
 * the first offending file named. The returned identities are the verified bytes,
 * so a caller that copies them can check the copies against the same identities.
 */
export async function verifyArtifactDirectory(input: {
  readonly directory: string;
  readonly mode: ReleaseMode;
  readonly revision: string;
  readonly version: string;
  readonly targets: readonly string[];
}): Promise<readonly VerifiedTarget[]> {
  const { directory, mode, targets } = input;
  const revision = validateSourceRevision(input.revision);
  const version = validatePackageVersion(input.version);
  if (targets.length === 0 || new Set(targets).size !== targets.length) {
    throw new Error("The expected targets must each be listed exactly once.");
  }
  for (const target of targets) requiredAssetExtensions(target);

  const entries = readdirSync(directory, { withFileTypes: true });
  for (const entry of entries) {
    if (!entry.isFile()) {
      throw new Error(`The artifact directory contains ${entry.name}, which is not a file.`);
    }
  }
  const present = new Set(entries.map((entry) => entry.name));
  const expectedFiles = new Set<string>();
  const verified: VerifiedTarget[] = [];

  for (const target of targets) {
    const provenanceFile = `${target}-provenance.json`;
    const sumsFile = `${target}-SHA256SUMS.txt`;
    if (!present.has(provenanceFile)) {
      throw new Error(`Missing ${provenanceFile}; the artifact set is incomplete.`);
    }
    if (!present.has(sumsFile)) {
      throw new Error(`Missing ${sumsFile}; the artifact set is incomplete.`);
    }
    const parsed = parseProvenance(
      parseJsonSidecar(
        readSidecar(join(directory, provenanceFile), provenanceFile),
        provenanceFile,
      ),
    );
    validateProvenanceFor(parsed, { mode, revision, version, target });
    requireInstallerFormats(target, parsed.installers);
    const checksums = parseChecksums(readSidecar(join(directory, sumsFile), sumsFile), sumsFile);
    const recorded = new Map(checksums.map((entry) => [entry.file, entry.sha256]));
    if (recorded.size !== parsed.installers.length) {
      throw new Error(`${sumsFile} does not list every installer in the provenance.`);
    }
    const files: VerifiedFile[] = [];
    for (const installer of parsed.installers) {
      if (recorded.get(installer.file) !== installer.sha256) {
        throw new Error(`${sumsFile} does not match the provenance digest for ${installer.file}.`);
      }
      if (!present.has(installer.file)) {
        throw new Error(`Missing installer ${installer.file}.`);
      }
      if (expectedFiles.has(installer.file)) {
        throw new Error(`Installer ${installer.file} is claimed by more than one target.`);
      }
      const path = join(directory, installer.file);
      if (statSync(path).size !== installer.bytes) {
        throw new Error(`Installer ${installer.file} has an unexpected size.`);
      }
      const sha256 = await sha256File(path);
      if (sha256 !== installer.sha256) {
        throw new Error(`Installer ${installer.file} does not match its recorded SHA-256.`);
      }
      expectedFiles.add(installer.file);
      files.push({ file: installer.file, bytes: installer.bytes, sha256 });
    }
    for (const file of [sumsFile, provenanceFile]) {
      const path = join(directory, file);
      files.push({ file, bytes: statSync(path).size, sha256: await sha256File(path) });
      expectedFiles.add(file);
    }
    verified.push({ target, provenance: parsed, files });
  }

  for (const file of present) {
    if (!expectedFiles.has(file)) {
      throw new Error(`The artifact directory contains unexpected file ${file}.`);
    }
  }
  for (const file of expectedFiles) {
    if (!present.has(file)) throw new Error(`The artifact directory is missing ${file}.`);
  }
  return verified;
}
