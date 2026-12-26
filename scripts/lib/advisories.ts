import { isRecord } from "./validation.ts";

/** One cargo-audit result reduced to the fields this repository gates on. */
export interface AdvisoryFinding {
  readonly id: string;
  readonly crate: string;
  readonly version: string;
  readonly kind: string;
}

/**
 * An accepted advisory. Its crate must stay out of the resolved dependency graph
 * for every declared target: Cargo locks inactive optional dependencies, so such
 * a crate appears in `Cargo.lock` but is never compiled or linked.
 */
export interface AdvisoryExpectation {
  readonly id: string;
  readonly crate: string;
  readonly version: string;
  readonly kind: string;
  readonly rationale: string;
}

/**
 * Accepted foundation advisories with no compatible remediation. Any change to
 * this set is a deliberate contract revision, so an unlisted finding, a drifted
 * version, or a resolved entry all fail the gate. See
 * `docs/decisions/0017-keyring-zbus-advisory-applicability.md`.
 */
export const FOUNDATION_ADVISORIES: readonly AdvisoryExpectation[] = [
  {
    id: "RUSTSEC-2026-0370",
    crate: "zvariant",
    version: "4.2.0",
    kind: "unmaintained",
    rationale:
      "Locked only through keyring 3.6.3's unused async secret-service backend; the Linux build enables the synchronous dbus backend, so it is absent from the resolved graph on every declared target.",
  },
  {
    id: "RUSTSEC-2026-0371",
    crate: "zbus_names",
    version: "3.0.0",
    kind: "unmaintained",
    rationale:
      "Locked only through keyring 3.6.3's unused async secret-service backend; it is absent from the resolved graph on every declared target, so no code is compiled or linked.",
  },
  {
    id: "RUSTSEC-2026-0372",
    crate: "zvariant_derive",
    version: "4.2.0",
    kind: "unmaintained",
    rationale:
      "Locked only through keyring 3.6.3's unused async secret-service backend; it is absent from the resolved graph on every declared target, so no code is compiled or linked.",
  },
];

/** Extracts the gated fields from a `cargo audit --json` report. */
export function parseAuditReport(value: unknown): readonly AdvisoryFinding[] {
  if (!isRecord(value) || !isRecord(value.vulnerabilities)) {
    throw new Error("Unexpected cargo-audit report shape.");
  }
  const findings: AdvisoryFinding[] = [];
  const collect = (entry: unknown, section: string): void => {
    if (!isRecord(entry) || !isRecord(entry.package) || !isRecord(entry.advisory)) {
      throw new Error(`Unexpected ${section} advisory shape.`);
    }
    const crate = entry.package.name;
    const version = entry.package.version;
    const id = entry.advisory.id;
    if (typeof crate !== "string" || typeof version !== "string" || typeof id !== "string") {
      throw new Error(`Unexpected ${section} advisory identity.`);
    }
    findings.push({
      id,
      crate,
      version,
      kind: typeof entry.kind === "string" ? entry.kind : section,
    });
  };

  for (const section of [value.vulnerabilities, value.warnings]) {
    if (!isRecord(section)) {
      throw new Error("Unexpected cargo-audit report section.");
    }
    for (const [kind, entries] of Object.entries(section)) {
      if (kind === "found" || kind === "count") {
        continue;
      }
      if (!Array.isArray(entries)) {
        throw new Error(`Unexpected cargo-audit ${kind} list.`);
      }
      for (const entry of entries) {
        collect(entry, kind);
      }
    }
  }
  return findings;
}

/** Compares scanner findings against the recorded baseline. */
export function reviewAdvisoryBaseline(
  actual: readonly AdvisoryFinding[],
  expected: readonly AdvisoryExpectation[] = FOUNDATION_ADVISORIES,
): readonly string[] {
  const failures: string[] = [];
  const actualIds = new Set(actual.map((finding) => finding.id));

  for (const finding of actual) {
    const recorded = expected.find((entry) => entry.id === finding.id);
    if (recorded === undefined) {
      failures.push(
        `Unrecorded advisory ${finding.id} in ${finding.crate} ${finding.version} (${finding.kind}).`,
      );
      continue;
    }
    if (
      recorded.crate !== finding.crate ||
      recorded.version !== finding.version ||
      recorded.kind !== finding.kind
    ) {
      failures.push(
        `Advisory ${finding.id} drifted to ${finding.crate} ${finding.version} (${finding.kind}); the record expects ${recorded.crate} ${recorded.version} (${recorded.kind}).`,
      );
    }
  }
  for (const entry of expected) {
    if (!actualIds.has(entry.id)) {
      failures.push(
        `Recorded advisory ${entry.id} (${entry.crate} ${entry.version}) is no longer reported; revise the record deliberately.`,
      );
    }
  }
  return failures;
}

/**
 * Requires a recorded crate to stay out of the resolved dependency graph.
 *
 * Cargo locks inactive optional dependencies, so a crate can be present in
 * `Cargo.lock` while no declared target compiles it. `cargo tree -i` then
 * prints no reverse path; any printed path means the crate became reachable.
 */
export function reviewAbsentFromResolvedGraph(
  reverseTreeOutput: string,
  expectation: AdvisoryExpectation,
): readonly string[] {
  const path = reverseTreeOutput.trim();
  if (path.length === 0) {
    return [];
  }
  const firstLine = path.split("\n")[0] ?? path;
  return [`${expectation.id} arrives from the resolved dependency graph through ${firstLine}`];
}
