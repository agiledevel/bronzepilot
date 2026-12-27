import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { parseTalosFixtureArguments } from "./talos-fixture";
import type { TalosFixtureInvocation, TalosFixtureResult } from "./talos-fixture";
import { runTalosStreams } from "./talos-streams";

const PREFIX = "talos-stream-report ";
const CASES = [
  ["stall_exhaustion", "live_stall_exhausts_while_the_worker_is_suspended", 480_000],
  ["stall_resume", "live_stall_recovers_when_the_worker_resumes", 480_000],
  ["idle", "live_idle_stream_stays_current", 180_000],
  ["reboot", "live_reboot_asserts_outcome_against_measured_outage", 1_860_000],
  ["cancellation", "live_cancellation_during_reconnect_ends_promptly", 1_860_000],
] as const;
type CaseToken = (typeof CASES)[number][0];

const context = { cwd: "/synthetic/repo", environment: { SYNTHETIC_REFERENCE: "/synthetic/file" } };
const samples = readFileSync(
  new URL("../../tests/fixtures/talos-stream-reports.jsonl", import.meta.url),
  "utf8",
)
  .trim()
  .split("\n");
const SECRET = "synthetic-sensitive-output";

function report(name: CaseToken, changes: Readonly<Record<string, unknown>> = {}): string {
  return (
    PREFIX +
    JSON.stringify({
      case: name,
      run: 1,
      verdict: "pass",
      stage: "judge",
      cause: "none",
      cleanup: { state: "resolved", failures: [] },
      millis: { scheduling_delay: 1 },
      ...changes,
    })
  );
}

/** Libtest output with --nocapture: the first printed line shares the title line. */
function output(test: string, lines: readonly string[], passed = true): string {
  const body = [...lines, passed ? "ok" : "FAILED"].join("\n");
  const summary = passed ? "ok. 1 passed; 0 failed" : "FAILED. 0 passed; 1 failed";
  return `running 1 test\ntest ${test} ... ${body}\n\ntest result: ${summary}; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s\n`;
}

type Override = (name: CaseToken, test: string) => Partial<TalosFixtureResult> | undefined;

function drive(override: Override = () => undefined) {
  const calls: TalosFixtureInvocation[] = [];
  const run = () =>
    runTalosStreams(context, (call) => {
      calls.push(call);
      const found = CASES.find(([, test]) => call.args.includes(test));
      if (found === undefined) return { status: 1, signal: null, stdout: "" };
      const [name, test] = found;
      if (call.args.includes("--list"))
        return { status: 0, signal: null, stdout: `${test}: test\n` };
      return {
        status: 0,
        signal: null,
        stdout: output(test, [report(name)]),
        ...override(name, test),
      };
    });
  const live = () => calls.filter((call) => !call.args.includes("--list"));
  return { calls, live, run };
}

function failure(run: () => unknown): string {
  try {
    run();
  } catch (error) {
    return error instanceof Error ? error.message : "";
  }
  throw new Error("expected the stream suite to fail");
}

/** Makes the second case print `lines`, then expects a sanitized stop there. */
function stopsAtSecondCase(lines: readonly string[], result: Partial<TalosFixtureResult> = {}) {
  const suite = drive((name, test) =>
    name === "stall_resume"
      ? { stdout: output(test, [SECRET, ...lines], result.status === undefined), ...result }
      : undefined,
  );
  const message = failure(suite.run);
  expect(message).toContain("stall_resume");
  expect(message).not.toContain(SECRET);
  expect(suite.live()).toHaveLength(2);
  return message;
}

