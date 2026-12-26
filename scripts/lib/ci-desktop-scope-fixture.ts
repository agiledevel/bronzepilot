/** Scenario inputs for the private CI scope test repository. */
export interface Scenario {
  readonly paths?: readonly string[];
  readonly missingEvidence?: boolean;
  readonly malformed?: boolean;
  readonly apiFailure?: boolean;
  readonly newBase?: boolean;
  readonly event?: string;
}

/** Remove Git's reported repository-local environment names without mutating the input. */
export function fixtureEnvironment(
  _source: NodeJS.ProcessEnv,
  _localNames: readonly string[],
): NodeJS.ProcessEnv {
  throw new Error("CI scope fixture environment is not implemented");
}

/** Run one CI scope scenario in an isolated temporary repository. */
export async function scope(
  _scenario: Scenario = {},
): Promise<{ output: string; log: string; requests: number }> {
  throw new Error("CI scope fixture is not implemented");
}
