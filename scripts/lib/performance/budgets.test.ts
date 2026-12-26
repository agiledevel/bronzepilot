import { describe, expect, it } from "vitest";
import { checkBudgets } from "./budgets";
import { comparison } from "./examples";
import { isRecord } from "../validation";

describe("independently reviewed budgets", () => {
  it("passes exact equality and preserves invented provenance", () => {
    expect(checkBudgets(comparison())).toMatchObject({
      status: "pass",
      origin: "invented",
      overruns: [],
    });
  });
  it.each([
    "reason",
    "missing",
    "method",
    "digest",
    "class",
    "candidate",
    "unit",
    "duplicate",
    "unknown",
    "negative",
  ])("rejects %s drift", (fault) => {
    const good = comparison();
    expect(checkBudgets(good)).toMatchObject({ status: "pass" });
    const bad = comparison();
    if (fault === "reason")
      bad.policy.margins = bad.policy.margins.map((row, i) =>
        i === 0 ? { ...row, reason: "" } : row,
      );
    if (fault === "missing") bad.policy.margins.pop();
    if (fault === "method") bad.policy.methodVersion = "other";
    if (fault === "digest") bad.policy.baselineDigest = "e".repeat(64);
    if (fault === "class") bad.policy.environment = "packaged-native";
    if (fault === "candidate") bad.policy.candidateRevision = "f".repeat(40);
    if (fault === "unit")
      bad.policy.margins = bad.policy.margins.map((row, i) =>
        i === 0 ? { ...row, unit: "seconds" } : row,
      );
    if (fault === "duplicate") {
      const row = bad.policy.margins[0];
      if (!row) throw new Error("fixture incomplete");
      bad.policy.margins.push(row);
    }
    if (fault === "unknown")
      bad.policy.margins = bad.policy.margins.map((row, i) =>
        i === 0 ? { ...row, metric: "unknown" } : row,
      );
    if (fault === "negative")
      bad.policy.margins = bad.policy.margins.map((row, i) =>
        i === 0 ? { ...row, margin: -1 } : row,
      );
    expect(() => checkBudgets(bad)).toThrow(/invalid/i);
  });
});

it("does not let invented observations qualify a native budget", () => {
  const valid = comparison();
  expect(checkBudgets(valid)).toMatchObject({ status: "pass", origin: "invented" });
  const input = comparison();
  input.policy.scope = "package";
  input.policy.environment = "packaged-native";
  input.baseline.environment.kind = "packaged-native";
  input.candidate.environment.kind = "packaged-native";
  expect(() => checkBudgets(input)).toThrow(/invalid/i);
});

it("rejects comparison without an independently supplied policy", () => {
  const good = comparison();
  expect(checkBudgets(good)).toMatchObject({ status: "pass" });
  const input: Record<string, unknown> = structuredClone(good);
  delete input.policy;
  expect(() => checkBudgets(input)).toThrow(/invalid/i);
});

describe("reviewed conditions and comparison coverage", () => {
  it.each(["environment", "method", "state", "counts", "roster"])(
    "rejects both captures changing %s under the original policy",
    (field) => {
      const input = comparison();
      expect(checkBudgets(input)).toMatchObject({ status: "pass" });
      for (const document of [input.baseline, input.candidate]) {
        if (field === "environment") document.environment.cores = 8;
        if (field === "method") document.method.theme = "light";
        if (field === "state") document.applicationState = "other-state";
        if (field === "counts") document.counts.profiles = 1;
        if (field === "roster") {
          for (const series of document.series) {
            const member = series.roster.find((entry) => entry.id === "helper");
            if (!member) throw new Error("fixture incomplete");
            member.id = "helper-two";
            for (const trial of series.trials) {
              const points = "idle" in trial ? trial.idle : trial.replay;
              for (const point of points) {
                const sampled = point.members.find((entry) => entry.id === "helper");
                if (!sampled) throw new Error("fixture incomplete");
                sampled.id = "helper-two";
              }
            }
          }
        }
      }
      expect(() => checkBudgets(input)).toThrow(/invalid/i);
    },
  );
});

function captureCoverage(value: unknown) {
  if (
    !isRecord(value) ||
    !Array.isArray(value.series) ||
    !Array.isArray(value.missing) ||
    !Array.isArray(value.coverage)
  )
    throw new Error("capture coverage invalid");
  const series: unknown[] = value.series;
  const missing: unknown[] = value.missing;
  const coverage: unknown[] = value.coverage;
  return { series, missing, coverage };
}

function comparisonCoverage(report: unknown) {
  if (
    !isRecord(report) ||
    !isRecord(report.coverage) ||
    !Array.isArray(report.coverage.checkedLoads)
  )
    throw new Error("comparison coverage invalid");
  const checkedLoads: unknown[] = report.coverage.checkedLoads;
  return {
    checkedLoads,
    baseline: captureCoverage(report.coverage.baseline),
    candidate: captureCoverage(report.coverage.candidate),
  };
}

