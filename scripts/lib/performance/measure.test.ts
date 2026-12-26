import { describe, expect, it } from "vitest";
import { observations } from "./examples";
import { measure } from "./measure";
import { isRecord } from "../validation";

function report() {
  const value = measure(observations());
  if (!isRecord(value) || !Array.isArray(value.metrics) || !Array.isArray(value.coverage))
    throw new Error("invalid report");
  return value;
}

const metric = (name: string, values: number[], unit: string) => ({
  name,
  workload: name.startsWith("replay-") ? "terminal-replay" : "local",
  environment: "simulated",
  load: name.startsWith("replay-") ? "synthetic" : "local",
  origin: "invented",
  values,
  n: 5,
  min: Math.min(...values),
  p50: [...values].sort((a, b) => a - b)[2],
  p95: Math.max(...values),
  max: Math.max(...values),
  unit,
});

describe("measurement of invented traces", () => {
  it("keeps launch pairs and navigation destinations separate and retains the tail", () => {
    expect(report().metrics).toEqual(
      expect.arrayContaining([
        metric("cold-start", [100, 110, 120, 130, 140], "ms"),
        metric("warm-start", [60, 70, 80, 90, 100], "ms"),
        metric("navigation-talos", [10, 10, 10, 10, 10], "ms"),
        metric("navigation-workloads", [20, 20, 20, 20, 20], "ms"),
        metric("navigation-settings", [30, 30, 30, 30, 30], "ms"),
        metric("navigation-home", [40, 40, 40, 40, 40], "ms"),
      ]),
    );
  });
  it("computes two busy cores and resource growth from actual observations", () => {
    expect(report().metrics).toEqual(
      expect.arrayContaining([
        metric("idle-cpu-mean", [200, 200, 200, 200, 200], "%"),
        metric("idle-cpu-peak", [200, 200, 200, 200, 200], "%"),
        metric("idle-memory-mean", [40, 40, 40, 40, 40], "MiB"),
        metric("idle-memory-peak", [70, 70, 70, 70, 70], "MiB"),
        metric("replay-growth", [300, 300, 300, 300, 300], "MiB"),
        metric("replay-rate", [60, 60, 60, 60, 60], "MiB/min"),
        metric("replay-peak", [320, 320, 320, 320, 320], "MiB"),
      ]),
    );
  });
  it("lists unmeasured scale coverage", () => {
    for (const target of [20, 3, 100, 10000]) {
      expect(report().coverage).toEqual(
        expect.arrayContaining([expect.objectContaining({ target, status: "unmeasured" })]),
      );
    }
  });
});

describe("invalid and separated synthetic traces", () => {
  it.each([
    "swapped-launch",
    "readiness",
    "missing-tick",
    "counter-reset",
    "duplicate-member",
    "vanished-member",
    "late-tick",
    "reversed-time",
    "missing-navigation",
    "stalled",
    "undrained",
    "overlapping-replay",
    "unclean-close",
    "probe-overflow",
    "probe-reset",
    "stitched-subscription",
  ])("rejects %s after accepting a complete trace", (fault) => {
    const input = observations();
    expect(measure(input)).toBeDefined();
    const local = input.series[0]?.trials[0];
    const replay = input.series[1]?.trials[0];
    if (!local || !("launch" in local) || !replay || !("replay" in replay))
      throw new Error("fixture incomplete");
    const idlePoint = local.idle[1];
    const replayPoint = replay.replay[1];
    if (!idlePoint || !replayPoint) throw new Error("fixture incomplete");
    if (fault === "swapped-launch") local.launch.coldRequest = 500;
    if (fault === "readiness") local.launch.coldHomeVisible = false;
    if (fault === "missing-tick") local.idle.splice(10, 1);
    if (fault === "counter-reset") {
      const third = local.idle[2];
      if (!third || !third.members[0]) throw new Error("fixture incomplete");
      third.members[0].cpuMs = 1;
    }
    if (fault === "duplicate-member") idlePoint.members.push({ id: "app", cpuMs: 1, pssBytes: 1 });
    if (fault === "vanished-member") idlePoint.members.pop();
    if (fault === "late-tick") idlePoint.timeMs += 101;
    if (fault === "reversed-time") idlePoint.timeMs = -1;
    if (fault === "missing-navigation") local.navigation.pop();
    if (fault === "stalled") replayPoint.completed = 0;
    if (fault === "undrained") replayPoint.drained = false;
    if (fault === "overlapping-replay") replayPoint.drainMs = 2200;
    if (fault === "unclean-close") replay.replayClosed = false;
    if (fault === "probe-overflow")
      replay.probe.events.push({
        sequence: 257,
        kind: "replacement",
        connection: 2,
        subscription: "invented-subscription",
      });
    const reconnect = replay.probe.events[128];
    if (!reconnect) throw new Error("fixture incomplete");
    if (fault === "probe-reset") reconnect.sequence = 1;
    if (fault === "stitched-subscription") reconnect.subscription = "other-subscription";
    expect(() => measure(input)).toThrow(/invalid/i);
  });
  it("retains negative growth and its actual rate", () => {
    const input = observations();
    const series = input.series[1];
    if (!series) throw new Error("fixture incomplete");
    for (const trial of series.trials) {
      if (!("replay" in trial)) throw new Error("fixture incomplete");
      for (const point of trial.replay) {
        const app = point.members[0];
        if (!app) throw new Error("fixture incomplete");
        app.pssBytes = 333447168 - (point.timeMs / 1000) * 1048576;
      }
    }
    const value = measure(input);
    if (!isRecord(value) || !Array.isArray(value.metrics)) throw new Error("invalid report");
    expect(value.metrics).toContainEqual(
      metric("replay-growth", [-300, -300, -300, -300, -300], "MiB"),
    );
    expect(value.metrics).toContainEqual(
      metric("replay-rate", [-60, -60, -60, -60, -60], "MiB/min"),
    );
  });
});

