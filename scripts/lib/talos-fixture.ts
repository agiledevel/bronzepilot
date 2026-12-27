import { readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";

import {
  checkedFixtureCredentialPath,
  checkedFixtureManifestPath,
  parseFixtureOptions,
  parseKubernetesFixtureManifest,
  rejectAmbientKubeconfig,
  resolveFixtureFile,
} from "./kubernetes-fixture.ts";
import { isRecord } from "./validation.ts";

const BASELINE = [
  "reads_and_streams_the_allowlisted_fixture",
  "reads_with_a_reader_identity_and_denies_a_credential_without_the_probe_roles",
  "fails_closed_on_targets_and_authority_that_do_not_match",
  "fails_over_to_a_reachable_allowlisted_endpoint",
];
const ENDPOINTS = ["10.79.0.2", "10.79.0.3", "10.79.0.4"];
const NODES = [...ENDPOINTS, "10.79.0.5"];
const MAX_CONFIG_BYTES = 64 * 1024;
const MAX_OUTPUT_BYTES = 64 * 1024;

/** Explicit file references and the single approved suite for the Talos fixture. */
export interface TalosFixtureArguments {
  readonly suite: "baseline";
  readonly manifestPath: string;
  readonly talosconfigPath: string;
  readonly readerTalosconfigPath: string;
  readonly deniedTalosconfigPath: string;
  readonly talosctlPath: string;
  readonly repositoryRoot: string;
}

/** A synchronous process invocation with private, bounded output capture. */
export interface TalosFixtureInvocation {
  readonly command: string;
  readonly args: readonly string[];
  readonly cwd: string;
  readonly environment: Readonly<Record<string, string>>;
  readonly output: "capture";
  readonly maxOutputBytes: number;
  /** Wall-clock limit in milliseconds; an expired child is reported as interrupted. */
  readonly timeoutMs?: number;
}

/** Process outcome; signals and nonzero status must fail the current stage. */
export interface TalosFixtureResult {
  readonly status: number | null;
  readonly signal: string | null;
  readonly stdout: string;
  readonly outputLimitExceeded?: boolean;
}

/** Injected synchronous runner, used to isolate child process execution. */
export type TalosFixtureRunner = (invocation: TalosFixtureInvocation) => TalosFixtureResult;

/** Resolves and validates the suite and file references before any process starts. */
export function parseTalosFixtureArguments(
  argv: readonly string[],
  root: string,
): TalosFixtureArguments {
  const options = parseFixtureOptions(argv, [
    "--suite",
    "--manifest",
    "--talosconfig",
    "--reader-talosconfig",
    "--denied-talosconfig",
    "--talosctl",
  ]);
  return checkedArguments({
    repositoryRoot: root,
    suite: options.get("--suite"),
    manifestPath: options.get("--manifest"),
    talosconfigPath: options.get("--talosconfig"),
    readerTalosconfigPath: options.get("--reader-talosconfig"),
    deniedTalosconfigPath: options.get("--denied-talosconfig"),
    talosctlPath: options.get("--talosctl"),
  });
}

/** Runs only the verified baseline selection; throws a sanitized stage error on failure. */
export function runTalosFixture(
  args: TalosFixtureArguments,
  runner: TalosFixtureRunner,
): readonly string[] {
  const paths = checkedArguments(args);
  validateManifest(paths.manifestPath);
  const cwd = paths.repositoryRoot;
  const environment = {
    BRONZEPILOT_FIXTURE_MANIFEST: paths.manifestPath,
    BRONZEPILOT_FIXTURE_TALOSCONFIG: paths.talosconfigPath,
    BRONZEPILOT_FIXTURE_READER_TALOSCONFIG: paths.readerTalosconfigPath,
    BRONZEPILOT_FIXTURE_DENIED_TALOSCONFIG: paths.deniedTalosconfigPath,
    BRONZEPILOT_FIXTURE_TALOSCTL: paths.talosctlPath,
    BRONZEPILOT_FIXTURE_HELPER: join(cwd, "src-tauri", "binaries", "bronzepilot-helper"),
  };
  runStage(runner, "helper build", {
    command: "pnpm",
    args: ["helper:build"],
    cwd,
    environment: {},
    output: "capture",
    maxOutputBytes: MAX_OUTPUT_BYTES,
  });
  const tests = BASELINE.map((name) => ({
    name,
    command: "cargo",
    args: [
      "test",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--locked",
      "--test",
      "talos_fixture",
      "--",
      name,
      "--ignored",
      "--exact",
      "--test-threads=1",
      "--nocapture",
    ],
    cwd,
    environment,
    maxOutputBytes: MAX_OUTPUT_BYTES,
  }));
  for (const { name, ...test } of tests) {
    const listing = runStage(runner, "test listing", {
      ...test,
      args: [...test.args, "--list"],
      output: "capture",
    });
    const lines = listing.trim().split(/\r?\n/u).filter(Boolean);
    if (
      lines[0] !== `${name}: test` ||
      lines.length > 2 ||
      (lines.length === 2 && lines[1] !== "1 test, 0 benchmarks")
    ) {
      throw new Error("Talos baseline test listing did not match the selection.");
    }
  }
  for (const { name, ...test } of tests) {
    const execution = runStage(runner, `live test ${name}`, { ...test, output: "capture" });
    requireCaseSuccess(name, execution);
  }
  return [...BASELINE];
}

function requireCaseSuccess(name: string, stdout: string): void {
  const lines = stdout.trim().split(/\r?\n/u).filter(Boolean);
  const title = `test ${name} ... `;
  const header = lines[1];
  const summary = lines.at(-1) ?? "";
  const body = lines.slice(2, -1);
  // With --nocapture, libtest writes the case title before any test output
  // and emits the result marker on its own line when the test prints a line.
  const firstOutput = header?.slice(title.length);
  const success =
    body.length === 0
      ? firstOutput === "ok"
      : firstOutput !== "ok" &&
        firstOutput !== "FAILED" &&
        firstOutput !== "ignored" &&
        body.at(-1) === "ok";
  if (
    lines[0] !== "running 1 test" ||
    !header?.startsWith(title) ||
    !success ||
    body.slice(0, -1).some((line) => /^(?:running \d+ tests?\b|test |ok$)/u.test(line)) ||
    !/^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out; finished in \d+(?:\.\d+)?s$/u.test(
      summary,
    )
  ) {
    throw new Error(`Talos baseline live test ${name} did not report one exact success.`);
  }
}
type TalosFixtureOptions = { repositoryRoot: string } & Record<
  Exclude<keyof TalosFixtureArguments, "repositoryRoot">,
  string | undefined
>;

function checkedArguments(options: TalosFixtureOptions): TalosFixtureArguments {
  rejectAmbientKubeconfig(process.env);
  if (options.suite !== "baseline") {
    throw new Error("--suite baseline is required.");
  }
  const root = realpathSync(options.repositoryRoot);
  return {
    suite: "baseline",
    repositoryRoot: root,
    manifestPath: checkedFixtureManifestPath(options.manifestPath, root),
    talosconfigPath: checkedFixtureCredentialPath(
      options.talosconfigPath,
      root,
      "--talosconfig",
      MAX_CONFIG_BYTES,
    ),
    readerTalosconfigPath: checkedFixtureCredentialPath(
      options.readerTalosconfigPath,
      root,
      "--reader-talosconfig",
      MAX_CONFIG_BYTES,
    ),
    deniedTalosconfigPath: checkedFixtureCredentialPath(
      options.deniedTalosconfigPath,
      root,
      "--denied-talosconfig",
      MAX_CONFIG_BYTES,
    ),
    talosctlPath: resolveFixtureFile(options.talosctlPath, root, "--talosctl").path,
  };
}

function validateManifest(path: string): void {
  let manifest: unknown;
  try {
    manifest = JSON.parse(readFileSync(path, "utf8"));
  } catch {
    throw new Error("The fixture manifest must be readable JSON.");
  }
  const checked = parseKubernetesFixtureManifest(manifest);
  if (!isRecord(manifest)) {
    throw new Error("The fixture manifest must be a JSON object.");
  }
  const { allowedEndpoints, topology } = manifest;
  if (
    manifest.readerContext !== `reader@${checked.fixtureId}` ||
    manifest.deniedContext !== `etcd:backup@${checked.fixtureId}` ||
    manifest.negativeEndpoint !== "10.79.0.250" ||
    !Array.isArray(allowedEndpoints) ||
    allowedEndpoints.length !== ENDPOINTS.length ||
    !ENDPOINTS.every((endpoint, index) => allowedEndpoints[index] === endpoint) ||
    !NODES.every((node, index) => checked.allowedNodes[index] === node) ||
    !isRecord(topology) ||
    topology.controlPlanes !== 3 ||
    topology.workers !== 1
  ) {
    throw new Error("The Talos fixture manifest identity or scope does not match the allowlist.");
  }
}

function runStage(
  runner: TalosFixtureRunner,
  stage: string,
  invocation: TalosFixtureInvocation,
): string {
  const result = captureTalosStage(runner, `Talos baseline ${stage}`, invocation);
  if (result.status !== 0) {
    throw new Error(`Talos baseline ${stage} process exited with status ${String(result.status)}.`);
  }
  return result.stdout;
}

/** Captures a bounded process result while retaining its normal exit status. */
export function captureTalosStage(
  runner: TalosFixtureRunner,
  stage: string,
  invocation: TalosFixtureInvocation,
): TalosFixtureResult {
  let result: TalosFixtureResult;
  try {
    result = runner(invocation);
  } catch {
    throw new Error(`${stage} process could not start.`);
  }
  if (
    result.outputLimitExceeded === true ||
    Buffer.byteLength(result.stdout) > invocation.maxOutputBytes
  ) {
    throw new Error(`${stage} output exceeded its byte limit.`);
  }
  if (result.signal !== null) {
    throw new Error(`${stage} process was interrupted.`);
  }
  if (result.status === null) {
    throw new Error(`${stage} process failed to start or complete.`);
  }
  return result;
}
