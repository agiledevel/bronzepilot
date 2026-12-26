import { isCommitSha, isRecord } from "../validation.ts";

type Validator<T> = (value: unknown) => value is T;
type Shape = Record<string, Validator<unknown>>;
type Fields<S extends Shape> = { [K in keyof S]: S[K] extends Validator<infer T> ? T : never };

const object =
  <S extends Shape>(shape: S): Validator<Fields<S>> =>
  (value): value is Fields<S> =>
    isRecord(value) &&
    Object.keys(value).every((key) => Object.hasOwn(shape, key)) &&
    Object.entries(shape).every(([key, valid]) =>
      valid(Object.hasOwn(value, key) ? value[key] : undefined),
    );

const list =
  <T>(valid: Validator<T>, limit: number): Validator<T[]> =>
  (value): value is T[] =>
    Array.isArray(value) && value.length <= limit && Array.from(value).every(valid);

const oneOf =
  <T extends string>(...options: T[]): Validator<T> =>
  (value): value is T =>
    options.some((option) => option === value);

const optional =
  <T>(valid: Validator<T>): Validator<T | undefined> =>
  (value): value is T | undefined =>
    value === undefined || valid(value);

const nonnegative = (value: unknown): value is number =>
  typeof value === "number" && value >= 0 && value <= Number.MAX_SAFE_INTEGER;
const positive = (value: unknown): value is number => nonnegative(value) && value > 0;
const count = (value: unknown): value is number =>
  nonnegative(value) && Number.isSafeInteger(value);
const positiveCount = (value: unknown): value is number => count(value) && value > 0;
const text = (value: unknown): value is string =>
  typeof value === "string" && /^[\x20-\x7e]{1,128}$/u.test(value) && value.trim() !== "";
const identifier = (value: unknown): value is string =>
  typeof value === "string" && /^[a-zA-Z0-9._:-]{1,128}$/u.test(value);
const digest = (value: unknown): value is string =>
  typeof value === "string" && /^[a-f0-9]{64}$/u.test(value);
const yes = (value: unknown): value is true => value === true;
const version = (value: unknown): value is 1 => value === 1;
const cadence = (value: unknown): value is 1000 => value === 1000;
const repetitions = (value: unknown): value is 5 => value === 5;
const environmentKind = oneOf("packaged-native", "test-webview", "browser", "simulated");

const environment = object({
  kind: environmentKind,
  cpu: text,
  cores: positiveCount,
  ramBytes: positiveCount,
  architecture: identifier,
  os: text,
  osVersion: text,
  webview: text,
  webviewVersion: text,
  displayBackend: text,
  width: positiveCount,
  height: positiveCount,
  scale: positive,
  refreshHz: positive,
});
const method = object({
  version: oneOf("1"),
  clockResolutionMs: positive,
  cadenceMs: cadence,
  repetitions,
  theme: identifier,
  density: identifier,
  input: identifier,
});
const source = object({
  revision: isCommitSha,
  artifactFormat: identifier,
  artifactDigest: digest,
});

