import { execFileSync, spawn } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { once } from "node:events";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { fixtureEnvironment, scope } from "./lib/ci-desktop-scope-fixture";

const fixtureModule = fileURLToPath(new URL("./lib/ci-desktop-scope-fixture.ts", import.meta.url));
const gitNames = execFileSync("git", ["rev-parse", "--local-env-vars"], {
  cwd: tmpdir(),
  env: { PATH: process.env.PATH },
  encoding: "utf8",
  timeout: 5000,
  maxBuffer: 65536,
})
  .trim()
  .split(/\r?\n/);

interface Case {
  root: string;
  main: string;
  linked: string;
  sink: string;
  temp: string;
  env: NodeJS.ProcessEnv;
  git: (cwd: string, ...args: string[]) => string;
}

function createCase(): Case {
  const root = mkdtempSync(join(tmpdir(), "scope-isolation-"));
  try {
    const main = join(root, "main");
    const linked = join(root, "linked");
    const sink = join(root, "sink.git");
    const temp = join(root, "temp");
    const home = join(root, "home");
    const template = join(root, "template");
    for (const dir of [main, temp, home, template]) mkdirSync(dir);
    const env: NodeJS.ProcessEnv = {
      PATH: process.env.PATH,
      HOME: home,
      XDG_CONFIG_HOME: home,
      GIT_CONFIG_NOSYSTEM: "1",
      GIT_CONFIG_GLOBAL: join(home, "config"),
      GIT_TEMPLATE_DIR: template,
      GIT_AUTHOR_NAME: "Fixture",
      GIT_AUTHOR_EMAIL: "fixture@example.invalid",
      GIT_COMMITTER_NAME: "Fixture",
      GIT_COMMITTER_EMAIL: "fixture@example.invalid",
      TMPDIR: temp,
      TMP: temp,
      TEMP: temp,
    };
    const git = (cwd: string, ...args: string[]): string =>
      execFileSync("git", args, {
        cwd,
        env,
        encoding: "utf8",
        timeout: 5000,
        maxBuffer: 1024 * 1024,
      }).trim();
    git(main, "init", "-b", "main");
    writeFileSync(join(main, "tracked"), "base\n");
    git(main, "add", "tracked");
    git(main, "commit", "-m", "base");
    git(main, "worktree", "add", "-b", "linked", linked);
    git(linked, "commit", "--allow-empty", "-m", "linked");
    git(root, "init", "--bare", sink);
    writeFileSync(join(main, "staged"), "main staged\n");
    git(main, "add", "staged");
    writeFileSync(join(main, "untracked"), "main untracked\n");
    writeFileSync(join(linked, "staged"), "linked staged\n");
    git(linked, "add", "staged");
    writeFileSync(join(linked, "untracked"), "linked untracked\n");
    for (const cwd of [main, linked]) {
      for (const args of [
        ["--show-toplevel"],
        ["--absolute-git-dir"],
        ["--git-common-dir"],
        ["--git-path", "index"],
      ]) {
        const path = resolve(cwd, git(cwd, "rev-parse", ...args));
        if (!path.startsWith(root + sep))
          throw new Error("Synthetic Git path escaped the private root");
      }
    }
    if (!resolve(sink).startsWith(root + sep))
      throw new Error("Synthetic sink escaped the private root");
    return { root, main, linked, sink, temp, env, git };
  } catch (error) {
    rmSync(root, { recursive: true, force: true });
    throw error;
  }
}

