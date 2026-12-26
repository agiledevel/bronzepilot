import { spawnSync } from "node:child_process";
import { PassThrough } from "node:stream";
import { describe, expect, it, vi } from "vitest";
import { runCli, writeResult } from "./performance";
import { comparison, observations } from "./lib/performance/examples";
import { isRecord } from "./lib/validation";

function run(command: string, input: string) {
  return spawnSync(process.execPath, ["scripts/performance.ts", command], {
    input,
    encoding: "utf8",
    timeout: 5000,
    maxBuffer: 1024 * 1024,
  });
}

describe("performance CLI with invented input", () => {
  it("measures a complete document", () => {
    const result = run("measure", JSON.stringify(observations()));
    expect(result.status).toBe(0);
    expect(JSON.parse(result.stdout)).toMatchObject({ status: "collected", origin: "invented" });
  });
  it("checks equality and reports a specific overrun", () => {
    const input = comparison();
    expect(run("check", JSON.stringify(input)).status).toBe(0);
    const last = input.candidate.series[0]?.trials[4];
    if (last === undefined || !("launch" in last))
      throw new Error("invented fixture is incomplete");
    last.launch.coldReady += 100;
    const result = run("check", JSON.stringify(input));
    expect(result.status).toBe(1);
    const report: unknown = JSON.parse(result.stdout);
    if (!isRecord(report) || !Array.isArray(report.overruns)) throw new Error("invalid report");
    expect(report.status).toBe("overrun");
    expect(report.overruns).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          metric: "cold-start",
          statistic: "p95",
          unit: "ms",
          observed: 240,
          ceiling: 140,
        }),
      ]),
    );
  });
  it.each([
    ["{", "malformed"],
    ["not-json", "malformed"],
    ["[".repeat(17) + "0" + "]".repeat(17), "depth"],
    ["x".repeat(8 * 1024 * 1024 + 1), "size"],
  ])("rejects malformed or excessive input without success or echo", (input, reason) => {
    expect(run("measure", JSON.stringify(observations())).status).toBe(0);
    const result = run("measure", input);
    expect(result.status).toBe(2);
    expect(result.stdout).toBe("");
    expect(result.stderr).toContain(reason);
    expect(result.stderr.length).toBeLessThan(1024);
    expect(result.stderr).not.toContain(input.slice(0, 100));
  });
});

describe("owned CLI streams", () => {
  it("times out without emitting success and releases stream listeners", async () => {
    vi.useFakeTimers();
    try {
      const input = new PassThrough();
      const output = new PassThrough();
      const errors = new PassThrough();
      const controller = new AbortController();
      const pending = runCli("measure", { input, output, errors, signal: controller.signal });
      const settled = vi.fn<(value: number) => void>();
      const observed = pending.then(settled, () => settled(-1));
      await vi.advanceTimersByTimeAsync(29999);
      expect(settled).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      expect(await pending).toBe(2);
      await observed;
      expect(output.read()).toBeNull();
      expect(input.listenerCount("data")).toBe(0);
      expect(input.listenerCount("end")).toBe(0);
      expect(vi.getTimerCount()).toBe(0);
      expect(String(errors.read())).toContain("timeout");
    } finally {
      vi.useRealTimers();
    }
  });
  it("cancels reading and releases listeners without partial output", async () => {
    const input = new PassThrough();
    const output = new PassThrough();
    const errors = new PassThrough();
    const controller = new AbortController();
    const pending = runCli("measure", { input, output, errors, signal: controller.signal });
    input.write("{");
    controller.abort();
    expect(await pending).toBe(130);
    expect(output.read()).toBeNull();
    expect(input.listenerCount("data")).toBe(0);
    expect(input.listenerCount("end")).toBe(0);
  });
});

it("maps termination to 143 and releases resources", async () => {
  vi.useFakeTimers();
  try {
    const input = new PassThrough();
    const output = new PassThrough();
    const errors = new PassThrough();
    const controller = new AbortController();
    const pending = runCli("measure", { input, output, errors, signal: controller.signal });
    controller.abort("SIGTERM");
    expect(await pending).toBe(143);
    expect(output.read()).toBeNull();
    expect(input.listenerCount("data")).toBe(0);
    expect(input.listenerCount("end")).toBe(0);
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});

it("reports input failure without partial output and releases listeners", async () => {
  const input = new PassThrough();
  const output = new PassThrough();
  const errors = new PassThrough();
  const controller = new AbortController();
  const pending = runCli("measure", { input, output, errors, signal: controller.signal });
  input.on("error", () => {});
  input.destroy(new Error("private-canary"));
  expect(await pending).toBe(2);
  expect(output.read()).toBeNull();
  const diagnostic = String(errors.read());
  expect(diagnostic).toContain("input");
  expect(diagnostic).not.toContain("private-canary");
  expect(input.listenerCount("data")).toBe(0);
  expect(input.listenerCount("end")).toBe(0);
});

it("bounds output without emitting a partial result", () => {
  const valid = new PassThrough();
  expect(writeResult(valid, { status: "collected" })).toBe(true);
  expect(String(valid.read())).toContain("collected");
  const oversized = new PassThrough();
  expect(writeResult(oversized, { text: "x".repeat(1024 * 1024 + 1) })).toBe(false);
  expect(oversized.read()).toBeNull();
});
