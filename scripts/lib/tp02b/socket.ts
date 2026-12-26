/** Caller and namespace are independently bound to an invented harness invocation. */
export interface SocketExpectation {
  run: string;
  invocation: string;
  caller: string;
  harness: string;
  namespace: string;
  bridge: number;
}

/** A result models identity decisions only; it cannot operate on sockets. */
export type SocketDecision =
  | { kind: "pending" }
  | {
      kind: "acknowledged";
      synthetic: true;
      run: string;
      target: string;
      phase: "acknowledged";
      count: number;
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      phase: string;
      laterDispatch: false;
    };

/** Check fabricated inspection, receipt, recheck and acknowledgement events. */
export function advanceSocket(_expected: SocketExpectation, _trace: unknown): SocketDecision {
  return { kind: "pending" };
}
