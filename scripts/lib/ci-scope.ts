import { isCommitSha, isRecord } from "./validation.ts";

/** A successful `Foundation checks` run that may hold earlier desktop evidence. */
export interface WorkflowRunSummary {
  readonly id: number;
  readonly headSha: string;
}

/** Rejects anything but a full lowercase commit SHA before it reaches a Git argument. */
export { isCommitSha };

/**
 * Reads the run list returned by the GitHub workflow-runs API.
 *
 * Runs keep the API's order, newest first. An entry without a numeric id or a
 * full commit SHA makes the whole payload invalid, so a changed API shape is
 * reported instead of being read as "no earlier evidence".
 */
export function parseWorkflowRuns(payload: unknown): WorkflowRunSummary[] {
  if (!isRecord(payload) || !Array.isArray(payload.workflow_runs)) {
    throw new Error("The workflow-runs response has no workflow_runs list.");
  }
  const runs: unknown[] = payload.workflow_runs;
  return runs.map((run) => {
    if (!isRecord(run) || typeof run.id !== "number" || !isCommitSha(run.head_sha)) {
      throw new Error("A workflow run entry has no numeric id or full head commit SHA.");
    }
    return { id: run.id, headSha: run.head_sha };
  });
}

/** Runners every pull request executes; the Intel macOS runner is extra evidence. */
const REQUIRED_RUNNERS = ["ubuntu-22.04", "macos-15", "windows-2022"] as const;
/** Lanes of `check.yml` that run once per desktop runner. */
const DESKTOP_LANES = ["helper", "rust", "package"] as const;
const DESKTOP_JOB = /^(?:shared$|(?:helper|rust|package) \()/u;

/**
 * Reports whether a run executed every desktop lane and all of them passed.
 *
 * A run that skipped the lanes reports them without a runner name, so it is not
 * evidence and never becomes the comparison base for a later change.
 */
export function desktopJobsPassed(payload: unknown): boolean {
  if (!isRecord(payload) || !Array.isArray(payload.jobs)) {
    throw new Error("The workflow-jobs response has no jobs list.");
  }
  const conclusions = new Map<string, unknown>();
  const jobs: unknown[] = payload.jobs;
  for (const job of jobs) {
    if (isRecord(job) && typeof job.name === "string" && DESKTOP_JOB.test(job.name)) {
      conclusions.set(job.name, job.conclusion);
    }
  }
  const required = [
    "shared",
    ...DESKTOP_LANES.flatMap((lane) => REQUIRED_RUNNERS.map((runner) => `${lane} (${runner})`)),
  ];
  return (
    required.every((name) => conclusions.has(name)) &&
    [...conclusions.values()].every((conclusion) => conclusion === "success")
  );
}

/**
 * Identifies a path that no desktop job reads: Markdown under `docs/`, Markdown
 * in the repository root, and the agent guidance under `.agents/`.
 *
 * Everything else counts as code. That includes `docs/verification/*.json`,
 * which `pnpm inventory:check` compares against the lockfiles.
 */
export function isDocumentationPath(path: string): boolean {
  if (path.startsWith(".agents/")) {
    return true;
  }
  if (!path.endsWith(".md")) {
    return false;
  }
  return path.startsWith("docs/") || !path.includes("/");
}
