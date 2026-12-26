import { spawn, spawnSync } from "node:child_process";
import { PassThrough, Writable } from "node:stream";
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

describe("attribution and acquisition claims", () => {
  it("rejects omitted WebView samples instead of masking a 100 MiB regression", () => {
    const input = comparison();
    expect(run("check", JSON.stringify(input)).status).toBe(0);
    const local = input.candidate.series[0];
    if (!local) throw new Error("fixture incomplete");
    for (const trial of local.trials) {
      if (!("idle" in trial)) throw new Error("fixture incomplete");
      for (const point of trial.idle) {
        const webview = point.members.find((member) => member.id === "webview");
        if (!webview) throw new Error("fixture incomplete");
        webview.pssBytes += 100 * 1048576;
      }
    }
    const complete = run("check", JSON.stringify(input));
    expect(complete.status).toBe(1);
    const result: unknown = JSON.parse(complete.stdout);
    if (!isRecord(result) || !Array.isArray(result.overruns)) throw new Error("invalid report");
    expect(result.overruns).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          metric: "idle-memory-peak",
          observed: 170,
          ceiling: 70,
          unit: "MiB",
        }),
      ]),
    );
    for (const trial of local.trials) {
      if (!("idle" in trial)) throw new Error("fixture incomplete");
      for (const point of trial.idle)
        point.members = point.members.filter((member) => member.id !== "webview");
    }
    const incomplete = run("check", JSON.stringify(input));
    expect(incomplete.status).toBe(2);
    expect(incomplete.stdout).toBe("");
    expect(incomplete.stderr).toContain("invalid");
  });

  it("rejects a final sample before the last input rather than masking a 400 MiB regression", () => {
    const input = comparison();
    const margin = input.policy.margins.find((row) => row.metric === "replay-rate");
    if (!margin) throw new Error("fixture incomplete");
    margin.margin = 1;
    expect(run("check", JSON.stringify(input)).status).toBe(0);
    const replay = input.candidate.series[1];
    if (!replay) throw new Error("fixture incomplete");
    for (const trial of replay.trials) {
      if (!("replay" in trial)) throw new Error("fixture incomplete");
      const final = trial.replay.at(-1);
      const app = final?.members.find((member) => member.id === "app");
      if (!final || !app) throw new Error("fixture incomplete");
      app.pssBytes += 400 * 1048576;
    }
    const complete = run("check", JSON.stringify(input));
    expect(complete.status).toBe(1);
    const result: unknown = JSON.parse(complete.stdout);
    if (!isRecord(result) || !Array.isArray(result.overruns)) throw new Error("invalid report");
    expect(result.overruns).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          metric: "replay-growth",
          observed: 700,
          ceiling: 300,
          unit: "MiB",
        }),
      ]),
    );
    for (const trial of replay.trials) {
      if (!("replay" in trial)) throw new Error("fixture incomplete");
      const final = trial.replay.at(-1);
      const app = final?.members.find((member) => member.id === "app");
      if (!final || !app) throw new Error("fixture incomplete");
      final.timeMs -= 100;
      app.pssBytes -= 400 * 1048576;
    }
    const incomplete = run("check", JSON.stringify(input));
    expect(incomplete.status).toBe(2);
    expect(incomplete.stdout).toBe("");
    expect(incomplete.stderr).toContain("invalid");
  });

  it.each(["measure", "check"])(
    "limits the %s CLI result to declared observations even when labels claim a package",
    (command) => {
      const input = comparison();
      expect(run("check", JSON.stringify(input)).status).toBe(0);
      for (const document of [input.baseline, input.candidate]) {
        document.origin = "observed";
        document.environment.kind = "packaged-native";
      }
      input.policy.scope = "package";
      input.policy.environment = "packaged-native";
      const document = command === "measure" ? input.candidate : input;
      const result = run(command, JSON.stringify(document));
      expect(result.status).toBe(0);
      const report: unknown = JSON.parse(result.stdout);
      expect(report).toMatchObject({
        evidence: {
          basis: "declared-observations",
          acquisition: "unverified",
          packageQualification: "not-established",
        },
      });
    },
  );
});

