import { isDeepStrictEqual } from "node:util";
import { measure } from "./measure.ts";
import { invalid, parseComparison } from "./observations.ts";
import type { ObservationDocument } from "./observations.ts";

type Metric = ReturnType<typeof measure>["metrics"][number];
type Conditions = ReturnType<typeof parseComparison>["policy"]["conditions"];

/** A scoped p95 overrun with the measured value and reviewed ceiling in the same units. */
interface Overrun {
  metric: string;
  workload: Metric["workload"];
  load: Metric["load"];
  statistic: "p95";
  unit: string;
  observed: number;
  ceiling: number;
}

const metricKey = (load: Metric["load"], metric: string) => `${load}:${metric}`;

function orderedWorkloads(workloads: Conditions["workloads"]) {
  return workloads
    .map(({ workload, load, roster }) => ({
      workload,
      load,
      roster: [...roster].sort((a, b) => a.id.localeCompare(b.id)),
    }))
    .sort((a, b) => a.workload.localeCompare(b.workload));
}

function captureCoverage({ series, missing, coverage }: ReturnType<typeof measure>) {
  return { series, missing, coverage };
}

/** Recompute both reports and check every required p95 against its reviewed absolute margin. */
export function checkBudgets(input: unknown) {
  const { baseline, candidate, policy } = parseComparison(input);
  const reviewed = {
    ...policy.conditions,
    environment: { ...policy.conditions.environment, kind: policy.environment },
    workloads: orderedWorkloads(policy.conditions.workloads),
  };
  const matchesReviewed = ({
    environment,
    method,
    applicationState,
    counts,
    series,
  }: ObservationDocument) =>
    isDeepStrictEqual(reviewed, {
      environment,
      method,
      applicationState,
      counts,
      workloads: orderedWorkloads(series),
    });
  if (
    baseline.source.revision !== policy.baselineRevision ||
    baseline.source.artifactDigest !== policy.baselineDigest ||
    candidate.source.revision !== policy.candidateRevision ||
    candidate.source.artifactDigest !== policy.candidateDigest ||
    baseline.source.artifactFormat !== candidate.source.artifactFormat ||
    baseline.environment.kind !== policy.environment ||
    baseline.method.version !== policy.methodVersion ||
    !matchesReviewed(baseline) ||
    !matchesReviewed(candidate) ||
    baseline.origin !== candidate.origin ||
    (policy.scope === "invented") !== (baseline.origin === "invented") ||
    (policy.scope === "package" && policy.environment !== "packaged-native")
  ) {
    invalid("comparison");
  }

  const reference = measure(baseline);
  const current = measure(candidate);
  const margins = new Map(policy.margins.map((row) => [metricKey(row.load, row.metric), row]));
  const candidates = new Map(current.metrics.map((row) => [metricKey(row.load, row.name), row]));
  if (
    !reference.series.some((entry) => entry.load === "local") ||
    !reference.series.some((entry) => entry.load === "synthetic") ||
    margins.size !== policy.margins.length ||
    margins.size !== reference.metrics.length ||
    candidates.size !== reference.metrics.length
  ) {
    invalid("comparison");
  }

  const overruns: Overrun[] = [];
  for (const row of reference.metrics) {
    const key = metricKey(row.load, row.name);
    const margin = margins.get(key);
    const measured = candidates.get(key);
    if (!margin || !measured || row.unit !== margin.unit || row.unit !== measured.unit) {
      invalid("comparison");
    }
    const ceiling = row.p95 + margin.margin;
    if (!Number.isFinite(ceiling)) invalid("comparison");
    if (measured.p95 > ceiling) {
      overruns.push({
        metric: row.name,
        workload: row.workload,
        load: row.load,
        statistic: "p95",
        unit: row.unit,
        observed: measured.p95,
        ceiling,
      });
    }
  }

  return {
    version: 1,
    status: overruns.length === 0 ? "pass" : "overrun",
    evidence: reference.evidence,
    scope: policy.scope,
    origin: reference.origin,
    environment: reference.environment,
    baselineRevision: reference.revision,
    baselineDigest: reference.artifactDigest,
    candidateRevision: current.revision,
    candidateDigest: current.artifactDigest,
    methodVersion: reference.methodVersion,
    coverage: {
      checkedLoads: reference.series.map((entry) => entry.load),
      baseline: captureCoverage(reference),
      candidate: captureCoverage(current),
    },
    overruns,
  };
}
