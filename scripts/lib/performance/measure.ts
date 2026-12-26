import { invalid, observationEvidence, parseObservations } from "./observations.ts";
import type { LocalTrial, ObservationDocument, ReplayTrial } from "./observations.ts";

const MiB = 1024 * 1024;
const cadenceMs = 1000;
const toleranceMs = 100;
const destinations = ["talos", "workloads", "settings", "home"] as const;

type Series = ObservationDocument["series"][number];
type Reading = { name: string; unit: string; value: number };
type Point = {
  timeMs: number;
  members: Array<{ id: string; pssBytes: number; cpuMs?: number }>;
};

function readings(unit: string, values: Record<string, number>): Reading[] {
  return Object.entries(values).map(([name, value]) => ({ name, unit, value }));
}

function resources(points: Point[], start: number, intervals: number, roster: ReadonlySet<string>) {
  if (points.length !== intervals + 1) invalid("trace");
  let previousTime = -1;
  let previousMembers = new Map<string, number>();
  return points.map((point, index) => {
    if (
      point.timeMs <= previousTime ||
      Math.abs(point.timeMs - start - index * cadenceMs) > toleranceMs ||
      point.members.length !== roster.size
    ) {
      invalid("trace");
    }

    const members = new Map<string, number>();
    let cpuMs = 0;
    let bytes = 0;
    for (const member of point.members) {
      const cpu = member.cpuMs ?? 0;
      const previousCpu = previousMembers.get(member.id);
      if (
        !roster.has(member.id) ||
        members.has(member.id) ||
        (previousCpu !== undefined && cpu < previousCpu)
      ) {
        invalid("trace");
      }
      members.set(member.id, cpu);
      // Take each owned counter's delta before summing to preserve monotonicity.
      cpuMs += cpu - (previousCpu ?? cpu);
      bytes += member.pssBytes;
    }
    if (cpuMs > Number.MAX_SAFE_INTEGER || !Number.isSafeInteger(bytes)) invalid("trace");
    previousTime = point.timeMs;
    previousMembers = members;
    return { timeMs: point.timeMs, cpuMs, memory: bytes / MiB };
  });
}

// Completion and drain are independently observed before another replay is allowed.
function replayReadings(trial: ReplayTrial, roster: ReadonlySet<string>): Reading[] {
  const initial = trial.replay[0];
  if (!initial || initial.drainMs > initial.timeMs) invalid("trace");
  const start = initial.timeMs;
  const samples = resources(trial.replay, start, 300, roster);
  let drainedAt = start;
  for (const [index, point] of trial.replay.entries()) {
    if (
      point.completed !== index ||
      Math.abs(point.inputMs - start - index * cadenceMs) > toleranceMs ||
      (index === 0 ? point.inputMs !== start : point.inputMs <= drainedAt) ||
      point.completionMs < point.inputMs ||
      point.drainMs < point.completionMs
    ) {
      invalid("trace");
    }
    drainedAt = point.drainMs;
  }
  const first = samples[0];
  const last = samples.at(-1);
  if (!first || !last || last.timeMs < drainedAt || trial.replayCloseMs <= last.timeMs) {
    invalid("trace");
  }
  const growth = last.memory - first.memory;
  return [
    ...readings("MiB", {
      "replay-growth": growth,
      "replay-peak": Math.max(...samples.map((sample) => sample.memory)),
    }),
    ...readings("MiB/min", { "replay-rate": (growth / (last.timeMs - first.timeMs)) * 60000 }),
  ];
}

function localReadings(trial: LocalTrial, roster: ReadonlySet<string>): Reading[] {
  const { coldRequest, coldReady, exit, warmRequest, warmReady } = trial.launch;
  if (
    coldRequest >= coldReady ||
    coldReady >= exit ||
    exit >= warmRequest ||
    warmRequest >= warmReady ||
    trial.navigation.length !== destinations.length
  ) {
    invalid("trace");
  }

  let ready = warmReady;
  const navigation = trial.navigation.map((step, index) => {
    if (
      step.destination !== destinations[index] ||
      step.input < ready ||
      step.frame <= step.input
    ) {
      invalid("trace");
    }
    ready = step.frame;
    return { name: `navigation-${step.destination}`, unit: "ms", value: step.frame - step.input };
  });

  const samples = resources(trial.idle, ready, 60, roster);
  const first = samples[0];
  const last = samples.at(-1);
  if (!first || !last || first.timeMs !== ready) invalid("trace");

  const totalCpuMs = samples.reduce((sum, point) => sum + point.cpuMs, 0);
  if (totalCpuMs > Number.MAX_SAFE_INTEGER) invalid("trace");
  const cpuPercent = (cpuMs: number, elapsedMs: number) => (cpuMs / elapsedMs) * 100;
  const cpuIntervals = samples.slice(1).map((sample, index) => {
    const previous = samples[index];
    if (!previous) invalid("trace");
    return cpuPercent(sample.cpuMs, sample.timeMs - previous.timeMs);
  });
  return [
    ...readings("ms", {
      "cold-start": coldReady - coldRequest,
      "warm-start": warmReady - warmRequest,
    }),
    ...navigation,
    ...readings("%", {
      "idle-cpu-mean": cpuPercent(totalCpuMs, last.timeMs - first.timeMs),
      "idle-cpu-peak": Math.max(...cpuIntervals),
    }),
    ...readings("MiB", {
      "idle-memory-mean": samples.reduce((sum, point) => sum + point.memory, 0) / samples.length,
      "idle-memory-peak": Math.max(...samples.map((point) => point.memory)),
    }),
  ];
}