const probe = object({
  subscription: identifier,
  events: list(
    object({
      sequence: positiveCount,
      kind: oneOf("status", "replacement"),
      connection: positiveCount,
      subscription: identifier,
    }),
    256,
  ),
});
const idlePoint = object({
  timeMs: nonnegative,
  members: list(object({ id: identifier, pssBytes: count, cpuMs: nonnegative }), 512),
});
const replayPoint = object({
  timeMs: nonnegative,
  members: list(object({ id: identifier, pssBytes: count }), 512),
  completed: count,
  inputMs: nonnegative,
  completionMs: nonnegative,
  drainMs: nonnegative,
  drained: yes,
});
const local = object({
  index: count,
  launch: object({
    coldRequest: nonnegative,
    coldReady: nonnegative,
    exit: nonnegative,
    warmRequest: nonnegative,
    warmReady: nonnegative,
    coldHomeVisible: yes,
    warmHomeVisible: yes,
    navigationUsable: yes,
    cleanExit: yes,
  }),
  navigation: list(
    object({
      destination: oneOf("talos", "workloads", "settings", "home"),
      input: nonnegative,
      frame: nonnegative,
      selected: yes,
      headingVisible: yes,
    }),
    4,
  ),
  idle: list(idlePoint, 512),
  probe: optional(probe),
});
const replay = object({
  index: count,
  replay: list(replayPoint, 512),
  replayClosed: yes,
  replayCloseMs: positive,
  probe: optional(probe),
});
const requiredRoles = ["application", "helper", "webview"] as const;
const roster = list(object({ id: identifier, role: oneOf(...requiredRoles) }), 512);
const localWorkload = {
  workload: oneOf("local"),
  load: oneOf("local"),
  roster,
};
const clusterWorkload = {
  workload: oneOf("imported-cluster"),
  load: oneOf("real-cluster"),
  roster,
};
const replayWorkload = {
  workload: oneOf("terminal-replay"),
  load: oneOf("synthetic"),
  roster,
};
const localSeries = object({ ...localWorkload, trials: list(local, 5) });
const clusterSeries = object({ ...clusterWorkload, trials: list(local, 5) });
const replaySeries = object({ ...replayWorkload, trials: list(replay, 5) });
const localConditions = object(localWorkload);
const clusterConditions = object(clusterWorkload);
const replayConditions = object(replayWorkload);
type Validated<V> = V extends Validator<infer T> ? T : never;
type Series = Validated<typeof localSeries | typeof clusterSeries | typeof replaySeries>;
type WorkloadConditions = Validated<
  typeof localConditions | typeof clusterConditions | typeof replayConditions
>;
const workloadConditions = (value: unknown): value is WorkloadConditions =>
  localConditions(value) || clusterConditions(value) || replayConditions(value);
const series = (value: unknown): value is Series =>
  localSeries(value) || clusterSeries(value) || replaySeries(value);
const conditions = {
  environment,
  method,
  applicationState: identifier,
  counts: object({ profiles: count, clusters: count, nodes: count, objects: count }),
};
const observations = object({
  ...conditions,
  version,
  source,
  origin: oneOf("invented", "observed"),
  series: list(series, 8),
});

/** A validated ordered trial for launch pairs, navigation and idle resources. */
export type LocalTrial = Validated<typeof local>;
/** A validated trial for synthetic terminal replay. */
export type ReplayTrial = Validated<typeof replay>;
/** A versioned observation document with separate workload and evidence classes. */
export type ObservationDocument = Validated<typeof observations>;

/** Limits any report to the supplied evidence regardless of the declared environment. */
export const observationEvidence = Object.freeze({
  basis: "declared-observations",
  acquisition: "unverified",
  packageQualification: "not-established",
});

function completeRoster(entries: Series["roster"]): boolean {
  const ids = new Set(entries.map((entry) => entry.id));
  const roles = new Set(entries.map((entry) => entry.role));
  return ids.size === entries.length && requiredRoles.every((role) => roles.has(role));
}

/** Reject a bad input with a fixed stage and no caller-provided values. */
export function invalid(stage: "observations" | "trace" | "comparison"): never {
  throw new Error(`invalid performance ${stage}`);
}

/** Validate the shape, exact field sets and bounded metadata before aggregation. */
export function parseObservations(input: unknown): ObservationDocument {
  if (
    !observations(input) ||
    input.series.length === 0 ||
    new Set(input.series.map((entry) => entry.workload)).size !== input.series.length ||
    !input.series.every((entry) => completeRoster(entry.roster)) ||
    (input.origin === "observed" && input.environment.kind === "simulated")
  ) {
    invalid("observations");
  }
  return input;
}

const comparison = object({
  version,
  baseline: observations,
  candidate: observations,
  policy: object({
    scope: oneOf("invented", "observed", "package"),
    baselineRevision: isCommitSha,
    baselineDigest: digest,
    candidateRevision: isCommitSha,
    candidateDigest: digest,
    methodVersion: oneOf("1"),
    environment: environmentKind,
    conditions: object({ ...conditions, workloads: list(workloadConditions, 8) }),
    margins: list(
      object({
        metric: identifier,
        load: oneOf("local", "synthetic", "real-cluster"),
        unit: oneOf("ms", "%", "MiB", "MiB/min"),
        margin: nonnegative,
        reason: text,
      }),
      23,
    ),
  }),
});

/** Validate comparison field sets and policy syntax before recomputing either report. */
export function parseComparison(input: unknown): Validated<typeof comparison> {
  if (!comparison(input)) invalid("comparison");
  return input;
}
