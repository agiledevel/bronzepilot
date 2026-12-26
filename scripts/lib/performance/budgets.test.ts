import { describe, expect, it } from "vitest";
import { checkBudgets } from "./budgets";
import { comparison } from "./examples";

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
