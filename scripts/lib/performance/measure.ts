/** One ordered per-trial distribution in its stated units. */
export interface Metric {
  name: string;
  workload: string;
  environment: string;
  load: string;
  origin: string;
  values: number[];
  n: number;
  min: number;
  p50: number;
  p95: number;
  max: number;
  unit: string;
}

/** Collection report, including coverage that has not been measured. */
export interface MeasurementReport {
  status: string;
  origin: string;
  metrics: Metric[];
  coverage: Array<{
    scenario: string;
    represented: number;
    target: number;
    status: string;
    reason: string;
  }>;
}

/** Aggregate validated observations into per-trial metrics and distributions without rounding. */
export function measure(_input: unknown): MeasurementReport {
  throw new Error("measurement contract not implemented");
}
