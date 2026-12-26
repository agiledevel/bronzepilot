/** Independent pins for a fabricated evidence journal. */
export interface ReceiptExpectation {
  run: string;
  source: string;
  base: string;
  lockHash: string;
  manifestHash: string;
  server: string;
}
/** Only synthetic evidence outcomes are expressible. */
export type ReceiptDecision =
  | { kind: "pending" }
  | { kind: "committed"; synthetic: true; dispatch: true }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      dispatch: false;
    };
/** Check invented journal records and publication ordering without file access. */
export function verifyReceipts(_expected: ReceiptExpectation, _trace: unknown): ReceiptDecision {
  return { kind: "pending" };
}

/** Synthetic evidence summary, including both independent cleanup results. */
export type ScenarioDecision =
  | { kind: "pending" }
  | { kind: "complete"; synthetic: true; innerCleanup: "orderly"; outerCleanup: "complete" }
  | {
      kind: "incomplete";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      success: false;
    };
/** Validate an invented integrated trace against independently supplied pins. */
export function verifyScenario(_expected: ReceiptExpectation, _trace: unknown): ScenarioDecision {
  return { kind: "pending" };
}
