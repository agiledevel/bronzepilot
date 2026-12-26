import type { ClosureExpectation } from "./oci";
import type { LaunchExpectation } from "./firmware";
import type { NodeExpectation } from "./config";
import type { SocketExpectation } from "./socket";
import type { SupervisorExpectation } from "./supervisor";

/** Independent pins for a fabricated evidence journal. */
export interface ReceiptExpectation {
  run: string;
  source: string;
  base: string;
  lockHash: string;
  manifestHash: string;
  server: string;
  nodeProofs: string[];
}
/** Only synthetic evidence outcomes are expressible. */
export type ReceiptDecision =
  | { kind: "pending" }
  | {
      kind: "committed";
      synthetic: true;
      run: string;
      target: string;
      phase: "dispatch";
      dispatch: true;
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      dispatch: false;
      phase: string;
    };
/** Check invented journal records and publication ordering without file access. */
export function verifyReceipts(_expected: ReceiptExpectation, _trace: unknown): ReceiptDecision {
  return { kind: "pending" };
}

/** Independent pins for every synthetic module and expected watch identity. */
export interface ScenarioExpectation extends ReceiptExpectation {
  closure: ClosureExpectation;
  launch: LaunchExpectation;
  node: NodeExpectation;
  nodes: NodeExpectation[];
  socket: SocketExpectation;
  supervisor: SupervisorExpectation;
  expectedUid: string;
  evidencePhases: string[];
}
/** Synthetic evidence summary, including both independent cleanup results. */
export type ScenarioDecision =
  | { kind: "pending" }
  | {
      kind: "complete";
      synthetic: true;
      run: string;
      target: string;
      phase: "complete";
      innerCleanup: "orderly";
      outerCleanup: "complete";
    }
  | {
      kind: "incomplete";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      success: false;
      phase: string;
    };
/** Validate an invented integrated trace against independently supplied pins. */
export function verifyScenario(_expected: ScenarioExpectation, _trace: unknown): ScenarioDecision {
  return { kind: "pending" };
}
