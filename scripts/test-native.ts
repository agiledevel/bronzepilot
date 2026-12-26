import { spawn, spawnSync } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import process from "node:process";

import { helperProcessCount } from "./lib/native-processes.ts";

const isWindows = process.platform === "win32";
const packageManager = isWindows ? "pnpm.cmd" : "pnpm";
const syntheticServerName = isWindows
  ? "kubernetes-synthetic-apiserver.exe"
  : "kubernetes-synthetic-apiserver";
const syntheticServer = resolve("src-tauri/target/release/examples", syntheticServerName);
/** Bound on the synthetic endpoint's startup, so a stuck build cannot hang the suite. */
const SYNTHETIC_READY_TIMEOUT_MS = 30_000;

function run(command: string, args: string[], env = process.env): number {
  const result = spawnSync(command, args, {
    env,
    shell: isWindows,
    stdio: "inherit",
  });
  if (result.error !== undefined) {
    process.stderr.write(`Could not start the native test command: ${result.error.message}\n`);
    return 1;
  }
  return result.status ?? 1;
}

async function waitForHelperCount(expected: number, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (helperProcessCount() === expected) {
      return true;
    }
    await new Promise<void>((resolve) => setTimeout(resolve, 100));
  }
  return helperProcessCount() === expected;
}

/**
 * Starts the synthetic Kubernetes API server the native suite reads from.
 *
 * The server generates its own certificate authority and token for this run and
 * writes a synthetic kubeconfig into an isolated temporary directory. The
 * directory path reaches the application as test-only configuration, so no
 * credential, token, or kubeconfig crosses application IPC.
 *
 * @returns the temporary directory and the owned process, or null when the
 * example is missing so the caller can fail the run explicitly.
 */
async function startSyntheticApiserver(): Promise<{
  directory: string;
  child: ChildProcess;
} | null> {
  const directory = mkdtempSync(join(tmpdir(), "bronzepilot-native-kubernetes-"));
  const child = spawn(syntheticServer, ["--dir", directory], {
    stdio: ["ignore", "pipe", "inherit"],
  });
  const ready = new Promise<boolean>((resolveReady) => {
    let output = "";
    const timer = setTimeout(() => resolveReady(false), SYNTHETIC_READY_TIMEOUT_MS);
    child.stdout?.on("data", (chunk: Buffer) => {
      output += chunk.toString("utf8");
      if (output.includes("READY ")) {
        clearTimeout(timer);
        resolveReady(true);
      }
    });
    child.once("error", () => {
      clearTimeout(timer);
      resolveReady(false);
    });
    child.once("exit", () => {
      clearTimeout(timer);
      resolveReady(false);
    });
  });
  const started = await ready;
  if (!started) {
    child.kill("SIGKILL");
    rmSync(directory, { recursive: true, force: true });
    return null;
  }
  return { directory, child };
}

/** Terminates the synthetic server and confirms the process actually exited. */
async function stopSyntheticApiserver(synthetic: {
  directory: string;
  child: ChildProcess;
}): Promise<boolean> {
  const { directory, child } = synthetic;
  child.kill("SIGTERM");
  const exited = await new Promise<boolean>((resolveExit) => {
    const timer = setTimeout(() => resolveExit(false), 10_000);
    child.once("exit", () => {
      clearTimeout(timer);
      resolveExit(true);
    });
  });
  if (!exited) {
    child.kill("SIGKILL");
  }
  rmSync(directory, { recursive: true, force: true });
  return exited || child.exitCode !== null || child.signalCode !== null;
}

/** Builds the native-test application and the synthetic API server it reads. */
function build(): number {
  const application = run(packageManager, [
    "tauri",
    "build",
    "--config",
    "src-tauri/tauri.native-test.conf.json",
    "--features",
    "native-test",
    "--no-bundle",
    "--",
    "--locked",
  ]);
  if (application !== 0) {
    return application;
  }
  return run("cargo", [
    "build",
    "--locked",
    "--release",
    "--manifest-path",
    "src-tauri/Cargo.toml",
    "--features",
    "native-test",
    "--example",
    "kubernetes-synthetic-apiserver",
  ]);
}

/** Runs the WebDriver suite and requires every process it started to exit. */
async function runSuite(): Promise<number> {
  const initialHelperCount = helperProcessCount();
  const synthetic = await startSyntheticApiserver();
  if (synthetic === null) {
    process.stderr.write(
      `The synthetic Kubernetes endpoint did not start from ${syntheticServer}; the native Kubernetes suite cannot run.\n`,
    );
    return 1;
  }
  const useVirtualDisplay = process.platform === "linux" && process.env.DISPLAY === undefined;
  const suite = [packageManager, "exec", "wdio", "run", "wdio.native.conf.ts"];
  const [command, ...args] = useVirtualDisplay ? ["xvfb-run", "-a", ...suite] : suite;
  const status = run(command ?? packageManager, args, {
    ...process.env,
    BRONZEPILOT_NATIVE_TEST_KUBERNETES_DIR: synthetic.directory,
  });
  const endpointStopped = await stopSyntheticApiserver(synthetic);
  if (!endpointStopped) {
    process.stderr.write("The synthetic Kubernetes endpoint did not exit.\n");
  }
  const cleaned = await waitForHelperCount(initialHelperCount, 10_000);
  if (!cleaned) {
    process.stderr.write(
      "The native test left a helper process running after application shutdown.\n",
    );
  }
  if (!endpointStopped || !cleaned) {
    return 1;
  }
  process.stdout.write(
    "No helper process or synthetic endpoint remained after the native suite.\n",
  );
  return status;
}

// Reusing the last build shortens work on the specs themselves. It proves
// nothing about later application changes, so only a full run is evidence.
const reuseBuild = process.argv.includes("--no-build");
if (reuseBuild) {
  process.stdout.write("Reusing the last native-test build; this run is not evidence.\n");
}
const buildStatus = reuseBuild ? 0 : build();
process.exitCode = buildStatus === 0 ? await runSuite() : buildStatus;
