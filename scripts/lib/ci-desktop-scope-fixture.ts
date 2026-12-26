import { execFileSync, spawn } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { once } from "node:events";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../ci-desktop-scope.ts", import.meta.url));
const gitDeadlineMs = 5000;
const childBuffer = 1024 * 1024;
const windows = process.platform === "win32";
// Validation floor for supported Git versions. Discovery still supplies the removal set.
const requiredLocalNames = [
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_COMMON_DIR",
  "GIT_CONFIG",
  "GIT_CONFIG_COUNT",
  "GIT_CONFIG_PARAMETERS",
  "GIT_DIR",
  "GIT_GRAFT_FILE",
  "GIT_IMPLICIT_WORK_TREE",
  "GIT_INDEX_FILE",
  "GIT_NO_REPLACE_OBJECTS",
  "GIT_OBJECT_DIRECTORY",
  "GIT_PREFIX",
  "GIT_REPLACE_REF_BASE",
  "GIT_SHALLOW_FILE",
  "GIT_WORK_TREE",
];

/** Scenario inputs for the private CI scope test repository. */
export interface Scenario {
  readonly paths?: readonly string[];
  readonly missingEvidence?: boolean;
  readonly malformed?: boolean;
  readonly apiFailure?: boolean;
  readonly newBase?: boolean;
  readonly event?: string;
}

/** Copy the environment, removing Git-local names and trace controls from synthetic children. */
export function fixtureEnvironment(
  source: NodeJS.ProcessEnv,
  localNames: readonly string[],
): NodeJS.ProcessEnv {
  const key = (name: string): string => (windows ? name.toUpperCase() : name);
  const local = new Set(localNames.map(key));
  if (
    localNames.some((name) => !/^[A-Za-z_][A-Za-z0-9_]*$/u.test(name)) ||
    requiredLocalNames.some((name) => !local.has(name))
  ) {
    throw new Error("Invalid Git local environment discovery.");
  }
  return Object.fromEntries(
    Object.entries(source).filter(([name]) => {
      const normalized = key(name);
      return !local.has(normalized) && !/^GIT_TRACE(?:2)?(?:_|$)/u.test(normalized);
    }),
  );
}

/** A bounded Git subprocess request. The runner must honor cancellation and await owned descendants. */
export interface FixtureGitRequest {
  readonly args: readonly string[];
  readonly cwd: string;
  readonly env: NodeJS.ProcessEnv;
  readonly timeoutMs: number;
  readonly maxBuffer: number;
  readonly signal: AbortSignal;
}

/** Test-only runner; it owns and reaps its child chain before settling on cancellation. */
export interface FixtureProcessRunner {
  runGit(request: FixtureGitRequest): Promise<string>;
}

/** Test-only override for the default Git runner; it retains ownership and reports each child before it can settle. */
export interface FixtureGitCommand {
  readonly executable: string;
  readonly prefixArgs: readonly string[];
  /** Observe the owned child and logical Git arguments, excluding the executable prefix. */
  readonly onSpawn: (child: ChildProcess, args: readonly string[]) => void;
}

/** Test-only subprocess and cancellation controls. Distinguish GIT_DEADLINE from CALLER_CANCELLED in errors. */
export interface FixtureScopeOptions {
  readonly runner?: FixtureProcessRunner;
  readonly signal?: AbortSignal;
  readonly gitCommand?: FixtureGitCommand;
}

async function withDeadline<T>(
  caller: AbortSignal | undefined,
  timeoutMs: number,
  deadline: string,
  run: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const controller = new AbortController();
  const signal =
    caller === undefined ? controller.signal : AbortSignal.any([caller, controller.signal]);
  const timer = setTimeout(() => controller.abort(new Error(deadline)), timeoutMs);
  try {
    signal.throwIfAborted();
    // Let the owner settle before propagating the reason and releasing the fixture.
    const result = await run(signal);
    signal.throwIfAborted();
    return result;
  } finally {
    clearTimeout(timer);
  }
}