function snapshot(c: Case): string {
  const records: string[] = [];
  let files = 0;
  let bytes = 0;
  const add = (path: string, label: string): void => {
    if (!existsSync(path)) {
      records.push(`${label}:missing`);
      return;
    }
    const stat = lstatSync(path);
    if (stat.isDirectory()) {
      for (const entry of readdirSync(path).sort()) add(join(path, entry), `${label}/${entry}`);
      return;
    }
    if (!stat.isFile()) throw new Error(`Unexpected snapshot entry: ${label}`);
    files += 1;
    bytes += stat.size;
    if (files > 128 || bytes > 2 * 1024 * 1024) throw new Error("Snapshot limit exceeded");
    records.push(
      `${label}:${String(stat.mode)}:${createHash("sha256").update(readFileSync(path)).digest("hex")}`,
    );
  };
  for (const cwd of [c.main, c.linked]) {
    const name = basename(cwd);
    records.push(`${name}:head:${c.git(cwd, "rev-parse", "HEAD")}`);
    records.push(`${name}:refs:${c.git(cwd, "show-ref")}`);
    records.push(`${name}:bare:${c.git(cwd, "rev-parse", "--is-bare-repository")}`);
    add(resolve(cwd, c.git(cwd, "rev-parse", "--git-path", "HEAD")), `${name}:HEAD`);
    add(resolve(cwd, c.git(cwd, "rev-parse", "--git-path", "index")), `${name}:index`);
    add(
      resolve(cwd, c.git(cwd, "rev-parse", "--git-path", "config.worktree")),
      `${name}:config.worktree`,
    );
    for (const entry of readdirSync(cwd)
      .filter((entry) => entry !== ".git")
      .sort())
      add(join(cwd, entry), `${name}/${entry}`);
  }
  const common = resolve(c.main, c.git(c.main, "rev-parse", "--git-common-dir"));
  add(join(common, "config"), "shared-config");
  add(join(common, "hooks"), "hooks");
  records.push(`sink:${c.git(c.sink, "for-each-ref", "--format=%(refname) %(objectname)")}`);
  return records.join("\n");
}