const environments = ["packaged-native", "test-webview", "browser", "simulated"] as const;
const coverageCases = environments.flatMap((environment) =>
  ["pass", "overrun"].map((status) => ({ environment, status })),
);

it.each(coverageCases)(
  "includes both captures and TP29 gaps in a $status comparison for $environment",
  ({ status, environment }) => {
    const input = comparison();
    for (const document of [input.baseline, input.candidate])
      document.environment.kind = environment;
    input.policy.environment = environment;
    input.policy.conditions.environment.kind = environment;
    if (status === "overrun") {
      const trial = input.candidate.series[0]?.trials[4];
      if (!trial || !("launch" in trial)) throw new Error("fixture incomplete");
      trial.launch.coldReady += 100;
    }
    const report: unknown = checkBudgets(input);
    expect(report).toMatchObject({ status });
    const result = comparisonCoverage(report);
    expect(result.checkedLoads).toEqual(expect.arrayContaining(["local", "synthetic"]));
    for (const capture of [result.baseline, result.candidate]) {
      expect(capture.series).toEqual(
        expect.arrayContaining([
          expect.objectContaining({ load: "local" }),
          expect.objectContaining({ load: "synthetic" }),
        ]),
      );
      const missing: unknown = capture.missing.find(
        (entry: unknown) => isRecord(entry) && entry.load === "real-cluster",
      );
      expect(
        isRecord(missing) && typeof missing.reason === "string" && missing.reason.trim().length > 0,
      ).toBe(true);
      for (const unavailable of environments.filter((kind) => kind !== environment)) {
        const absent: unknown = capture.missing.find(
          (entry: unknown) =>
            isRecord(entry) && entry.environment === unavailable && !("load" in entry),
        );
        expect(
          isRecord(absent) && typeof absent.reason === "string" && absent.reason.trim().length > 0,
        ).toBe(true);
      }
      for (const [scenario, target] of [
        ["profiles", 20],
        ["multi-cluster", 3],
        ["nodes", 100],
        ["discovery", 10000],
        ["paginated-query", null],
        ["virtualized-list", null],
        ["logs", null],
      ] as const) {
        const gap: unknown = capture.coverage.find(
          (entry: unknown) => isRecord(entry) && entry.scenario === scenario,
        );
        expect(gap).toMatchObject({ scenario, target, represented: 0, status: "unmeasured" });
        expect(
          isRecord(gap) && typeof gap.reason === "string" && gap.reason.trim().length > 0,
        ).toBe(true);
      }
    }
  },
);

it("reports imported cluster coverage instead of claiming the class is absent", () => {
  const input = comparison();
  const beforeReport: unknown = checkBudgets(input);
  expect(beforeReport).toMatchObject({ status: "pass" });
  for (const document of [input.baseline, input.candidate]) {
    const local = document.series[0];
    if (!local) throw new Error("fixture incomplete");
    document.series.push({
      ...structuredClone(local),
      workload: "imported-cluster",
      load: "real-cluster",
    });
  }
  const imported = input.baseline.series.at(-1);
  if (!imported) throw new Error("fixture incomplete");
  input.policy.conditions.workloads.push({
    workload: imported.workload,
    load: imported.load,
    roster: structuredClone(imported.roster),
  });
  input.policy.margins.push(
    ...input.policy.margins
      .filter((row) => row.load === "local")
      .map((row) => ({ ...row, load: "real-cluster" })),
  );
  const report: unknown = checkBudgets(input);
  expect(report).toMatchObject({ status: "pass" });
  expect(report).not.toEqual(beforeReport);
  const before = comparisonCoverage(beforeReport);
  expect(before.baseline.missing).toEqual(
    expect.arrayContaining([expect.objectContaining({ load: "real-cluster" })]),
  );
  const after = comparisonCoverage(report);
  expect(after.checkedLoads).toContain("real-cluster");
  for (const capture of [after.baseline, after.candidate]) {
    expect(capture.series).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ workload: "imported-cluster", load: "real-cluster" }),
      ]),
    );
    expect(capture.missing).not.toEqual(
      expect.arrayContaining([expect.objectContaining({ load: "real-cluster" })]),
    );
  }
});

it("rejects a policy without separately pinned measurement conditions", () => {
  const good = comparison();
  expect(checkBudgets(good)).toMatchObject({ status: "pass" });
  const input: Record<string, unknown> = structuredClone(good);
  if (!isRecord(input.policy)) throw new Error("fixture incomplete");
  delete input.policy.conditions;
  expect(() => checkBudgets(input)).toThrow(/invalid/i);
});