describe("strict JSON and drained baseline", () => {
  it.each(["literal", "escaped", "identical"])(
    "rejects %s duplicate JSON keys in an overrun document",
    (variant) => {
      const input = comparison();
      const trial = input.candidate.series[0]?.trials[4];
      if (!trial || !("launch" in trial)) throw new Error("fixture incomplete");
      trial.launch.coldReady += 100;
      const serialized = JSON.stringify(input);
      const control = run("check", serialized);
      expect(control.status).toBe(1);
      const report: unknown = JSON.parse(control.stdout);
      if (!isRecord(report) || !Array.isArray(report.overruns)) throw new Error("invalid report");
      expect(report.overruns).toEqual(
        expect.arrayContaining([
          expect.objectContaining({
            metric: "cold-start",
            observed: 240,
            ceiling: 140,
            unit: "ms",
          }),
        ]),
      );
      const key = variant === "escaped" ? '"\\u006dargin"' : '"margin"';
      const replacement = variant === "identical" ? 0 : 100;
      const duplicate = serialized.replace('"margin":0', `"margin":0,${key}:${replacement}`);
      expect(duplicate).not.toBe(serialized);
      const rejected = run("check", duplicate);
      expect(rejected.status).toBe(2);
      expect(rejected.stdout).toBe("");
      expect(rejected.stderr).toContain("duplicate");
    },
  );

  it("rejects an initial replay sample taken before drain while accepting equal timestamps", () => {
    const input = comparison();
    expect(run("check", JSON.stringify(input)).status).toBe(0);
    const trial = input.candidate.series[1]?.trials[0];
    if (!trial || !("replay" in trial)) throw new Error("fixture incomplete");
    const initial = trial.replay[0];
    if (!initial) throw new Error("fixture incomplete");
    initial.drainMs = 500;
    const result = run("check", JSON.stringify(input));
    expect(result.status).toBe(2);
    expect(result.stdout).toBe("");
    expect(result.stderr).toContain("invalid");
  });

  it("cannot hide a 10 MiB growth overrun in a pre-drain initial sample", () => {
    const input = comparison();
    const peak = input.policy.margins.find((row) => row.metric === "replay-peak");
    if (!peak) throw new Error("fixture incomplete");
    peak.margin = 10;
    expect(run("check", JSON.stringify(input)).status).toBe(0);
    const series = input.candidate.series[1];
    if (!series) throw new Error("fixture incomplete");
    for (const trial of series.trials) {
      if (!("replay" in trial)) throw new Error("fixture incomplete");
      const final = trial.replay.at(-1)?.members.find((member) => member.id === "app");
      if (!final) throw new Error("fixture incomplete");
      final.pssBytes += 10 * 1048576;
    }
    const control = run("check", JSON.stringify(input));
    expect(control.status).toBe(1);
    const report: unknown = JSON.parse(control.stdout);
    if (!isRecord(report) || !Array.isArray(report.overruns)) throw new Error("invalid report");
    expect(report.overruns).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          metric: "replay-growth",
          observed: 310,
          ceiling: 300,
          unit: "MiB",
        }),
      ]),
    );
    for (const trial of series.trials) {
      if (!("replay" in trial)) throw new Error("fixture incomplete");
      const initial = trial.replay[0];
      const app = initial?.members.find((member) => member.id === "app");
      if (!initial || !app) throw new Error("fixture incomplete");
      initial.drainMs = 500;
      app.pssBytes += 10 * 1048576;
    }
    const result = run("check", JSON.stringify(input));
    expect(result.status).toBe(2);
    expect(result.stdout).toBe("");
    expect(result.stderr).toContain("invalid");
  });
});

describe("cancellation while output is pending", () => {
  it.each([
    ["SIGINT", 130],
    ["SIGTERM", 143],
  ])("settles %s promptly, cleans up and cannot report later success", async (signal, code) => {
    vi.useFakeTimers();
    const input = new PassThrough();
    const errors = new PassThrough();
    const controller = new AbortController();
    let release: ((error?: Error | null) => void) | undefined;
    let notifyStarted: () => void = () => {
      throw new Error("write observer not initialized");
    };
    const started = new Promise<void>((resolve) => {
      notifyStarted = resolve;
    });
    let writes = 0;
    const output = new Writable({
      write(_chunk, _encoding, callback) {
        writes += 1;
        release = callback;
        notifyStarted();
      },
    });
    const completed = vi.fn<(status: number) => void>();
    const pending = runCli("measure", { input, output, errors, signal: controller.signal });
    const settled = pending.then((status) => {
      completed(status);
      return status;
    });
    input.end(JSON.stringify(observations()));
    try {
      await started;
      controller.abort(signal);
      await vi.advanceTimersByTimeAsync(0);
      expect(completed).toHaveBeenCalledOnce();
      expect(completed).toHaveBeenCalledWith(code);
      expect(input.listenerCount("data")).toBe(0);
      expect(input.listenerCount("end")).toBe(0);
      expect(output.listenerCount("error")).toBe(0);
      expect(output.listenerCount("close")).toBe(0);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      release?.();
      await settled;
      vi.useRealTimers();
    }
    expect(completed).toHaveBeenCalledOnce();
    expect(completed).toHaveBeenCalledWith(code);
    expect(writes).toBe(1);
  });
});

it("terminates the real CLI when its stdout pipe is blocked", async () => {
  const launcher = `
    const write = process.stdout.write.bind(process.stdout);
    write(Buffer.alloc(2 * 1024 * 1024, 32));
    process.stdout.write = (...args) => { process.stderr.write("WRITE_PENDING\\n"); return write(...args); };
    await import("./scripts/performance.ts");
  `;
  const child = spawn(
    process.execPath,
    ["--input-type=module", "-e", launcher, "scripts/performance.ts", "measure"],
    { stdio: ["pipe", "pipe", "pipe"] },
  );
  const exited = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>(
    (resolve, reject) => {
      child.once("error", reject);
      child.once("exit", (code, signal) => resolve({ code, signal }));
    },
  );
  const started = new Promise<void>((resolve, reject) => {
    let diagnostic = "";
    child.stderr.on("data", (chunk: Buffer) => {
      diagnostic += chunk.toString("utf8");
      if (diagnostic.includes("WRITE_PENDING\n")) resolve();
    });
    child.once("error", reject);
    child.once("exit", () => reject(new Error("CLI exited before the pending write")));
  });
  let phase = "startup";
  let deadline: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<never>((_resolve, reject) => {
    deadline = setTimeout(() => reject(new Error(`blocked-output deadline during ${phase}`)), 3000);
  });
  try {
    child.stdin.end(JSON.stringify(observations()));
    await Promise.race([started, timedOut]);
    phase = "termination";
    expect(child.kill("SIGTERM")).toBe(true);
    const result = await Promise.race([exited, timedOut]);
    expect(result).toEqual({ code: 143, signal: null });
  } finally {
    if (deadline !== undefined) clearTimeout(deadline);
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    await exited.catch(() => undefined);
    child.stdout.destroy();
    child.stderr.destroy();
  }
}, 10000);
