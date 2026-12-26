import { writeFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";

import {
  assembleDraftAssets,
  MANIFEST_NAME,
  readDraftTargets,
  verifyDraftAssets,
} from "./lib/draft-assets.ts";
import { validatePackageVersion, validateSourceRevision } from "./lib/release.ts";

/**
 * Selects and assembles the reviewed draft attachments for one release version.
 *
 * `select` validates the version's reviewed target file and is run by the source
 * job before any downstream work. `assemble` runs in the draft job on the same
 * revision: it verifies all four matrix downloads, stages only the selected
 * attachments in a fresh directory, re-reads the staged manifest, and writes the
 * attachment names to a list outside the staging directory. The selection file is
 * always read from the version, never from an input or environment override.
 */

const KNOWN_OPTIONS: ReadonlySet<string> = new Set([
  "--downloads",
  "--preview",
  "--notes",
  "--output",
  "--attachments",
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

if (command === "select") {
  const targets = await readDraftTargets(selectionFile, version);
  console.info(`Draft selection validated: ${targets.join(", ")} for version ${version}.`);
} else if (command === "assemble") {
  for (const argument of args) {
    if (argument.startsWith("--") && !KNOWN_OPTIONS.has(argument)) {
      throw new Error(`Unknown option ${argument}.`);
    }
  }
  const revision = validateSourceRevision(requiredEnvironment("RELEASE_REVISION"));
  const output = resolve(valueOf(args, "--output"));
  const attachmentList = resolve(valueOf(args, "--attachments"));
  if (attachmentList === output || attachmentList.startsWith(`${output}${sep}`)) {
    throw new Error("The attachment list must be written outside the staging directory.");
  }
  const names = await assembleDraftAssets({
    downloads: valueOf(args, "--downloads"),
    selectionFile,
    output,
    preview: valueOf(args, "--preview"),
    notes: valueOf(args, "--notes"),
    revision,
    version,
  });
  await verifyDraftAssets(
    output,
    names.filter((name) => name !== MANIFEST_NAME),
  );
  writeFileSync(attachmentList, `${names.join("\n")}\n`, { flag: "wx" });
  console.info(`Assembled ${names.length} draft attachments for ${version} at ${revision}.`);
} else {
  throw new Error("Usage: draft-assets.ts select | assemble --downloads ... --attachments ...");
}