function hookCase(
  scenario: object,
  linked: boolean,
  direct = false,
  controlledTimeout = false,
  controlledLaunchFailure = false,
  suppressReadiness = false,
): {
  before: string;
  after: string;
  marker: string;
  expectedMarker: string;
  result: string;
  status: number;
  remaining: string[];
  traceCreated: boolean;
  driverClosed: boolean;
  descendantClosed: boolean;
  chainReady: boolean;
  terminationSignal: string;
  outerTimedOut: boolean;
  commandFailure: string;
  root: string;
} {
  const c = createCase();
  try {
    const cwd = linked ? c.linked : c.main;
    const driver = join(c.root, "driver.mjs");
    const marker = join(c.root, "marker");
    const result = join(c.root, "result");
    const traceNames = [
      "GIT_TRACE",
      "GIT_TRACE_SETUP",
      "GIT_TRACE_PERFORMANCE",
      "GIT_TRACE_PACKET",
      "GIT_TRACE_PACK_ACCESS",
      "GIT_TRACE_PACKFILE",
      "GIT_TRACE_CURL",
      "GIT_TRACE_SHALLOW",
      "GIT_TRACE_FSMONITOR",
      "GIT_TRACE2",
      "GIT_TRACE2_EVENT",
      "GIT_TRACE2_PERF",
    ];
    const traces = traceNames.map((name) => join(c.root, name));
    const closed = join(c.root, "driver-closed");
    const descendantClosed = join(c.root, "descendant-closed");
    const ready = join(c.root, "chain-ready");
    const moduleUrl = pathToFileURL(fixtureModule).href;
    const childProgram = `const {spawn}=require('node:child_process'); const child=spawn(process.execPath,['-e',"process.send('ready');process.on('disconnect',()=>process.exit(0))"],{stdio:['ignore','ignore','ignore','ipc']}); let stopping=false; child.on('message',message=>{if(message==='ready')process.send('chain-ready');}); process.on('message',()=>{if(stopping)return; stopping=true; child.once('exit',()=>{process.send('descendant-closed'); process.disconnect();}); child.kill();});`;
    writeFileSync(
      driver,
      `import { scope } from ${JSON.stringify(moduleUrl)};
import { writeFileSync } from 'node:fs';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
for (const [index, name] of ${JSON.stringify(traceNames)}.entries()) process.env[name] = ${JSON.stringify(traces)}[index];
process.env.GIT_FIXTURE_CONTROL = 'synthetic-control';
const controller = new AbortController();
let deadline = setTimeout(() => controller.abort(new Error(${JSON.stringify(controlledTimeout ? "READINESS_TIMEOUT" : "CALLER_CANCELLED")})), ${controlledTimeout ? 1500 : 15000});
const signal = controller.signal;
const runner = ${
        controlledTimeout
          ? `{
  async runGit(request) {
    if (request.args.join(' ') === 'rev-parse --local-env-vars') return ${JSON.stringify(gitNames.join("\n") + "\n")};
    if (request.args[0] !== 'init') throw new Error('Unexpected Git operation');
    for (const name of ${JSON.stringify(traceNames)}) if (request.env[name] !== undefined) throw new Error('Git trace control reached fixture child');
    if (request.env.GIT_FIXTURE_CONTROL !== 'synthetic-control') throw new Error('Unrelated environment value was lost');
    const program = ${JSON.stringify(childProgram)};
    const child = spawn(process.execPath, ['-e', program], { cwd: request.cwd, env: request.env, stdio: ['ignore','ignore','ignore','ipc'] });
    child.on('message', message => {
      if (message === 'descendant-closed') writeFileSync(${JSON.stringify(descendantClosed)}, 'closed');
      if (message === 'chain-ready' && !${JSON.stringify(suppressReadiness)}) {
        writeFileSync(${JSON.stringify(ready)}, 'ready');
        clearTimeout(deadline);
        deadline = setTimeout(() => controller.abort(new Error('CALLER_CANCELLED')), 150);
      }
    });
    const stop = () => { if (child.connected) child.send('stop'); };
    request.signal.addEventListener('abort', stop, { once: true });
    if (request.signal.aborted) stop();
    await once(child, 'exit');
    if (request.signal.reason instanceof Error && request.signal.reason.message === 'READINESS_TIMEOUT') throw new Error('READINESS_TIMEOUT');
    if (!(request.signal.reason instanceof Error) || request.signal.reason.message !== 'CALLER_CANCELLED') throw new Error('Unexpected cancellation cause');
    throw new Error('CALLER_CANCELLED');
  }
}`
          : "undefined"
      };
try {
  const options = runner === undefined ? { signal } : { signal, runner };
  const value = await scope(${JSON.stringify(scenario)}, options);
  writeFileSync(${JSON.stringify(result)}, JSON.stringify(value));
} catch (error) {
  writeFileSync(${JSON.stringify(result)}, String(error));
  process.exitCode = 1;
} finally { clearTimeout(deadline); writeFileSync(${JSON.stringify(closed)}, 'closed'); }
`,
    );
    const common = resolve(c.main, c.git(c.main, "rev-parse", "--git-common-dir"));
    const hook = join(common, "hooks", "pre-push");
    mkdirSync(dirname(hook), { recursive: true });
    writeFileSync(
      hook,
      `#!/bin/sh\n"${process.execPath}" -e 'require("node:fs").writeFileSync(process.argv[1], process.env.GIT_DIR || "main")' "${marker}"\n"${process.execPath}" "${driver}"\n`,
    );
    chmodSync(hook, 0o755);
    const before = snapshot(c);
    let status = 0;
    let commandFailure = "";
    let terminationSignal = "";
    let outerTimedOut = false;
    let after = "";
    try {
      const command = controlledLaunchFailure
        ? join(c.root, "missing-command")
        : direct
          ? process.execPath
          : "git";
      const args = direct ? [driver] : ["push", "--dry-run", c.sink, "HEAD:refs/heads/test"];
      const childEnv = direct
        ? { ...c.env, GIT_DIR: c.git(cwd, "rev-parse", "--absolute-git-dir"), GIT_WORK_TREE: cwd }
        : c.env;
      if (direct) writeFileSync(marker, c.git(cwd, "rev-parse", "--absolute-git-dir"));
      execFileSync(command, args, {
        cwd,
        env: childEnv,
        encoding: "utf8",
        timeout: 30_000,
        maxBuffer: 1024 * 1024,
      });
    } catch (error) {
      status =
        error instanceof Error && "status" in error && typeof error.status === "number"
          ? error.status
          : -1;
      commandFailure = String(error);
      if (error instanceof Error && "signal" in error && typeof error.signal === "string")
        terminationSignal = error.signal;
      if (error instanceof Error && "code" in error && error.code === "ETIMEDOUT")
        outerTimedOut = true;
    } finally {
      after = snapshot(c);
    }
    return {
      before,
      after,
      marker: existsSync(marker) ? readFileSync(marker, "utf8") : "missing",
      expectedMarker: linked ? c.git(cwd, "rev-parse", "--absolute-git-dir") : "main",
      result: existsSync(result) ? readFileSync(result, "utf8") : "missing",
      status,
      remaining: readdirSync(c.temp),
      traceCreated: traces.some((trace) => existsSync(trace)),
      driverClosed: existsSync(closed),
      descendantClosed: existsSync(descendantClosed),
      chainReady: existsSync(ready),
      terminationSignal,
      outerTimedOut,
      commandFailure,
      root: c.root,
    };
  } finally {
    rmSync(c.root, { recursive: true, force: true });
  }
}

