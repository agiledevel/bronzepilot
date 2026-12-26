import { describe, expect, it } from "vitest";
import type { AdvisoryExpectation } from "./advisories";
import {
  parseAuditReport,
  reviewAbsentFromResolvedGraph,
  reviewAdvisoryBaseline,
} from "./advisories";

const zvariant = {
  kind: "unmaintained",
  package: { name: "zvariant", version: "4.2.0" },
  advisory: { id: "RUSTSEC-2026-0370", title: "zvariant is unmaintained" },
};
const zbusNames = {
  kind: "unmaintained",
  package: { name: "zbus_names", version: "3.0.0" },
  advisory: { id: "RUSTSEC-2026-0371", title: "zbus_names is unmaintained" },
};
const zvariantDerive = {
  kind: "unmaintained",
  package: { name: "zvariant_derive", version: "4.2.0" },
  advisory: { id: "RUSTSEC-2026-0372", title: "zvariant_derive is unmaintained" },
};

const recordedReport = {
  vulnerabilities: { found: false, count: 0, list: [] },
  warnings: { unmaintained: [zbusNames, zvariant, zvariantDerive] },
};
const recordedExpectations = recordedReport.warnings.unmaintained.map((finding) => ({
  id: finding.advisory.id,
  crate: finding.package.name,
  version: finding.package.version,
  kind: finding.kind,
  rationale: "Historical fixture for an advisory outside the resolved graph.",
}));

describe("advisory baseline review", () => {
  it("reads both advisory sections from the scanner report", () => {
    const report = {
      vulnerabilities: {
        found: true,
        count: 1,
        list: [
          {
            package: { name: "serde_json", version: "1.0.151" },
            advisory: { id: "RUSTSEC-2099-0002" },
          },
        ],
      },
      warnings: { unmaintained: [zvariant] },
    };
    expect(parseAuditReport(report)).toEqual([
      { id: "RUSTSEC-2099-0002", crate: "serde_json", version: "1.0.151", kind: "list" },
      { id: "RUSTSEC-2026-0370", crate: "zvariant", version: "4.2.0", kind: "unmaintained" },
    ]);
  });

  it("fails on malformed, partial, or differently shaped scanner output", () => {
    expect(() => parseAuditReport(null)).toThrow("report shape");
    expect(() => parseAuditReport({ vulnerabilities: [] })).toThrow("report shape");
    expect(() =>
      parseAuditReport({ vulnerabilities: { list: [] }, warnings: { unsound: 4 } }),
    ).toThrow("unsound list");
    expect(() =>
      parseAuditReport({
        vulnerabilities: { list: [{ package: { name: "x" }, advisory: { id: "RUSTSEC-1" } }] },
      }),
    ).toThrow("list advisory identity");
    expect(() =>
      parseAuditReport({
        vulnerabilities: { list: ["not-an-advisory"] },
        warnings: {},
      }),
    ).toThrow("list advisory shape");
    expect(() =>
      parseAuditReport({
        vulnerabilities: { list: [] },
        warnings: null,
      }),
    ).toThrow("report section");
  });

  it("accepts exactly the recorded baseline", () => {
    expect(reviewAdvisoryBaseline([])).toEqual([]);
    expect(reviewAdvisoryBaseline(parseAuditReport(recordedReport), recordedExpectations)).toEqual(
      [],
    );
  });

  it("demands a deliberate revision when a recorded advisory disappears", () => {
    const report = {
      vulnerabilities: { list: [] },
      warnings: { unmaintained: [zvariant] },
    };
    expect(reviewAdvisoryBaseline(parseAuditReport(report), recordedExpectations)).toEqual([
      "Recorded advisory RUSTSEC-2026-0371 (zbus_names 3.0.0) is no longer reported; revise the record deliberately.",
      "Recorded advisory RUSTSEC-2026-0372 (zvariant_derive 4.2.0) is no longer reported; revise the record deliberately.",
    ]);
  });

  it("rejects an unrecorded advisory instead of suppressing it", () => {
    const report = {
      ...recordedReport,
      vulnerabilities: {
        list: [
          {
            kind: "info",
            package: { name: "openssl", version: "0.10.0" },
            advisory: { id: "RUSTSEC-2099-0001" },
          },
        ],
      },
    };
    expect(reviewAdvisoryBaseline(parseAuditReport(report), recordedExpectations)).toEqual([
      "Unrecorded advisory RUSTSEC-2099-0001 in openssl 0.10.0 (info).",
    ]);
  });

  it("rejects a recorded version or kind drift and demands a deliberate revision", () => {
    const report = {
      vulnerabilities: { list: [] },
      warnings: {
        unmaintained: [zbusNames, zvariantDerive],
        unsound: [
          { ...zvariant, kind: "unsound", package: { name: "zvariant", version: "4.2.1" } },
        ],
      },
    };
    expect(reviewAdvisoryBaseline(parseAuditReport(report), recordedExpectations)).toEqual([
      "Advisory RUSTSEC-2026-0370 drifted to zvariant 4.2.1 (unsound); the record expects zvariant 4.2.0 (unmaintained).",
    ]);
  });

  it("requires every recorded crate to stay out of the resolved graph", () => {
    const expectation = expectationFor("RUSTSEC-2026-0370");
    expect(reviewAbsentFromResolvedGraph("", expectation)).toEqual([]);
    expect(reviewAbsentFromResolvedGraph("  \n", expectation)).toEqual([]);
    expect(
      reviewAbsentFromResolvedGraph(
        "zvariant v4.2.0\n└── secret-service v4.0.0\n    └── keyring v3.6.3",
        expectation,
      ),
    ).toEqual([
      "RUSTSEC-2026-0370 arrives from the resolved dependency graph through zvariant v4.2.0",
    ]);
  });
});

function expectationFor(id: string): AdvisoryExpectation {
  const entry = recordedExpectations.find((item) => item.id === id);
  if (entry === undefined) {
    throw new Error(`the advisory record has no ${id} entry`);
  }
  return entry;
}
