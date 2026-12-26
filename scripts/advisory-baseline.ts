import { execFileSync } from "node:child_process";
import { join } from "node:path";
import process from "node:process";

import {
  FOUNDATION_ADVISORIES,
  parseAuditReport,
  reviewAbsentFromResolvedGraph,
  reviewAdvisoryBaseline,
} from "./lib/advisories.ts";
import { isRecord } from "./lib/validation.ts";

const root = process.cwd();
const lockfile = join(root, "src-tauri", "Cargo.lock");
const manifest = join(root, "src-tauri", "Cargo.toml");

/** Runs a pinned cargo command, keeping the first failure line for the report. */
function cargo(args: readonly string[]): string {
  try {
    return execFileSync("cargo", [...args], {
      cwd: root,
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error: unknown) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new Error(
      `cargo ${args.join(" ")} failed: ${detail}. This check needs the pinned cargo-audit 0.22.2.`,
      { cause: error },
    );
  }
}

function databaseField(report: unknown, field: string): string {
  if (!isRecord(report) || !isRecord(report.database)) {
    return "unknown";
  }
  const value: unknown = report.database[field];
  return typeof value === "string" || typeof value === "number" ? String(value) : "unknown";
}

const report = JSON.parse(cargo(["audit", "--json", "--file", lockfile])) as unknown;
const findings = parseAuditReport(report);
console.log(
  `cargo-audit reported ${findings.length} advisory result(s) from database ${databaseField(report, "last-commit")} (${databaseField(report, "advisory-count")} entries).`,
);

const failures: string[] = [...reviewAdvisoryBaseline(findings)];

// A crate that left Cargo.lock has no package to query, and the baseline review
// above already reports its record as stale.
const reported = new Set(findings.map((finding) => finding.id));
for (const expectation of FOUNDATION_ADVISORIES.filter((entry) => reported.has(entry.id))) {
  const reverseTree = cargo([
    "tree",
    "--manifest-path",
    manifest,
    "--locked",
    "--target",
    "all",
    "-i",
    `${expectation.crate}@${expectation.version}`,
    "-e",
    "normal",
  ]);
  failures.push(...reviewAbsentFromResolvedGraph(reverseTree, expectation));
}

if (failures.length > 0) {
  for (const failure of failures) {
    process.stderr.write(`${failure}\n`);
  }
  process.stderr.write(
    "The recorded advisory baseline no longer matches reality; revise the dependency path or the recorded applicability decision deliberately.\n",
  );
  process.exitCode = 1;
} else {
  for (const expectation of FOUNDATION_ADVISORIES) {
    console.log(`${expectation.id}: ${expectation.rationale}`);
  }
  console.log("Recorded advisories still match the scanner report and the resolved graph.");
}
