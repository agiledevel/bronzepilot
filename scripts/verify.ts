import { execFileSync, spawn } from "node:child_process";
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import process from "node:process";
import { parseArgs } from "node:util";

import {
  VERIFY_GROUPS,
  firstFailure,
  groupsForPaths,
  lanesForGroups,
  stripAnsi,
  testTotals,
} from "./lib/verify-plan.ts";
import type { VerifyGroup, VerifyLane, VerifyStep } from "./lib/verify-plan.ts";
import { acquireRunQueue } from "./lib/run-queue.ts";

/*
 * Runs the local checks in parallel lanes and prints only what a reader needs:
 * one line per step, the first failure, and the path of the complete log. Every
 * step keeps its own exit status, and one failure fails the command.
 */

const root = resolve(import.meta.dirname, "..");
const scratch = process.env.BRONZEPILOT_SCRATCH ?? join(homedir(), ".cache", "bronzepilot-scratch");
const runs = join(scratch, "verify");
const isWindows = process.platform === "win32";
const STEP_TIMEOUT_MS = 45 * 60_000;
const QUEUE_TIMEOUT_MS = 60 * 60_000;
const RETAINED_RUNS = 20;
/** Groups cheap enough to run while another checkout holds the queue. */
const LIGHT_GROUPS: ReadonlySet<VerifyGroup> = new Set(["quick", "docs"]);

interface StepResult {
  readonly step: VerifyStep;
  readonly outcome: "PASS" | "FAIL" | "SKIP";
}

function git(...args: string[]): string {
  return execFileSync("git", args, { cwd: root, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
}

/** Lists committed, uncommitted and untracked changes since the branch left main. */
function changedPaths(base: string): string[] {
  const start = git("merge-base", base, "HEAD").trim();
  return [
    ...git("diff", "--no-renames", "--name-only", "-z", start).split("\0"),
    ...git("ls-files", "--others", "--exclude-standard", "-z").split("\0"),
  ].filter((path) => path !== "");
}

function isVerifyGroup(value: string): value is VerifyGroup {
  return (VERIFY_GROUPS as readonly string[]).includes(value);
}

function selectGroups(values: {
  readonly all?: boolean | undefined;
  readonly only?: string | undefined;
  readonly base: string;
}): { groups: ReadonlySet<VerifyGroup>; reason: string } {
  if (values.all === true) {
    return { groups: new Set(VERIFY_GROUPS), reason: "--all" };
  }
  if (values.only !== undefined) {
    const names = values.only.split(",");
    const groups = names.filter(isVerifyGroup);
    if (groups.length !== names.length) {
      throw new Error(`--only accepts ${VERIFY_GROUPS.join(", ")}.`);
    }
    return { groups: new Set(groups), reason: "--only" };
  }
  const paths = changedPaths(values.base);
  return {
    groups: groupsForPaths(paths),
    reason: `${String(paths.length)} path(s) changed since ${values.base}`,
  };
}

/** Puts the repository's bootstrapped tools before the host's versions. */
function toolEnvironment(): NodeJS.ProcessEnv {
  const local = ["node/bin", "go/bin", "protoc/bin"]
    .map((directory) => join(root, ".tools", directory))
    .filter((directory) => existsSync(directory));
  return {
    ...process.env,
    PATH: [...local, process.env.PATH ?? ""].join(delimiter),
    RUSTDOCFLAGS: "-D warnings",
  };
}

function pruneRuns(): void {
  const old = readdirSync(runs).sort().slice(0, -RETAINED_RUNS);
  for (const name of old) {
    rmSync(join(runs, name), { recursive: true, force: true });
  }
}

async function runStep(
  step: VerifyStep,
  directory: string,
  env: NodeJS.ProcessEnv,
): Promise<StepResult> {
  const started = performance.now();
  const log = join(directory, `${step.name.replace(/[^\w-]+/gu, "-")}.log`);
  const handle = openSync(log, "w");
  const [command, ...args] = step.command;
  const status = await new Promise<string>((resolveStatus) => {
    const child = spawn(command, args, {
      cwd: join(root, step.directory ?? "."),
      env,
      shell: isWindows,
      stdio: ["ignore", handle, handle],
      timeout: STEP_TIMEOUT_MS,
    });
    child.once("error", (error) => {
      resolveStatus(`could not start: ${error.message}`);
    });
    child.once("close", (code, signal) => {
      resolveStatus(signal === null ? String(code) : `signal ${signal}`);
    });
  });
  closeSync(handle);
  const output = stripAnsi(readFileSync(log, "utf8"));
  writeFileSync(log, output);
  const outcome = status === "0" ? "PASS" : "FAIL";
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const detail = outcome === "PASS" ? testTotals(output) : `exit ${status}  ${log}`;
  console.log(`${outcome}  ${step.name.padEnd(24)}${seconds.padStart(7)}s  ${detail}`.trimEnd());
  if (outcome === "FAIL") {
    for (const line of firstFailure(output)) {
      console.log(`      ${line}`);
    }
  }
  return { step, outcome };
}

async function runLane(
  lane: VerifyLane,
  directory: string,
  env: NodeJS.ProcessEnv,
): Promise<StepResult[]> {
  const results: StepResult[] = [];
  let failed: string | undefined;
  for (const step of lane.steps) {
    if (failed === undefined) {
      const result = await runStep(step, directory, env);
      results.push(result);
      failed = result.outcome === "FAIL" ? step.name : undefined;
    } else {
      console.log(`SKIP  ${step.name}: not run after ${failed} failed`);
      results.push({ step, outcome: "SKIP" });
    }
  }
  return results;
}

async function main(): Promise<void> {
  const { values } = parseArgs({
    options: {
      all: { type: "boolean" },
      only: { type: "string" },
      base: { type: "string", default: "origin/main" },
    },
  });
  const { groups, reason } = selectGroups(values);
  const lanes = lanesForGroups(groups);
  if (lanes.length === 0) {
    console.log(`verify: nothing to check (${reason}).`);
    return;
  }
  const directory = join(runs, new Date().toISOString().replace(/[:.]/gu, "-"));
  mkdirSync(directory, { recursive: true });
  pruneRuns();
  const heavy = [...groups].some((group) => !LIGHT_GROUPS.has(group));
  // Heavy runs from every checkout wait for each other, so they never compete.
  const release = heavy
    ? await acquireRunQueue({
        timeoutMs: QUEUE_TIMEOUT_MS,
        onWait: () => {
          console.log("verify: waiting for another run on this host");
        },
      })
    : undefined;
  const started = performance.now();
  try {
    const dirty = git("status", "--porcelain").trim() === "" ? "" : " with uncommitted changes";
    console.log(
      `verify: ${[...groups].join(", ")} at ${git("rev-parse", "--short", "HEAD").trim()}${dirty} (${reason})`,
    );
    const env = toolEnvironment();
    const results = (await Promise.all(lanes.map((lane) => runLane(lane, directory, env)))).flat();
    const count = (outcome: StepResult["outcome"]): number =>
      results.filter((result) => result.outcome === outcome).length;
    const seconds = Math.round((performance.now() - started) / 1000);
    console.log(
      `verify: ${String(count("PASS"))} passed, ${String(count("FAIL"))} failed, ${String(count("SKIP"))} not run in ${String(seconds)}s. Logs: ${directory}`,
    );
    process.exitCode = count("FAIL") === 0 ? 0 : 1;
  } finally {
    await release?.();
  }
}

try {
  await main();
} catch (error: unknown) {
  process.stderr.write(`verify: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
