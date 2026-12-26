/** A reported excess over a reviewed ceiling, expressed in the metric's units. */
export interface Overrun {
  metric: string;
  statistic: string;
  unit: string;
  observed: number;
  ceiling: number;
}

/** The result of comparing separately supplied observations and reviewed policy. */
export interface BudgetReport {
  status: string;
  origin: string;
  overruns: Overrun[];
}

/** Recompute a baseline and candidate and compare them to independently reviewed margins. */
export function checkBudgets(_input: unknown): BudgetReport {
  throw new Error("budget contract not implemented");
}
