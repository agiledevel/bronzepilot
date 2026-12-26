/** A synthetic probe records absence or a complete immutable package member. */
export interface FirmwareProbe {
  path: string;
  member: null | {
    canonicalPath: string;
    package: string;
    mode: number;
    size: number;
    sha256: string;
    readable: boolean;
    immutable: boolean;
    aliasConfined: boolean;
  };
}

/** Independently pinned bundle and donors for a simulated launch. */
export interface LaunchExpectation {
  run: string;
  executable: string;
  executablePin: { size: number; sha256: string };
  dataDirectory: string;
  libraries: { path: string; sha256: string; size: number }[];
  priorVarsObject: string;
  freshResetAuthorized: boolean;
  biosSha256: string;
  codeSha256: string;
  varsSha256: string;
  node: string;
  root: string;
}

/** A launch decision authorizes only a simulated transition. */
export type LaunchDecision =
  | { kind: "pending" }
  | {
      kind: "admit";
      synthetic: true;
      run: string;
      target: string;
      phase: "handoff";
      next: "handoff";
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      phase: string;
      next: "stopped";
    };

/**
 * Check a fabricated package inventory, probe order, flash ownership and history.
 * No executable, firmware, filesystem object or process is accessed by this stub.
 */
export function checkLaunch(_expected: LaunchExpectation, _observed: unknown): LaunchDecision {
  return { kind: "pending" };
}
