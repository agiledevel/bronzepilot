import { describe, expect, it } from "vitest";
import { observations } from "./examples";
import { parseObservations } from "./observations";

function diagnostic(input: unknown): string {
  try {
    parseObservations(input);
    return "no error";
  } catch (error) {
    return String(error);
  }
}

describe("observation boundary", () => {
  it("accepts a complete invented record", () => {
    expect(parseObservations(observations())).toEqual(observations());
  });
  it.each(["environment", "revision", "origin", "unsafe", "unknown"])(
    "rejects %s without echoing input",
    (fault) => {
      const valid = observations();
      expect(parseObservations(valid)).toBeDefined();
      const input: Record<string, unknown> = structuredClone(valid);
      if (fault === "environment") delete input.environment;
      if (fault === "revision") input.source = { ...valid.source, revision: "abc" };
      if (fault === "origin") input.origin = "canary-secret";
      if (fault === "unsafe")
        input.counts = { ...valid.counts, nodes: Number.MAX_SAFE_INTEGER + 1 };
      if (fault === "unknown") input.extra = "canary-secret";
      expect(() => parseObservations(input)).toThrow(/invalid/i);
      expect(diagnostic(input)).not.toContain("canary-secret");
    },
  );
});

describe("classification and bounded observation input", () => {
  it.each(["simulated", "packaged-native", "test-webview", "browser"])(
    "keeps %s distinct",
    (kind) => {
      const input = observations();
      input.environment.kind = kind;
      const value = parseObservations(input);
      expect(value).toEqual(input);
    },
  );
  it("rejects excessive text without exposing a canary", () => {
    expect(parseObservations(observations())).toBeDefined();
    const input = observations();
    input.applicationState = "canary-secret".repeat(20);
    expect(() => parseObservations(input)).toThrow(/invalid/i);
  });
});

it.each(["depth", "series", "trials", "points"])("enforces the %s limit", (fault) => {
  const good = observations();
  expect(parseObservations(good)).toBeDefined();
  const input: Record<string, unknown> = structuredClone(good);
  if (fault === "depth") {
    let nested: unknown = 1;
    for (let i = 0; i < 17; i += 1) nested = { child: nested };
    input.extra = nested;
  }
  if (fault === "series")
    input.series = Array.from({ length: 9 }, () => structuredClone(good.series[0]));
  const series = good.series[0];
  const trial = series?.trials[0];
  if (!series || !trial || !("idle" in trial)) throw new Error("fixture incomplete");
  if (fault === "trials")
    input.series = [
      { ...series, trials: [...series.trials, structuredClone(trial)] },
      ...good.series.slice(1),
    ];
  if (fault === "points")
    trial.idle = Array.from({ length: 513 }, () =>
      structuredClone(trial.idle[0] ?? { timeMs: 0, members: [] }),
    );
  if (fault === "points") input.series = good.series;
  expect(() => parseObservations(input)).toThrow(/invalid/i);
});
