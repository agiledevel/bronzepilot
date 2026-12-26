import { execFile, execFileSync } from "node:child_process";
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
import { promisify } from "node:util";

const exec = promisify(execFile);
const script = fileURLToPath(new URL("../ci-desktop-scope.ts", import.meta.url));
const childOptions = { encoding: "utf8", killSignal: "SIGKILL", maxBuffer: 1024 * 1024 } as const;

/** Scenario inputs for the private CI scope test repository. */
export interface Scenario {
  readonly paths?: readonly string[];
  readonly missingEvidence?: boolean;
  readonly malformed?: boolean;
  readonly apiFailure?: boolean;
  readonly newBase?: boolean;
  readonly event?: string;
}

/** Copy the environment, removing only the validated Git-local names. */
export function fixtureEnvironment(
  source: NodeJS.ProcessEnv,
  localNames: readonly string[],
): NodeJS.ProcessEnv {
  if (
    !localNames.includes("GIT_DIR") ||
    localNames.some((name) => !/^[A-Za-z_][A-Za-z0-9_]*$/u.test(name))
  ) {
    throw new Error("Invalid Git local environment discovery.");
  }
  const key = (name: string): string => (process.platform === "win32" ? name.toUpperCase() : name);
  const local = new Set(localNames.map(key));
  return Object.fromEntries(Object.entries(source).filter(([name]) => !local.has(key(name))));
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

/** Run one scenario, closing the evidence server and removing private files on failure. */
export async function scope(
  scenario: Scenario = {},
  options?: FixtureScopeOptions,
): Promise<{ output: string; log: string; requests: number }> {
  if (options !== undefined) throw new Error("Injected fixture runner is not implemented.");
  await using cleanup = new AsyncDisposableStack();
  const root = mkdtempSync(join(tmpdir(), "talos-ci-scope-"));
  cleanup.defer(() => rmSync(root, { recursive: true, force: true }));
  const directory = realpathSync(root);
  const discovery = execFileSync("git", ["rev-parse", "--local-env-vars"], {
    ...childOptions,
    cwd: directory,
    env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot },
    stdio: ["ignore", "pipe", "pipe"],
    timeout: 5000,
    maxBuffer: 65536,
  });
  const env = fixtureEnvironment(process.env, discovery.replace(/\r?\n$/u, "").split(/\r?\n/u));
  // Keep the private repository independent of system and user-supplied Git configuration.
  env.GIT_CONFIG_NOSYSTEM = "1";
  env.GIT_CONFIG_GLOBAL = join(directory, "gitconfig");
  const git = (...args: string[]): string =>
    execFileSync("git", args, {
      ...childOptions,
      cwd: directory,
      env,
      stdio: ["ignore", "pipe", "pipe"],
      timeout: 5000,
    }).trim();
  const commit = (): string => {
    git(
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
  git("init", "--template=");
  const [worktree, gitDirectory] = git("rev-parse", "--show-toplevel", "--absolute-git-dir").split(
    /\r?\n/u,
  );
  if (
    worktree === undefined ||
    gitDirectory === undefined ||
    realpathSync(worktree) !== directory ||
    realpathSync(gitDirectory) !== join(directory, ".git")
  ) {
    throw new Error("Git initialized outside the private CI scope fixture.");
  }
  const verified = commit();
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
    git("add", "--", path);
    head = commit();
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
  const result = await exec(process.execPath, [script], {
    ...childOptions,
    cwd: directory,
    timeout: 10_000,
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
  });
  return { output: readFileSync(output, "utf8"), log: result.stdout, requests };
}
