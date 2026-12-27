import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import { parseTalosFixtureArguments, runTalosFixture } from "./lib/talos-fixture.ts";
import type { TalosFixtureRunner } from "./lib/talos-fixture.ts";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

const run: TalosFixtureRunner = (invocation) => {
  const child = spawnSync(invocation.command, invocation.args, {
    cwd: invocation.cwd,
    env: { ...process.env, ...invocation.environment },
    encoding: "utf8",
    shell: false,
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: invocation.maxOutputBytes,
    timeout: invocation.timeoutMs,
  });
  return {
    status: child.error === undefined ? child.status : null,
    signal: child.signal,
    stdout: child.stdout ?? "",
    outputLimitExceeded:
      child.error !== undefined && "code" in child.error && child.error.code === "ENOBUFS",
  };
};

try {
  const args = parseTalosFixtureArguments(process.argv, root);
  const completed = runTalosFixture(args, run);
  console.info(
    `Talos baseline passed (${String(completed.length)} cases):\n${completed.join("\n")}`,
  );
} catch (error) {
  console.error(error instanceof Error ? error.message : "The Talos baseline failed.");
  process.exitCode = 1;
}