it("keeps local, synthetic and imported cluster observations separate", () => {
  const input = observations();
  const local = input.series[0];
  if (!local) throw new Error("fixture incomplete");
  input.series.push({
    ...structuredClone(local),
    workload: "imported-cluster",
    load: "real-cluster",
  });
  const result = measure(input);
  expect(
    result.metrics.filter((entry) => entry.name === "cold-start").map((entry) => entry.load),
  ).toEqual(["local", "real-cluster"]);
  expect(
    result.metrics.filter((entry) => entry.name === "replay-growth").map((entry) => entry.load),
  ).toEqual(["synthetic"]);
});

it("lists missing milestone scenarios with reasons and represented counts", () => {
  const value = measure(observations());
  for (const scenario of [
    "profiles",
    "multi-cluster",
    "discovery",
    "paginated-query",
    "virtualized-list",
    "logs",
  ]) {
    const entry = value.coverage.find((item) => item.scenario === scenario);
    expect(entry).toMatchObject({ status: "unmeasured", represented: 0 });
    expect(entry?.reason.trim().length).toBeGreaterThan(0);
  }
});

describe("independent process attribution", () => {
  it.each(["local", "terminal-replay"])(
    "requires an independently supplied %s roster",
    (workload) => {
      const good = observations();
      expect(measure(good)).toBeDefined();
      const input: Record<string, unknown> = structuredClone(good);
      input.series = good.series.map((series) => {
        if (series.workload !== workload) return series;
        const { roster, ...withoutRoster } = series;
        if (roster.length === 0) throw new Error("fixture incomplete");
        return withoutRoster;
      });
      expect(() => measure(input)).toThrow(/invalid/i);
    },
  );
  it.each(["local", "terminal-replay"])(
    "requires the declared WebView at tick zero and every %s tick",
    (workload) => {
      const input = observations();
      expect(measure(input)).toBeDefined();
      const series = input.series.find((item) => item.workload === workload);
      if (!series) throw new Error("fixture incomplete");
      for (const trial of series.trials) {
        const points = "idle" in trial ? trial.idle : trial.replay;
        for (const point of points)
          point.members = point.members.filter((member) => member.id !== "webview");
      }
      expect(() => measure(input)).toThrow(/invalid/i);
    },
  );
  it.each(["local", "terminal-replay"])(
    "requires the WebView role in the independent %s roster",
    (workload) => {
      const input = observations();
      expect(measure(input)).toBeDefined();
      const series = input.series.find((item) => item.workload === workload);
      if (!series) throw new Error("fixture incomplete");
      series.roster = series.roster.filter((member) => member.role !== "webview");
      for (const trial of series.trials) {
        const points = "idle" in trial ? trial.idle : trial.replay;
        for (const point of points)
          point.members = point.members.filter((member) => member.id !== "webview");
      }
      expect(() => measure(input)).toThrow(/invalid/i);
    },
  );
  it.each(["application", "helper", "webview"])(
    "rejects a missing %s role even when tick members are present",
    (role) => {
      const input = observations();
      expect(measure(input)).toBeDefined();
      const series = input.series[0];
      if (!series) throw new Error("fixture incomplete");
      series.roster = series.roster.filter((member) => member.role !== role);
      expect(() => measure(input)).toThrow(/invalid/i);
    },
  );
  it.each([
    ["local", "application", "app"],
    ["local", "helper", "helper"],
    ["local", "webview", "webview"],
    ["terminal-replay", "application", "app"],
    ["terminal-replay", "helper", "helper"],
    ["terminal-replay", "webview", "webview"],
  ])("rejects %s when %s is omitted from both roster and every sample", (workload, role, id) => {
    const input = observations();
    expect(measure(input)).toBeDefined();
    const series = input.series.find((item) => item.workload === workload);
    if (!series) throw new Error("fixture incomplete");
    series.roster = series.roster.filter((member) => member.role !== role);
    for (const trial of series.trials) {
      const points = "idle" in trial ? trial.idle : trial.replay;
      for (const point of points)
        point.members = point.members.filter((member) => member.id !== id);
    }
    expect(() => measure(input)).toThrow(/invalid/i);
  });
});

describe("final replay sample ordering", () => {
  it.each(["before-input", "before-drain"])(
    "rejects final sample %s while accepting the equality boundary",
    (fault) => {
      const input = observations();
      expect(measure(input)).toBeDefined();
      const trial = input.series[1]?.trials[0];
      if (!trial || !("replay" in trial)) throw new Error("fixture incomplete");
      const final = trial.replay.at(-1);
      if (!final) throw new Error("fixture incomplete");
      if (fault === "before-input") final.timeMs -= 100;
      if (fault === "before-drain") final.drainMs += 50;
      expect(() => measure(input)).toThrow(/invalid/i);
    },
  );
});