function isLinkedCallerCancellation(run: {
  chainReady: boolean;
  status: number;
  terminationSignal: string;
  outerTimedOut: boolean;
  result: string;
}): boolean {
  return (
    run.chainReady &&
    run.status > 0 &&
    run.terminationSignal === "" &&
    !run.outerTimedOut &&
    run.result.includes("CALLER_CANCELLED") &&
    !run.result.includes("GIT_DEADLINE")
  );
}

function parseResult(text: string): { output: string; log: string; requests: number } {
  const value: unknown = JSON.parse(text);
  if (
    typeof value !== "object" ||
    value === null ||
    !("output" in value) ||
    typeof value.output !== "string" ||
    !("log" in value) ||
    typeof value.log !== "string" ||
    !("requests" in value) ||
    typeof value.requests !== "number"
  ) {
    throw new Error("Invalid fixture result");
  }
  return { output: value.output, log: value.log, requests: value.requests };
}

async function stopOwnedChild(child: ChildProcess): Promise<void> {
  if (child.exitCode !== null || child.signalCode !== null) return;
  if (child.connected) child.send("stop");
  try {
    await once(child, "exit", { signal: AbortSignal.timeout(2000) });
  } catch (error) {
    if (!(error instanceof Error) || error.name !== "AbortError") throw error;
    if (child.exitCode === null && child.signalCode === null) {
      child.kill();
      await once(child, "exit", { signal: AbortSignal.timeout(2000) });
    }
  }
}

