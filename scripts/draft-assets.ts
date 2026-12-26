import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";

import {
  assembleDraftAssets,
  readDraftTargets,
  verifyDraftForPublication,
  type DraftSource,
} from "./lib/draft-assets.ts";
import { validatePackageVersion, validateSourceRevision, versionFromTag } from "./lib/release.ts";

/**
 * Selects, assembles and publishes the reviewed draft attachments for one version.
 *
 * `select` validates the version's reviewed target file in the source job.
 * `assemble` stages the selected attachments in a fresh directory. `publish` is
 * the only write boundary: it derives the expected attachment set again from the
 * selection, the matrix downloads and the notes, verifies the staged directory
 * against that set, and then creates the draft with the verified paths as
 * positional arguments. No attachment list is read, so nothing written between
 * the steps can widen the set. The selection file is always read from the version.
 */

const KNOWN_OPTIONS: ReadonlySet<string> = new Set([
  "--downloads",
  "--preview",
  "--notes",
  "--output",
]);

function valueOf(args: readonly string[], name: string): string {
  const index = args.indexOf(name);
  const value = index === -1 ? undefined : args[index + 1];
  if (value === undefined || value === "" || value.startsWith("--")) {
    throw new Error(`${name} requires a value.`);
  }
  return value;
}

function requiredEnvironment(name: string): string {
  const value = process.env[name];
  if (value === undefined || value === "") throw new Error(`${name} must be set.`);
  return value;
}

const [command = "", ...args] = process.argv.slice(2);
const version = validatePackageVersion(requiredEnvironment("RELEASE_VERSION"));
const selectionFile = join(".github", "release-targets", `${version}.txt`);

function sourceFrom(revision: string): DraftSource {
  return {
    downloads: valueOf(args, "--downloads"),
    selectionFile,
    preview: valueOf(args, "--preview"),
    notes: valueOf(args, "--notes"),
    revision,
    version,
  };
}

if (command === "select") {
  const targets = await readDraftTargets(selectionFile, version);
  console.info(`Draft selection validated: ${targets.join(", ")} for version ${version}.`);
} else if (command === "assemble" || command === "publish") {
  for (const argument of args) {
    if (argument.startsWith("--") && !KNOWN_OPTIONS.has(argument)) {
      throw new Error(`Unknown option ${argument}.`);
    }
  }
  const revision = validateSourceRevision(requiredEnvironment("RELEASE_REVISION"));
  const output = resolve(valueOf(args, "--output"));
  const input = { ...sourceFrom(revision), output };
  if (command === "assemble") {
    const names = await assembleDraftAssets(input);
    console.info(`Assembled ${names.length} draft attachments for ${version} at ${revision}.`);
  } else {
    const tag = requiredEnvironment("RELEASE_TAG");
    if (versionFromTag(tag) !== version) {
      throw new Error("RELEASE_TAG must name the version being published.");
    }
    if (requiredEnvironment("RELEASE_SHA") !== revision) {
      throw new Error("RELEASE_SHA must match RELEASE_REVISION.");
    }
    // Full validation first: it bounds the manifest read and matches every staged
    // file. Only then does the independent checksum tool read the manifest.
    const paths = await verifyDraftForPublication(input);
    const checker = spawnSync("sha256sum", ["--check", "--quiet", "SHA256SUMS.txt"], {
      cwd: output,
      stdio: "inherit",
    });
    if (checker.error !== undefined) {
      throw new Error("The independent checksum tool could not be started.", {
        cause: checker.error,
      });
    }
    if (checker.status !== 0) {
      process.exitCode = checker.status ?? 1;
    } else {
      const result = spawnSync(
        "gh",
        [
          "release",
          "create",
          tag,
          ...paths,
          "--verify-tag",
          "--target",
          revision,
          "--draft",
          "--prerelease",
          "--title",
          `Bronzepilot ${tag} — preview`,
          "--notes-file",
          join(output, "CHANGELOG.md"),
        ],
        { stdio: "inherit" },
      );
      if (result.error !== undefined) {
        throw new Error("The draft publisher could not be started.", { cause: result.error });
      }
      if (result.status !== 0) {
        process.exitCode = result.status ?? 1;
      } else {
        console.info(
          `Created the draft prerelease for ${tag} with ${paths.length} verified files.`,
        );
      }
    }
  }
} else {
  throw new Error(
    "Usage: draft-assets.ts select | assemble | publish with --downloads, --preview, --notes and --output.",
  );
}