function probeCount(probe: LocalTrial["probe"]): number | null {
  if (!probe) return null;
  let connection = 1;
  for (const [index, event] of probe.events.entries()) {
    if (
      event.sequence !== index + 1 ||
      event.subscription !== probe.subscription ||
      event.connection < connection ||
      event.connection > connection + Number(index > 0)
    ) {
      invalid("trace");
    }
    connection = event.connection;
  }
  return probe.events.length;
}

function seriesReadings(series: Series, repetitions: number) {
  if (series.trials.length !== repetitions) invalid("trace");
  const roster = new Set(series.roster.map((entry) => entry.id));
  return series.trials.map((trial, index) => {
    if (trial.index !== index) invalid("trace");
    return {
      readings: "launch" in trial ? localReadings(trial, roster) : replayReadings(trial, roster),
      probeEvents: probeCount(trial.probe),
    };
  });
}

function distribution(values: number[]) {
  if (!values.every(Number.isFinite)) invalid("trace");
  const sorted = [...values].sort((a, b) => a - b);
  const min = sorted[0];
  const p50 = sorted[Math.ceil(sorted.length * 0.5) - 1];
  const p95 = sorted[Math.ceil(sorted.length * 0.95) - 1];
  const max = sorted.at(-1);
  if (min === undefined || p50 === undefined || p95 === undefined || max === undefined) {
    invalid("trace");
  }
  return { values, n: values.length, min, p50, p95, max };
}

function coverage(counts: ObservationDocument["counts"]) {
  const targets = [
    { scenario: "profiles", represented: counts.profiles, target: 20 },
    { scenario: "multi-cluster", represented: counts.clusters, target: 3 },
    { scenario: "nodes", represented: counts.nodes, target: 100 },
    { scenario: "discovery", represented: counts.objects, target: 10000 },
    ...["paginated-query", "virtualized-list", "logs"].map((scenario) => ({
      scenario,
      represented: 0,
      target: null,
    })),
  ];
  return targets.map((target) => ({
    ...target,
    status: "unmeasured",
    reason: "Pending TP29 milestone 2 qualification",
  }));
}

/** Aggregate complete trials into scoped distributions, excluding private capture metadata. */
export function measure(input: unknown) {
  const { source, origin, counts, environment, method, series } = parseObservations(input);
  const results = series.map((entry) => {
    const trials = seriesReadings(entry, method.repetitions);
    const first = trials[0];
    if (!first) invalid("trace");
    const scope = {
      workload: entry.workload,
      environment: environment.kind,
      load: entry.load,
      origin,
    };
    return {
      summary: { ...scope, probeEvents: trials.map((trial) => trial.probeEvents) },
      metrics: first.readings.map(({ name, unit }, index) => {
        const values = trials.map((trial) => {
          const reading = trial.readings[index];
          if (!reading || reading.name !== name || reading.unit !== unit) invalid("trace");
          return reading.value;
        });
        return { name, ...scope, ...distribution(values), unit };
      }),
    };
  });
  const missingLoads = (["local", "synthetic", "real-cluster"] as const)
    .filter((load) => !series.some((entry) => entry.load === load))
    .map((load) => ({
      environment: environment.kind,
      load,
      reason: "No observations for this load",
    }));
  const missingEnvironments = (["packaged-native", "test-webview", "browser", "simulated"] as const)
    .filter((kind) => kind !== environment.kind)
    .map((kind) => ({ environment: kind, reason: "No observations for this environment" }));
  return {
    version: 1,
    status: "collected",
    evidence: observationEvidence,
    origin,
    environment: environment.kind,
    revision: source.revision,
    artifactDigest: source.artifactDigest,
    methodVersion: method.version,
    metrics: results.flatMap((entry) => entry.metrics),
    series: results.map((entry) => entry.summary),
    missing: [...missingLoads, ...missingEnvironments],
    coverage: coverage(counts),
  };
}
