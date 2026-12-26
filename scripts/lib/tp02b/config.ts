/** Independent identities and trusted time bound a synthetic node lane. */
export interface NodeExpectation {
  run: string;
  node: string;
  role: "control-plane" | "worker";
  address: string;
  boot: string;
  launcher: string;
  disk: string;
  media: string;
  mac: string;
  namespace: string;
  bridge: number;
  peer: number;
  utcAnchorMs: number;
  monotonicAnchorMs: number;
  certificateNotBeforeMs: number;
  certificateNotAfterMs: number;
}

/** A synthetic decision carries no authority to open a real registry lane. */
export type NodeDecision =
  | { kind: "pending" }
  | {
      kind: "admit";
      synthetic: true;
      run: string;
      target: string;
      phase: "normal";
      installerReleases: 1;
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      phase: "stopped";
      failurePhase: string;
      normalContent: false;
      installerContent: false;
      retryAllowed: false;
    };

/** Validate an invented ordered node trace against independent expected identity. */
export function advanceNode(_expected: NodeExpectation, _trace: unknown): NodeDecision {
  return { kind: "pending" };
}
