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

/** A synchronous process invocation; listing output is bounded and live output is inherited. */
export interface TalosFixtureInvocation {
  readonly command: string;
  readonly args: readonly string[];
  readonly cwd: string;
  readonly environment: Readonly<Record<string, string>>;
  readonly output: "capture" | "inherit";
  readonly maxOutputBytes: number;
}

/** Process outcome; signals and nonzero status must fail the current stage. */
export interface TalosFixtureResult {
  readonly status: number | null;
  readonly signal: string | null;
  readonly stdout: string;
}

/** Injected synchronous runner, used to isolate child process execution. */
export type TalosFixtureRunner = (invocation: TalosFixtureInvocation) => TalosFixtureResult;

/** Resolves and validates the suite and file references before any process starts. */
export function parseTalosFixtureArguments(
  _argv: readonly string[],
  _root: string,
): TalosFixtureArguments {
  throw new Error("Talos fixture argument parser not implemented");
}

/** Runs only the verified baseline selection; throws a sanitized stage error on failure. */
export function runTalosFixture(
  _args: TalosFixtureArguments,
  _runner: TalosFixtureRunner,
): readonly string[] {
  throw new Error("Talos fixture runner not implemented");
}
