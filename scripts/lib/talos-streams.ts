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

/**
 * Lists, then runs, exactly the five stream cases. Throws at the first case whose
 * final report is neither pass nor review, or whose cleanup is unresolved or
 * unreported. Errors name the case, stage and cause and never carry child output.
 * The contract is `talos-streams.test.ts`; `--suite streams` stays refused.
 */
export function runTalosStreams(
  _context: TalosStreamContext,
  _runner: TalosFixtureRunner,
): TalosStreamSummary {
  throw new Error("unfilled #40: runTalosStreams");
}
