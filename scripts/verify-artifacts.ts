import { releaseModeFrom, validatePackageVersion, validateSourceRevision } from "./lib/release.ts";
import { verifyArtifactDirectory } from "./lib/verify-artifacts.ts";

/**
 * Verifies downloaded release or qualification artifacts against their
 * provenance.
 *
 * A build job's console output is not evidence that the uploaded bytes match
 * the source: this command re-reads the downloaded directory, requires the
 * expected targets, and fails on missing, duplicated, stale, swapped or
 * mismatched installer bytes, checksum lines and provenance identities. The
 * checks live in `lib/verify-artifacts.ts`, shared with the draft assembler.
 */

const KNOWN_OPTIONS: ReadonlySet<string> = new Set([
  "--directory",
  "--mode",
  "--revision",
  "--version",
  "--targets",
]);

function valueOf(args: readonly string[], name: string): string {
  const index = args.indexOf(name);
  const value = index === -1 ? undefined : args[index + 1];
  if (value === undefined || value === "" || value.startsWith("--")) {
    throw new Error(`${name} requires a value.`);
  }
  return value;
}

const args = process.argv.slice(2);
for (const argument of args) {
  if (argument.startsWith("--") && !KNOWN_OPTIONS.has(argument)) {
    throw new Error(`Unknown option ${argument}.`);
  }
}
const directory = valueOf(args, "--directory");
const mode = releaseModeFrom(valueOf(args, "--mode"));
const revision = validateSourceRevision(valueOf(args, "--revision"));
const version = validatePackageVersion(valueOf(args, "--version"));
const targets = valueOf(args, "--targets")
  .split(",")
  .map((target) => target.trim())
  .filter((target) => target.length > 0);
if (targets.length === 0 || new Set(targets).size !== targets.length) {
  throw new Error("--targets must list each expected target exactly once.");
}

const verified = await verifyArtifactDirectory({ directory, mode, revision, version, targets });
const installerCount = verified.reduce(
  (total, target) => total + target.provenance.installers.length,
  0,
);
console.info(
  `Verified ${verified.length} targets and ${installerCount} installers for ${mode} source ${revision} (version ${version}).`,
);