describe("CI scope fixture isolation", () => {
  it("removes exactly Git local variables without mutating unrelated values", () => {
    const source: NodeJS.ProcessEnv = { PATH: "/fixture/path", GIT_FIXTURE_CONTROL: "keep" };
    for (const name of gitNames) source[name] = "sentinel";
    const before = { ...source };
    const result = fixtureEnvironment(source, gitNames);
    expect(source).toEqual(before);
    expect(result).toEqual({ PATH: "/fixture/path", GIT_FIXTURE_CONTROL: "keep" });
    expect(result).not.toBe(source);
  });

  it("rejects empty or malformed discovery results", () => {
    expect(() => fixtureEnvironment({}, [])).toThrow(/git.*(?:local|environment|discover)/i);
    expect(() => fixtureEnvironment({}, ["GIT_DIR", "invalid name"])).toThrow(
      /git.*(?:local|environment|discover)/i,
    );
    expect(() => fixtureEnvironment({}, ["GIT_DIR"])).toThrow(
      /git.*(?:local|environment|discover)/i,
    );
    expect(() => fixtureEnvironment({}, ["GIT_WORK_TREE"])).toThrow(
      /git.*(?:local|environment|discover)/i,
    );
  });

  for (const output of ["", "invalid name\n", "GIT_DIR\n"]) {
    it(`fails closed before init on incomplete discovery ${JSON.stringify(output)}`, async () => {
      const c = createCase();
      try {
        const before = snapshot(c);
        vi.stubEnv("TMPDIR", c.temp);
        vi.stubEnv("TMP", c.temp);
        vi.stubEnv("TEMP", c.temp);
        vi.stubEnv("GIT_DIR", c.git(c.linked, "rev-parse", "--absolute-git-dir"));
        vi.stubEnv("GIT_OBJECT_DIRECTORY", join(c.main, ".git", "objects"));
        let calls = 0;
        let failure = "";
        try {
          await scope(
            {},
            {
              runner: {
                async runGit(request) {
                  calls += 1;
                  if (request.args.join(" ") !== "rev-parse --local-env-vars")
                    throw new Error("Unexpected Git mutation");
                  return output;
                },
              },
            },
          );
        } catch (error) {
          failure = String(error);
        }
        const after = snapshot(c);
        expect(after).toBe(before);
        expect(readdirSync(c.temp)).toEqual([]);
        expect(calls).toBe(1);
        expect(failure).toMatch(/git.*(?:local|environment|discover)/i);
      } finally {
        vi.unstubAllEnvs();
        rmSync(c.root, { recursive: true, force: true });
      }
    });
  }

  it("enforces the real default Git runner deadline and reaps its child", async () => {
    const c = createCase();
    const controller = new AbortController();
    const marker = join(c.root, "default-runner-started");
    let owned: ChildProcess | undefined;
    let watchdog: ReturnType<typeof setTimeout> | undefined;
    let failure = "";
    let elapsed = 0;
    try {
      const before = snapshot(c);
      vi.stubEnv("TMPDIR", c.temp);
      vi.stubEnv("TMP", c.temp);
      vi.stubEnv("TEMP", c.temp);
      vi.stubEnv("GIT_DIR", c.git(c.linked, "rev-parse", "--absolute-git-dir"));
      vi.stubEnv("GIT_OBJECT_DIRECTORY", join(c.main, ".git", "objects"));
      const program = `const {writeFileSync}=require('node:fs'); const op=process.argv[1]; if(op==='rev-parse'){process.stdout.write(${JSON.stringify(gitNames.join("\n") + "\n")});}else if(op==='init'){writeFileSync(${JSON.stringify(marker)},'started');setTimeout(()=>process.exit(0),10000);}else{process.exit(2);}`;
      const started = Date.now();
      try {
        await Promise.race([
          scope(
            {},
            {
              signal: controller.signal,
              gitCommand: {
                executable: process.execPath,
                prefixArgs: ["-e", program, "--"],
                onSpawn(child, args) {
                  if (args[0] === "init") owned = child;
                },
              },
            },
          ),
          new Promise<never>((_resolve, reject) => {
            watchdog = setTimeout(() => {
              controller.abort(new Error("OUTER_WATCHDOG"));
              reject(new Error("OUTER_WATCHDOG"));
            }, 12_000);
          }),
        ]);
      } catch (error) {
        failure = String(error);
      }
      elapsed = Date.now() - started;
      if (watchdog !== undefined) clearTimeout(watchdog);
      const reapedAtReturn =
        owned !== undefined && (owned.exitCode !== null || owned.signalCode !== null);
      if (owned !== undefined) await stopOwnedChild(owned);
      const after = snapshot(c);
      expect(after).toBe(before);
      expect(readdirSync(c.temp)).toEqual([]);
      expect(existsSync(marker)).toBe(true);
      expect(controller.signal.aborted).toBe(false);
      expect(reapedAtReturn).toBe(true);
      expect(elapsed).toBeGreaterThanOrEqual(4500);
      expect(elapsed).toBeLessThan(9000);
      expect(failure).toContain("GIT_DEADLINE");
      expect(failure).not.toContain("CALLER_CANCELLED");
      expect(failure).not.toContain("OUTER_WATCHDOG");
    } finally {
      if (watchdog !== undefined) clearTimeout(watchdog);
      controller.abort(new Error("TEST_CLEANUP"));
      if (owned !== undefined) await stopOwnedChild(owned);
      vi.unstubAllEnvs();
      rmSync(c.root, { recursive: true, force: true });
    }
  }, 20_000);

  it("awaits owned descendants and preserves snapshots after an outer deadline", async () => {
    const c = createCase();
    const controller = new AbortController();
    let owned: ReturnType<typeof spawn> | undefined;
    let descendantClosed = false;
    let closed = false;
    let deadline: ReturnType<typeof setTimeout> | undefined;
    let watchdog: ReturnType<typeof setTimeout> | undefined;
    let settled = false;
    let failure = "";
    try {
      const before = snapshot(c);
      vi.stubEnv("TMPDIR", c.temp);
      vi.stubEnv("TMP", c.temp);
      vi.stubEnv("TEMP", c.temp);
      vi.stubEnv("GIT_DIR", c.git(c.linked, "rev-parse", "--absolute-git-dir"));
      vi.stubEnv("GIT_OBJECT_DIRECTORY", join(c.main, ".git", "objects"));
      try {
        await Promise.race([
          scope(
            {},
            {
              signal: controller.signal,
              runner: {
                async runGit(request) {
                  if (closed) throw new Error("Fixture runner is closed");
                  if (request.args.join(" ") === "rev-parse --local-env-vars")
                    return gitNames.join("\n") + "\n";
                  if (request.args[0] !== "init") throw new Error("Unexpected Git operation");
                  expect(request.timeoutMs).toBeLessThanOrEqual(5000);
                  const script = `const {spawn}=require('node:child_process'); const child=spawn(process.execPath,['-e',"process.stdin.resume();process.stdin.on('end',()=>process.exit(0))"],{stdio:['pipe','ignore','ignore']}); let stopping=false; process.send('ready'); process.on('message',()=>{ if(stopping)return; stopping=true; child.once('exit',()=>{process.send('descendant-closed'); process.disconnect();}); child.kill(); });`;
                  const child = spawn(process.execPath, ["-e", script], {
                    cwd: request.cwd,
                    env: request.env,
                    stdio: ["ignore", "ignore", "ignore", "ipc"],
                  });
                  owned = child;
                  child.on("message", (message) => {
                    if (message === "ready")
                      deadline = setTimeout(
                        () => controller.abort(new Error("CALLER_CANCELLED")),
                        50,
                      );
                    if (message === "descendant-closed") descendantClosed = true;
                  });
                  request.signal.addEventListener(
                    "abort",
                    () => {
                      if (child.connected) child.send("stop");
                    },
                    { once: true },
                  );
                  if (request.signal.aborted && child.connected) child.send("stop");
                  await once(child, "exit");
                  settled = true;
                  if (
                    !(request.signal.reason instanceof Error) ||
                    request.signal.reason.message !== "CALLER_CANCELLED"
                  )
                    throw new Error("Unexpected cancellation cause");
                  throw new Error("CALLER_CANCELLED");
                },
              },
            },
          ),
          new Promise<never>((_resolve, reject) => {
            watchdog = setTimeout(() => {
              controller.abort(new Error("OUTER_WATCHDOG"));
              reject(new Error("OUTER_WATCHDOG"));
            }, 10_000);
          }),
        ]);
      } catch (error) {
        failure = String(error);
      }
      if (watchdog !== undefined) clearTimeout(watchdog);
      closed = true;
      const settledAtReturn = settled;
      const descendantClosedAtReturn = descendantClosed;
      if (owned !== undefined) await stopOwnedChild(owned);
      const after = snapshot(c);
      expect(after).toBe(before);
      expect(readdirSync(c.temp)).toEqual([]);
      expect(descendantClosedAtReturn).toBe(true);
      expect(settledAtReturn).toBe(true);
      expect(failure).toContain("CALLER_CANCELLED");
      expect(failure).not.toContain("GIT_DEADLINE");
    } finally {
      if (deadline !== undefined) clearTimeout(deadline);
      if (watchdog !== undefined) clearTimeout(watchdog);
      closed = true;
      controller.abort();
      if (owned !== undefined) await stopOwnedChild(owned);
      vi.unstubAllEnvs();
      rmSync(c.root, { recursive: true, force: true });
    }
  }, 30_000);

  for (const [name, scenario, linked, rust] of [
    ["main checkout", {}, false, false],
    ["linked checkout", {}, true, false],
    ["Rust then documentation", { paths: ["src-tauri/src/lib.rs", "docs/ledger.md"] }, true, true],
  ] as const) {
    it(`preserves ${name} and uses fixture evidence`, () => {
      const run = hookCase(scenario, linked);
      expect(run.after).toBe(run.before);
      expect(run.marker).toBe(run.expectedMarker);
      expect(run.remaining).toEqual([]);
      expect(run.traceCreated).toBe(false);
      expect(run.driverClosed).toBe(true);
      expect(run.status).toBe(0);
      const result = parseResult(run.result);
      expect(result.output).toContain(`rust=${String(rust)}`);
      expect(result.output).toContain("javascript-typescript=false");
      expect(result.log).toContain("REUSE (not a fresh execution)");
      expect(result.requests).toBe(2);
    }, 60_000);
  }

  it("isolates a direct invocation with synthetic linked Git variables", () => {
    const run = hookCase({}, true, true);
    expect(run.after).toBe(run.before);
    expect(run.marker).toBe(run.expectedMarker);
    expect(run.remaining).toEqual([]);
    expect(run.traceCreated).toBe(false);
    expect(run.driverClosed).toBe(true);
    expect(run.status).toBe(0);
    const result = parseResult(run.result);
    expect(result.output).toContain("rust=false");
    expect(result.log).toContain("REUSE (not a fresh execution)");
    expect(result.requests).toBe(2);
  }, 60_000);

  it("cancels the real linked hook before its outer deadline and reaps owned descendants", () => {
    const run = hookCase({}, true, false, true);
    expect(run.after).toBe(run.before);
    expect(run.marker).toBe(run.expectedMarker);
    expect(run.remaining).toEqual([]);
    expect(run.traceCreated).toBe(false);
    expect(run.driverClosed).toBe(true);
    expect(run.descendantClosed).toBe(true);
    expect(run.chainReady).toBe(true);
    expect(existsSync(run.root)).toBe(false);
    expect(run.status).toBeGreaterThan(0);
    expect(run.terminationSignal).toBe("");
    expect(run.outerTimedOut).toBe(false);
    expect(isLinkedCallerCancellation(run)).toBe(true);
    expect(run.result).toContain("CALLER_CANCELLED");
    expect(run.result).not.toContain("GIT_DEADLINE");
  }, 60_000);

  it("rejects cancellation without readiness or through an outer timeout or signal", () => {
    const run = hookCase({}, true, false, true, false, true);
    expect(run.after).toBe(run.before);
    expect(run.marker).toBe(run.expectedMarker);
    expect(run.chainReady).toBe(false);
    expect(run.driverClosed).toBe(true);
    expect(run.descendantClosed).toBe(true);
    expect(run.remaining).toEqual([]);
    expect(existsSync(run.root)).toBe(false);
    expect(run.status).toBeGreaterThan(0);
    expect(run.result).toContain("READINESS_TIMEOUT");
    expect(isLinkedCallerCancellation(run)).toBe(false);
    const claimedCancellation = { ...run, chainReady: true, result: "CALLER_CANCELLED" };
    expect(
      isLinkedCallerCancellation({
        ...claimedCancellation,
        status: -1,
        outerTimedOut: true,
        terminationSignal: "SIGTERM",
      }),
    ).toBe(false);
    expect(
      isLinkedCallerCancellation({
        ...claimedCancellation,
        status: 1,
        outerTimedOut: false,
        terminationSignal: "SIGTERM",
      }),
    ).toBe(false);
  }, 60_000);

  it("snapshots and cleans up when the outer hook command cannot start", () => {
    const run = hookCase({}, true, false, false, true);
    expect(run.after).toBe(run.before);
    expect(run.status).toBe(-1);
    expect(run.commandFailure).toMatch(/ENOENT/);
    expect(run.driverClosed).toBe(false);
    expect(run.remaining).toEqual([]);
    expect(existsSync(run.root)).toBe(false);
  }, 60_000);

  it("propagates setup failure and cleans up without changing either checkout", () => {
    const run = hookCase({ paths: ["obstruction", "obstruction/child"] }, true);
    expect(run.after).toBe(run.before);
    expect(run.marker).toBe(run.expectedMarker);
    expect(run.remaining).toEqual([]);
    expect(run.traceCreated).toBe(false);
    expect(run.driverClosed).toBe(true);
    expect(run.status).not.toBe(0);
    expect(run.result).toMatch(/ENOTDIR|not a directory/i);
  }, 60_000);
});
