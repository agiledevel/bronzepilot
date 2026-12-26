/** Independent expected process and boot identities for the synthetic attempt. */
export interface SupervisorExpectation {
  run: string;
  boot: string;
  parent: string;
  process: string;
  handle: string;
}
/** Simulated cleanup is distinct from observed real process exit and reaping. */
export type SupervisorDecision =
  | { kind: "pending" }
  | {
      kind: "complete";
      synthetic: true;
      run: string;
      target: string;
      phase: "cleanup";
      cleanup: "complete";
      reservation: "released";
    }
  | {
      kind: "refused";
      synthetic: true;
      dispatch: false;
      run: string;
      target: string;
      phase: string;
      reason: string;
      failedApply?: { node: string; action: string };
      cleanup: "complete" | "retained";
      reservation: "released" | "retained";
    };
/** Reduce an invented, bounded process-supervision trace without process operations. */
export function advanceSupervisor(
  _expected: SupervisorExpectation,
  _trace: unknown,
): SupervisorDecision {
  return { kind: "pending" };
}
