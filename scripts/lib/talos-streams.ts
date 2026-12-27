import { captureTalosStage } from "./talos-fixture.ts";
import type { TalosFixtureRunner } from "./talos-fixture.ts";

/** Where the dormant stream suite runs. It holds file references, never credentials. */
export interface TalosStreamContext {
  readonly cwd: string;
  readonly environment: Readonly<Record<string, string>>;
}

/** Case tokens by final verdict. A review needs a written explanation and is never a pass. */
export interface TalosStreamSummary {
  readonly passed: readonly string[];
  readonly review: readonly string[];
}

const CASES = [
  ["stall_exhaustion", "live_stall_exhausts_while_the_worker_is_suspended", 480_000],
  ["stall_resume", "live_stall_recovers_when_the_worker_resumes", 480_000],
  ["idle", "live_idle_stream_stays_current", 180_000],
  ["reboot", "live_reboot_asserts_outcome_against_measured_outage", 1_860_000],
  ["cancellation", "live_cancellation_during_reconnect_ends_promptly", 1_860_000],
] as const;
const PREFIX = "talos-stream-report ";
const CAUSES = new Set([
  "none",
  "work_timeout",
  "work_panicked",
  "action_failed",
  "marker_missing",
  "bad_result",
  "attempts_unobserved",
  "unclear_outage",
  "identity_mismatch",
  "already_stopped",
  "identity_changed",
  "stop_command_pending",
  "resume_command_pending",
  "resume_failed",
  "resume_unconfirmed",
  "reboot_client_running",
  "reboot_failed",
  "stream_shutdown_timeout",
  "probe_shutdown_timeout",
  "worker_not_running",
  "signals_unbound",
]);
const STAGES = new Set(["preflight", "work", "judge", "cleanup"]);
const VERDICTS = new Set(["pass", "review", "pending", "unclear", "failed"]);
const MILLIS = new Set([
  "marker",
  "terminal",
  "replacement",
  "interrupt_to_marker",
  "scheduling_delay",
]);

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function token(value: unknown, allowed: ReadonlySet<string>): value is string {
  return typeof value === "string" && allowed.has(value);
}

function readReport(line: string, name: string, run: number) {
  const payload = line.slice(PREFIX.length);
  if (Buffer.byteLength(payload) > 1024) return undefined;
  let value: unknown;
  try {
    value = JSON.parse(payload);
  } catch {
    return undefined;
  }
  if (
    !record(value) ||
    Object.keys(value).length !== 7 ||
    value.case !== name ||
    value.run !== run ||
    !token(value.verdict, VERDICTS) ||
    !token(value.stage, STAGES) ||
    !token(value.cause, CAUSES) ||
    !record(value.cleanup) ||
    Object.keys(value.cleanup).length !== 2 ||
    !Array.isArray(value.cleanup.failures) ||
    value.cleanup.failures.length > 6 ||
    !value.cleanup.failures.every((cause: unknown) => token(cause, CAUSES) && cause !== "none") ||
    (value.cleanup.state !== "resolved" && value.cleanup.state !== "unresolved") ||
    (value.cleanup.state === "resolved") !== (value.cleanup.failures.length === 0) ||
    !record(value.millis) ||
    !Object.entries(value.millis).every(
      ([key, time]) =>
        MILLIS.has(key) && typeof time === "number" && Number.isSafeInteger(time) && time >= 0,
    )
  ) {
    return undefined;
  }
  return {
    verdict: value.verdict,
    stage: value.stage,
    cause: value.cause,
    resolved: value.cleanup.state === "resolved",
  };
}

function caseVerdict(
  name: string,
  test: string,
  stdout: string,
  status: number | null,
): "pass" | "review" {
  const malformed = () => new Error("Talos stream " + name + " judge bad_result.");
  const lines = stdout.trim().split(/\r?\n/u).filter(Boolean);
  const title = "test " + test + " ... ";
  const header = lines[1];
  const passed = status === 0;
  const summary = passed
    ? /^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out; finished in \d+(?:\.\d+)?s$/u
    : /^test result: FAILED\. 0 passed; 1 failed; 0 ignored; 0 measured; \d+ filtered out; finished in \d+(?:\.\d+)?s$/u;
  if (
    (status !== 0 && status !== 101) ||
    lines[0] !== "running 1 test" ||
    header === undefined ||
    !header.startsWith(title) ||
    !summary.test(lines.at(-1) ?? "")
  ) {
    throw malformed();
  }
  const body = [header.slice(title.length), ...lines.slice(2, -1)];
  if (
    !passed &&
    body.at(-1) === "    " + test &&
    body.at(-2) === "failures:" &&
    body.at(-3) === "failures:"
  ) {
    body.splice(-3);
  }
  if (
    body.pop() !== (passed ? "ok" : "FAILED") ||
    body.some((line) => /^(?:running \d+ tests?\b|test |test result:|ok$|FAILED$)/u.test(line))
  ) {
    throw malformed();
  }
  const reports = body.filter((line) => line.startsWith(PREFIX));
  if (reports.length === 0 || reports.length > 3) throw malformed();
  for (const [index, line] of reports.entries()) {
    const report = readReport(line, name, index + 1);
    if (report === undefined) throw malformed();
    const last = index === reports.length - 1;
    if (!last && report.verdict === "unclear" && report.resolved) continue;
    if (last && report.resolved) {
      if (report.verdict === "review") return "review";
      if (report.verdict === "pass" && passed) return "pass";
    }
    throw new Error("Talos stream " + name + " " + report.stage + " " + report.cause + ".");
  }
  throw malformed();
}

/** Lists the five exact cases first, then tallies their validated final verdicts. */
export function runTalosStreams(
  context: TalosStreamContext,
  runner: TalosFixtureRunner,
): TalosStreamSummary {
  const tests = CASES.map(([name, test, timeoutMs]) => ({
    name,
    test,
    timeoutMs,
    invocation: {
      ...context,
      command: "cargo",
      args: [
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
      ],
      output: "capture" as const,
      maxOutputBytes: 64 * 1024,
    },
  }));
  for (const { name, test, invocation } of tests) {
    const listing = captureTalosStage(runner, "Talos stream " + name + " listing", {
      ...invocation,
      args: [...invocation.args, "--list"],
      timeoutMs: 180_000,
    });
    const lines = listing.stdout.trim().split(/\r?\n/u).filter(Boolean);
    if (
      listing.status !== 0 ||
      lines[0] !== test + ": test" ||
      lines.length > 2 ||
      (lines.length === 2 && lines[1] !== "1 test, 0 benchmarks")
    ) {
      throw new Error("Talos stream " + name + " listing bad_result.");
    }
  }
  const passed: string[] = [];
  const review: string[] = [];
  for (const { name, test, timeoutMs, invocation } of tests) {
    const result = captureTalosStage(runner, "Talos stream " + name + " work", {
      ...invocation,
      timeoutMs,
    });
    const verdict = caseVerdict(name, test, result.stdout, result.status);
    (verdict === "pass" ? passed : review).push(name);
  }
  return { passed, review };
}