function stopChild(child: ChildProcess, stopTree: boolean): void {
  const pid = child.pid;
  if (pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
  if (!windows) {
    try {
      process.kill(-pid, "SIGKILL");
    } catch (error) {
      if (!(error instanceof Error && "code" in error && error.code === "ESRCH")) throw error;
    }
    return;
  }
  if (stopTree) {
    // The CLI launches Git synchronously. End that tree while its owned leader is live.
    execFileSync("taskkill.exe", ["/PID", String(pid), "/T", "/F"], {
      stdio: "ignore",
      timeout: 2000,
      killSignal: "SIGKILL",
    });
  } else {
    child.kill("SIGKILL");
  }
}

function runChild(
  executable: string,
  request: FixtureGitRequest,
  command?: FixtureGitCommand,
  stopTree = false,
): Promise<string> {
  return new Promise((resolveOutput, reject) => {
    const child = spawn(executable, [...(command?.prefixArgs ?? []), ...request.args], {
      cwd: request.cwd,
      env: request.env,
      detached: !windows,
      stdio: ["ignore", "pipe", "pipe"],
    });
    const output: Buffer[] = [];
    let stdoutBytes = 0;
    let stderrBytes = 0;
    let failure: Error | undefined;
    const stop = (): void => {
      try {
        stopChild(child, stopTree);
      } catch (error) {
        const stopFailure = new Error("Could not stop the fixture subprocess tree.", {
          cause: error,
        });
        failure = failure === undefined ? stopFailure : new AggregateError([failure, stopFailure]);
        child.kill("SIGKILL");
      }
    };
    const overflow = (): void => {
      if (failure !== undefined) return;
      failure = new Error("Fixture subprocess exceeded its output limit.");
      stop();
    };
    child.stdout.on("data", (chunk: Buffer) => {
      stdoutBytes += chunk.length;
      if (stdoutBytes <= request.maxBuffer) output.push(chunk);
      else overflow();
    });
    child.stderr.on("data", (chunk: Buffer) => {
      stderrBytes += chunk.length;
      if (stderrBytes > request.maxBuffer) overflow();
    });
    child.once("error", (error) => {
      failure ??= new Error("Could not run the fixture subprocess.", { cause: error });
    });
    child.once("close", (code, signal) => {
      request.signal.removeEventListener("abort", stop);
      if (request.signal.aborted && failure !== undefined) {
        reject(
          new AggregateError(
            [request.signal.reason, failure],
            "Fixture subprocess cancellation and cleanup failed.",
          ),
        );
      } else if (request.signal.aborted) reject(request.signal.reason);
      else if (failure !== undefined) reject(failure);
      else if (code === 0) resolveOutput(Buffer.concat(output).toString("utf8"));
      else reject(new Error(`Fixture subprocess terminated with ${String(signal ?? code)}.`));
    });
    request.signal.addEventListener("abort", stop, { once: true });
    if (request.signal.aborted) stop();
    try {
      command?.onSpawn(child, request.args);
    } catch (error) {
      failure = new Error("Fixture subprocess observer failed.", { cause: error });
      stop();
    }
  });
}

/** Run one scenario, closing the evidence server and removing private files on failure. */
export async function scope(
  scenario: Scenario = {},
  options?: FixtureScopeOptions,
): Promise<{ output: string; log: string; requests: number }> {
  await using cleanup = new AsyncDisposableStack();
  const root = mkdtempSync(join(tmpdir(), "talos-ci-scope-"));
  cleanup.defer(() => rmSync(root, { recursive: true, force: true }));
  const directory = realpathSync(root);
  const runGit = (
    args: readonly string[],
    env: NodeJS.ProcessEnv,
    maxBuffer: number,
  ): Promise<string> =>
    withDeadline(options?.signal, gitDeadlineMs, "GIT_DEADLINE", (signal) => {
      const request = { args, cwd: directory, env, maxBuffer, signal, timeoutMs: gitDeadlineMs };
      return options?.runner === undefined
        ? runChild(options?.gitCommand?.executable ?? "git", request, options?.gitCommand)
        : options.runner.runGit(request);
    });
  const discovery = await runGit(
    ["rev-parse", "--local-env-vars"],
    { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot },
    65536,
  );
  if (Buffer.byteLength(discovery) > 65536)
    throw new Error("Git local environment discovery exceeded its output limit.");
  const env = fixtureEnvironment(process.env, discovery.replace(/\r?\n$/u, "").split(/\r?\n/u));
  // Keep the private repository independent of system and user-supplied Git configuration.
  env.GIT_CONFIG_NOSYSTEM = "1";
  env.GIT_CONFIG_GLOBAL = join(directory, "gitconfig");
  writeFileSync(env.GIT_CONFIG_GLOBAL, "[maintenance]\n\tauto = false\n[gc]\n\tauto = 0\n");
  const git = async (...args: string[]): Promise<string> =>
    (await runGit(args, env, childBuffer)).trim();
  const commit = async (): Promise<string> => {
    await git(
      "-c",
      "user.name=Fixture",
      "-c",
      "user.email=fixture@example.invalid",
      "commit",
      "--allow-empty",
      "-m",
      "fixture",
    );
    return git("rev-parse", "HEAD");
  };
  await git("init", "--template=");
  const [worktree, gitDirectory, objectDirectory] = (
    await git("rev-parse", "--show-toplevel", "--absolute-git-dir", "--git-path", "objects")
  ).split(/\r?\n/u);
  if (
    worktree === undefined ||
    gitDirectory === undefined ||
    objectDirectory === undefined ||
    realpathSync(worktree) !== directory ||
    realpathSync(gitDirectory) !== join(directory, ".git") ||
    realpathSync(resolve(directory, objectDirectory)) !== join(directory, ".git", "objects")
  ) {
    throw new Error("Git initialized outside the private CI scope fixture.");
  }
  const verified = await commit();
  let head = verified;
  for (const path of scenario.paths ?? ["docs/ledger.md"]) {
    const file = resolve(directory, path);
    if (!file.startsWith(directory + sep))
      throw new Error("Path escaped the private CI scope fixture.");
    const parent = dirname(file);
    if (statSync(parent, { throwIfNoEntry: false })?.isDirectory() === false)
      throw new Error("CI scope fixture path parent is not a directory.");
    mkdirSync(parent, { recursive: true });
    writeFileSync(file, "fixture\n");
    await git("add", "--", path);
    head = await commit();
  }
  let requests = 0;
  const server = createServer((request, response) => {
    requests += 1;
    response.setHeader("content-type", "application/json");
    if (scenario.apiFailure) {
      response.writeHead(503).end(JSON.stringify({ message: "unavailable" }));
      return;
    }
    if (scenario.malformed) {
      response.end(JSON.stringify({ workflow_runs: "invalid" }));
      return;
    }
    response.end(
      JSON.stringify(
        request.url?.includes("/jobs?")
          ? {
              jobs: ["rust", "actions", "javascript-typescript"].map((language) => ({
                name: `CodeQL (${language})`,
                conclusion: "success",
                steps: [
                  {
                    name: "Require zero CodeQL results",
                    conclusion: scenario.missingEvidence ? "skipped" : "success",
                  },
                ],
              })),
            }
          : { workflow_runs: [{ id: 1, head_sha: verified }] },
      ),
    );
  });
  cleanup.defer(async () => {
    if (!server.listening) return;
    await new Promise<void>((done, fail) => {
      server.close((error) => (error === undefined ? done() : fail(error)));
      server.closeAllConnections();
    });
  });
  await once(server.listen(0, "127.0.0.1"), "listening");
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("No fixture server port.");
  }
  const output = join(directory, "outputs");
  writeFileSync(output, "");
  const log = await withDeadline(options?.signal, 10_000, "CLI_DEADLINE", (signal) =>
    runChild(
      process.execPath,
      {
        args: [script],
        cwd: directory,
        timeoutMs: 10_000,
        maxBuffer: childBuffer,
        signal,
        env: {
          ...env,
          CI_SCOPE_WORKFLOW: "security.yml",
          GITHUB_API_URL: `http://127.0.0.1:${String(address.port)}`,
          GITHUB_REPOSITORY: "fixture/repo",
          GITHUB_TOKEN: "synthetic-fixture-token",
          GITHUB_RUN_ID: "2",
          GITHUB_EVENT_NAME: scenario.event ?? "pull_request",
          PULL_REQUEST_HEAD_SHA: head,
          PULL_REQUEST_BASE_SHA: scenario.newBase ? head : verified,
          GITHUB_OUTPUT: output,
          GITHUB_STEP_SUMMARY: join(directory, "summary"),
        },
      },
      undefined,
      true,
    ),
  );
  return { output: readFileSync(output, "utf8"), log, requests };
}