describe("Talos stream suite contract", () => {
  it("lists all five cases before running them with their time limits", () => {
    const suite = drive();
    expect(suite.run()).toEqual({ passed: CASES.map(([name]) => name), review: [] });
    const args = (test: string) => [
      "test",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--locked",
      "--test",
      "talos_fixture",
      "--",
      test,
      "--ignored",
      "--exact",
      "--test-threads=1",
      "--nocapture",
    ];
    expect(suite.calls.map((call) => call.args)).toEqual([
      ...CASES.map(([, test]) => [...args(test), "--list"]),
      ...CASES.map(([, test]) => args(test)),
    ]);
    expect(suite.live().map((call) => call.timeoutMs)).toEqual(CASES.map(([, , limit]) => limit));
    for (const call of suite.calls) {
      expect(call).toMatchObject({ command: "cargo", cwd: context.cwd, output: "capture" });
      expect(call.environment).toEqual(context.environment);
      expect(call.maxOutputBytes).toBeGreaterThan(0);
      expect(call.maxOutputBytes).toBeLessThanOrEqual(64 * 1024);
    }
  });

  it("runs nothing when a listing does not match", () => {
    const calls: TalosFixtureInvocation[] = [];
    expect(() =>
      runTalosStreams(context, (call) => {
        calls.push(call);
        return { status: 0, signal: null, stdout: "" };
      }),
    ).toThrow(/list/iu);
    expect(calls.every((call) => call.args.includes("--list"))).toBe(true);
  });

  it("returns a review separately and never as a pass", () => {
    const suite = drive((name, test) =>
      name === "stall_resume"
        ? { stdout: output(test, [samples[1] ?? ""]) }
        : name === "idle"
          ? { stdout: output(test, [samples[2] ?? ""]) }
          : undefined,
    );
    expect(suite.run()).toEqual({
      passed: ["stall_exhaustion", "idle", "reboot", "cancellation"],
      review: ["stall_resume"],
    });
  });

  it("accepts two unclear runs followed by a pass", () => {
    const unclear = (run: number) =>
      report("reboot", { run, verdict: "unclear", cause: "unclear_outage" });
    const suite = drive((name, test) =>
      name === "reboot"
        ? { stdout: output(test, [unclear(1), unclear(2), report("reboot", { run: 3 })]) }
        : undefined,
    );
    expect(suite.run().passed).toContain("reboot");
  });

  it.each(["failed", "pending", "unclear"])("stops at a %s verdict", (verdict) => {
    const line = report("stall_resume", { verdict, stage: "preflight", cause: "bad_result" });
    for (const status of [undefined, 101]) {
      const message = stopsAtSecondCase([line], status === undefined ? {} : { status });
      expect(message).toContain("preflight");
      expect(message).toContain("bad_result");
    }
  });

  it("stops at unresolved cleanup even with a pass verdict", () => {
    const line = report("stall_resume", {
      stage: "cleanup",
      cause: "resume_unconfirmed",
      cleanup: { state: "unresolved", failures: ["resume_unconfirmed"] },
    });
    expect(stopsAtSecondCase([line])).toContain("resume_unconfirmed");
  });

  const good = report("stall_resume");
  const unclear = report("stall_resume", { verdict: "unclear" });
  it.each([
    ["no report", []],
    ["a duplicate run", [good, good]],
    ["a run after a pass", [good, report("stall_resume", { run: 2 })]],
    ["a gap in run numbers", [report("stall_resume", { run: 2 })]],
    [
      "a fourth run",
      [
        unclear,
        report("stall_resume", { run: 2, verdict: "unclear" }),
        report("stall_resume", { run: 3, verdict: "unclear" }),
        report("stall_resume", { run: 4 }),
      ],
    ],
    ["malformed JSON", [`${PREFIX}{"case":`]],
    ["another case", [report("idle")]],
    ["an unknown verdict", [report("stall_resume", { verdict: "passed" })]],
    ["free text as cause", [report("stall_resume", { cause: `10.79.0.5 ${SECRET}` })]],
    ["an extra field", [report("stall_resume", { detail: SECRET })]],
    ["a missing cleanup", [report("stall_resume", { cleanup: undefined })]],
    ["a negative time", [report("stall_resume", { millis: { marker: -1 } })]],
    ["an oversized report", [report("stall_resume", { millis: { ["a".repeat(1100)]: 1 } })]],
  ])("fails on %s without showing output", (_kind, lines) => {
    expect(stopsAtSecondCase(lines)).not.toContain("10.79.0.5");
  });

  it.each([
    ["a timeout or signal", { status: null, signal: "SIGTERM" }],
    ["a start failure", { status: null }],
    ["a failed process", { status: 101 }],
    ["an output overflow", { outputLimitExceeded: true }],
  ])("fails on %s without showing output", (_kind, result) => {
    expect(stopsAtSecondCase([good], result)).not.toContain(PREFIX);
  });

  it("fails on an exit zero that ran no test", () => {
    const suite = drive(() => ({
      stdout:
        "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 15 filtered out; finished in 0.00s\n",
    }));
    expect(failure(suite.run)).toContain("stall_exhaustion");
    expect(suite.live()).toHaveLength(1);
  });

  // A review fails its own test, so libtest exits 101 with a FAILED summary.
  const review = (name: CaseToken, changes: Readonly<Record<string, unknown>> = {}) =>
    report(name, { verdict: "review", ...changes });
  const FAILED_EXIT = 101;

  it.each([
    ["one run", "stall_resume" as const, [review("stall_resume")]],
    [
      "the last of three runs",
      "reboot" as const,
      [
        report("reboot", { verdict: "unclear" }),
        report("reboot", { run: 2, verdict: "unclear" }),
        review("reboot", { run: 3 }),
      ],
    ],
  ])("keeps a review that exits nonzero after %s and goes on", (_kind, reviewedCase, lines) => {
    const suite = drive((name, test) =>
      name === reviewedCase
        ? { status: FAILED_EXIT, stdout: output(test, [SECRET, ...lines], false) }
        : undefined,
    );
    expect(suite.run()).toEqual({
      passed: CASES.map(([name]) => name).filter((name) => name !== reviewedCase),
      review: [reviewedCase],
    });
    expect(suite.live()).toHaveLength(5);
  });

  it("never counts a nonzero review as a pass", () => {
    const suite = drive((name, test) => ({
      status: FAILED_EXIT,
      stdout: output(test, [review(name)], false),
    }));
    expect(suite.run()).toEqual({ passed: [], review: CASES.map(([name]) => name) });
  });

  const reviewed = review("stall_resume");
  const unresolved = { state: "unresolved", failures: ["resume_unconfirmed"] };
  it.each([
    ["no report", []],
    ["malformed JSON", [`${PREFIX}{"case":`]],
    ["a truncated review", [reviewed.slice(0, -1)]],
    ["a second malformed line", [reviewed, `${PREFIX}{"case":`]],
    ["two reviews of one run", [reviewed, reviewed]],
    ["a run after a review", [reviewed, report("stall_resume", { run: 2 })]],
    ["a pass before the review", [report("stall_resume"), review("stall_resume", { run: 2 })]],
    ["a failure before the review", [report("stall_resume", { verdict: "failed" }), reviewed]],
    ["a gap in run numbers", [review("stall_resume", { run: 2 })]],
    ["another case", [review("idle")]],
    ["an extra field", [review("stall_resume", { detail: SECRET })]],
    ["free text as cause", [review("stall_resume", { cause: SECRET })]],
    ["a missing cleanup", [review("stall_resume", { cleanup: undefined })]],
    ["unresolved cleanup", [review("stall_resume", { cleanup: unresolved })]],
    ["a pass", [report("stall_resume")]],
  ])("does not read a nonzero exit with %s as a review", (_kind, lines) => {
    expect(stopsAtSecondCase(lines, { status: FAILED_EXIT })).not.toContain(PREFIX);
  });

  it.each([
    ["a signal", { status: null, signal: "SIGTERM" }],
    ["no exit status", { status: null }],
    ["another exit status", { status: 1 }],
    ["an output overflow", { status: FAILED_EXIT, outputLimitExceeded: true }],
  ])("fails on a valid review after %s", (_kind, result) => {
    expect(stopsAtSecondCase([reviewed], result)).not.toContain(PREFIX);
  });

  it.each([
    ["ran no test", "0 passed; 0 failed"],
    ["reports a passing test", "1 passed; 0 failed"],
  ])("fails on a nonzero review whose summary %s", (_kind, counts) => {
    const stdout = output(CASES[1][1], [reviewed], false).replace("0 passed; 1 failed", counts);
    expect(stdout).toContain(counts);
    expect(stopsAtSecondCase([], { status: FAILED_EXIT, stdout })).not.toContain(PREFIX);
  });

  /** Real libtest stdout of one failed test with --nocapture, footer included. */
  function failedOutput(test: string, lines: readonly string[]): string {
    const printed = lines.map((line) => `${line}\n`).join("");
    return `\nrunning 1 test\ntest ${test} ... ${printed}FAILED\n\nfailures:\n\nfailures:\n    ${test}\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.01s\n\n`;
  }

  it("keeps a review from real failed-test output with its failures footer", () => {
    const suite = drive((name, test) =>
      name === "stall_resume"
        ? { status: FAILED_EXIT, stdout: failedOutput(test, [SECRET, review(name)]) }
        : undefined,
    );
    expect(suite.run()).toEqual({
      passed: ["stall_exhaustion", "idle", "reboot", "cancellation"],
      review: ["stall_resume"],
    });
    expect(suite.live()).toHaveLength(5);
  });

  // Each differs from that accepted output in one way only.
  it.each(["failed", "pending"])("does not read a review after a %s run as a review", (verdict) => {
    const stdout = failedOutput(CASES[1][1], [
      SECRET,
      report("stall_resume", { verdict, cause: "bad_result" }),
      review("stall_resume", { run: 2 }),
    ]);
    expect(stopsAtSecondCase([], { status: FAILED_EXIT, stdout })).not.toContain(PREFIX);
  });

  it("fails on a review whose summary has one pass beside one failure", () => {
    const stdout = failedOutput(CASES[1][1], [SECRET, reviewed]).replace(
      "0 passed; 1 failed",
      "1 passed; 1 failed",
    );
    expect(stdout).toContain("1 passed; 1 failed");
    expect(stopsAtSecondCase([], { status: FAILED_EXIT, stdout })).not.toContain(PREFIX);
  });

  /** Passing control: the public launcher still refuses the dormant suite. */
  it("keeps --suite streams refused", () => {
    expect(() =>
      parseTalosFixtureArguments(["node", "script", "--suite", "streams"], "/synthetic/repo"),
    ).toThrow("--suite baseline is required.");
  });
});
