import { isRecord } from "../validation.ts";
import { boundedList, exactFields, identityLabel, natural } from "./trace-values.ts";
import type { Fields } from "./trace-values.ts";

/** Independent expected process and boot identities for the synthetic attempt. */
export interface SupervisorExpectation {
  run: string;
  boot: string;
  parent: string;
  process: string;
  handle: string;
}
type RecoveryOutcomes = {
  innerDestroy: "skipped" | "completed" | "untrusted";
  innerCleanup: "orderly" | "failed" | "ambiguous";
  outerCleanup: "complete" | "retained";
  outerReaped: boolean;
};
type RecoveryResult = { failure: Failure | undefined; forced: boolean; outcomes: RecoveryOutcomes };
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
      forcedDisposal?: true;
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
      recoveryOutcomes?: RecoveryOutcomes;
    };
type Failure = { phase: string; reason: string; failedApply?: { node: string; action: string } };

const nodes = ["cp1", "cp2", "cp3", "worker"];
const phaseLimits = new Map([
  ["boot", 180_000],
  ["create", 600_000],
  ["bridge", 120_000],
  ["authenticated-readiness", 300_000],
  ["apply", 30_000],
  ["bootstrap", 30_000],
  ["export", 30_000],
  ["membership", 120_000],
  ["build", 2_700_000],
  ["harnesses", 2_700_000],
]);
const ordinary = (phase: string) => ({ phase, node: "", action: "" });
const phaseOrder = [
  ...["boot", "create", "bridge", "authenticated-readiness"].map(ordinary),
  ...nodes.flatMap((node) =>
    ["hold", "release"].map((action) => ({ phase: "apply", node, action })),
  ),
  ...["bootstrap", "export", "membership", "build", "harnesses"].map(ordinary),
];

function admissionFailure(value: unknown): string | undefined {
  if (
    !exactFields(value, [
      "hostCpus",
      "allocatedCpus",
      "guestGiB",
      "reservedGiB",
      "headroomGiB",
      "nodes",
      "nodeCpus",
      "nodeGiB",
      "baseGiB",
      "copyGiB",
      "inputGiB",
      "scratchFreeGiB",
    ])
  )
    return "admission-fields";
  if (!natural(value.hostCpus) || value.hostCpus < 16 || value.allocatedCpus !== 12)
    return "inadequate-free-cpus";
  if (
    !natural(value.headroomGiB) ||
    value.headroomGiB < 8 ||
    !natural(value.reservedGiB) ||
    value.reservedGiB < 24 ||
    value.guestGiB !== 20
  )
    return "insufficient-headroom";
  if (value.nodes !== 4 || value.nodeCpus !== 2 || value.nodeGiB !== 2) return "wrong-guest-count";
  if (!natural(value.scratchFreeGiB) || value.scratchFreeGiB < 128) return "insufficient-scratch";
  if (
    !natural(value.baseGiB) ||
    value.baseGiB < 1 ||
    value.baseGiB > 96 ||
    !natural(value.copyGiB) ||
    value.copyGiB < value.baseGiB ||
    value.copyGiB > 96 ||
    !natural(value.inputGiB) ||
    value.inputGiB < 1 ||
    value.inputGiB > 24
  )
    return "disk-budget";
  return undefined;
}

function executionFailure(phases: unknown, from: number, until: number): Failure | undefined {
  const failure = (reason: string): Failure => ({ phase: "execution", reason });
  if (!boundedList(phases, phaseOrder.length)) return failure("phase-order");
  if (phases.length !== phaseOrder.length) {
    const absent = phaseOrder.find(
      ({ phase, node, action }) =>
        !phases.some(
          (entry) =>
            isRecord(entry) &&
            entry.phase === phase &&
            entry.node === node &&
            entry.action === action,
        ),
    );
    return failure(absent === undefined ? "phase-order" : `missing-phase:${absent.phase}`);
  }
  let end = from;
  let buildAndHarnesses = 0;
  for (const [index, identity] of phaseOrder.entries()) {
    const record = phases[index];
    if (
      !exactFields(record, ["phase", "node", "action", "start", "end"]) ||
      record.phase !== identity.phase ||
      record.node !== identity.node ||
      record.action !== identity.action ||
      !natural(record.start) ||
      !natural(record.end) ||
      record.start < end ||
      record.end < record.start
    )
      return failure("phase-order");
    const duration = record.end - record.start;
    const limit = phaseLimits.get(identity.phase);
    if (limit === undefined || duration > limit) {
      const fault = failure(`deadline:${identity.phase}`);
      return identity.phase === "apply"
        ? { ...fault, failedApply: { node: identity.node, action: identity.action } }
        : fault;
    }
    if (identity.phase === "build" || identity.phase === "harnesses") buildAndHarnesses += duration;
    end = record.end;
  }
  if (buildAndHarnesses > 2_700_000) return failure("deadline:build-and-harnesses");
  return end > until ? failure("phase-after-stop") : undefined;
}

const launch = [
  ["intent", ["durable"]],
  ["create", []],
  ["parent-guard", ["parent"]],
  ["register", ["process", "boot", "handle"]],
  ["armed", ["durable"]],
  ["start", []],
  ["inspect", ["executable", "channels", "paused", "inputs"]],
  ["continue", []],
  ["ready", []],
  ["stop-dispatch", []],
] as const;
const cleanup = [
  ["reprove", ["process", "boot", "handle", "writers"], 0],
  ["inner-destroy", ["doneAt"], 120_000],
  ["terminate", ["doneAt"], 15_000],
  ["survivor-observation", ["doneAt", "survivors"], 15_000],
  ["powerdown", ["doneAt"], 45_000],
] as const;
const finalCleanup = [
  ["exit", [], 0],
  ["reap", [], 0],
  ["cleanup", ["doneAt", "exact"], 30_000],
] as const;

function launchReason(
  expected: SupervisorExpectation,
  type: string,
  event: Fields,
): string | undefined {
  switch (type) {
    case "intent":
      return event.durable === true ? undefined : "no-durable-intent";
    case "parent-guard":
      return event.parent === expected.parent ? undefined : "parent-died";
    case "register":
      return event.process === expected.process &&
        event.boot === expected.boot &&
        event.handle === expected.handle
        ? undefined
        : "missing-registered-handle";
    case "armed":
      return event.durable === true ? undefined : "no-armed-receipt";
    case "inspect":
      if (event.executable !== true) return "wrong-executable";
      if (event.channels !== 2)
        return event.channels === 0 ? "disconnected-control" : "private-channels-missing";
      if (event.paused !== true) return "unpaused-device";
      return event.inputs === true ? undefined : "changed-input";
    case "stop-dispatch":
      return natural(event.at) && event.at <= 4_200_000
        ? undefined
        : "dispatch-not-stopped-by-minute-70";
    default:
      return undefined;
  }
}

function recoveryReason(
  expected: SupervisorExpectation,
  type: string,
  event: Fields,
  at: number,
  limit: number,
): Failure | undefined {
  const failure = (reason: string, phase = "recovery"): Failure => ({ phase, reason });
  if (limit > 0) {
    if (!natural(event.doneAt) || event.doneAt < at) return failure("recovery-time");
    if (event.doneAt > 4_500_000) return failure("hard-deadline", "cleanup");
    if (event.doneAt - at > limit) {
      if (type === "inner-destroy") return failure("destroy-timeout");
      if (type === "terminate") return failure("owned-termination-timeout");
      return failure(type.startsWith("outer-") ? `deadline:${type}` : `${type}-timeout`);
    }
  }
  if (type === "reprove") {
    if (event.boot !== expected.boot) return failure("stale-boot");
    if (
      event.process !== expected.process ||
      event.handle !== expected.handle ||
      event.writers !== 1
    )
      return failure("ownership-ambiguous");
  }
  if (type === "cleanup" && event.exact !== true) return failure("inexact-cleanup");
  return undefined;
}

function recoveryIdentity(evidence: unknown): string | undefined {
  if (
    !exactFields(evidence, [
      "expectedProvider",
      "providerState",
      "expectedInterface",
      "observedInterface",
      "innerDestroy",
    ]) ||
    !identityLabel(evidence.expectedProvider) ||
    !identityLabel(evidence.expectedInterface)
  )
    return "recovery-evidence";
  if (evidence.providerState !== "present") return "provider-state-missing";
  return evidence.observedInterface === evidence.expectedInterface
    ? undefined
    : "recycled-interface";
}

function recovery(
  expected: SupervisorExpectation,
  events: unknown[],
  start: number,
  time: number,
  evidence: unknown,
): RecoveryResult {
  const termIndex = events.findIndex((event) => isRecord(event) && event.type === "outer-term");
  const killIndex = events.findIndex((event) => isRecord(event) && event.type === "outer-kill");
  const result: RecoveryResult = {
    failure: undefined,
    forced: termIndex !== -1,
    outcomes: {
      innerDestroy: "untrusted",
      innerCleanup: "ambiguous",
      outerCleanup: "retained",
      outerReaped: false,
    },
  };
  const fail = (failure: Failure) => {
    result.failure ??= failure;
    return result;
  };
  const order: (readonly [string, readonly string[], number])[] = [...cleanup];
  if (termIndex !== -1) order.push(["outer-term", ["doneAt"], 15_000]);
  if (killIndex !== -1) order.push(["outer-kill", ["doneAt"], 15_000]);
  order.push(...finalCleanup);
  let previous = time;
  for (const [offset, [type, fields, limit]] of order.entries()) {
    const event = events[start + offset];
    if (event === undefined) return fail({ phase: type, reason: `interrupted:${type}` });
    if (type === "exit" && isRecord(event) && event.type === "shutdown-ack")
      return fail({ phase: "recovery", reason: "acknowledged-shutdown-without-exit" });
    if (type === "powerdown" && killIndex !== -1 && (termIndex === -1 || killIndex <= termIndex))
      return fail({ phase: "recovery", reason: "escalation-order" });
    if (
      !exactFields(event, ["type", "at", ...fields]) ||
      (event.type !== type &&
        !(type === "inner-destroy" && event.type === "inner-destroy-skipped")) ||
      !natural(event.at) ||
      event.at < previous
    )
      return fail({
        phase: "recovery",
        reason: type === "exit" || type === "reap" ? `no-${type}` : "recovery-order",
      });
    if (event.at > 4_500_000) return fail({ phase: "cleanup", reason: "hard-deadline" });
    if (type === "inner-destroy") {
      const skipped = event.type === "inner-destroy-skipped";
      const identity = evidence === undefined ? undefined : recoveryIdentity(evidence);
      if (identity !== undefined) {
        result.failure ??= { phase: "recovery", reason: identity };
        if (skipped && isRecord(evidence) && evidence.innerDestroy === "skipped")
          result.outcomes.innerDestroy = "skipped";
      } else if (skipped || (isRecord(evidence) && evidence.innerDestroy !== "completed")) {
        result.failure ??= { phase: "recovery", reason: "destroy-outcome" };
      }
    }
    const fault = recoveryReason(expected, type, event, event.at, limit);
    if (fault !== undefined) return fail(fault);
    if (type === "inner-destroy" && result.failure === undefined)
      result.outcomes.innerDestroy = "completed";
    if (type === "survivor-observation") {
      const failure = { phase: "recovery", reason: "surviving-writer" };
      if (!natural(event.survivors)) return fail(failure);
      if (event.survivors > 0) {
        result.failure ??= failure;
        result.outcomes.innerCleanup = "failed";
      } else if (result.outcomes.innerDestroy === "completed") {
        result.outcomes.innerCleanup = "orderly";
      }
    }
    if (type === "reap") result.outcomes.outerReaped = true;
    previous = natural(event.doneAt) ? event.doneAt : event.at;
  }
  if (start + order.length !== events.length)
    return fail({ phase: "recovery", reason: "extra-event" });
  result.outcomes.outerCleanup = "complete";
  return result;
}

/**
 * Reduce an invented chronological trace. Supplied recovery evidence gates inner destruction.
 * Scenario qualification requires that evidence even though standalone trace checks can omit it.
 */
export function advanceSupervisor(
  expected: SupervisorExpectation,
  trace: unknown,
  recoveryEvidence?: unknown,
): SupervisorDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.process } as const;
  const refuse = (
    failure: Failure,
    cleaned = false,
    recoveryOutcomes?: RecoveryOutcomes,
  ): SupervisorDecision => ({
    ...scope,
    ...failure,
    kind: "refused",
    dispatch: false,
    cleanup: cleaned ? "complete" : "retained",
    reservation: cleaned ? "released" : "retained",
    ...(recoveryOutcomes === undefined ? {} : { recoveryOutcomes }),
  });
  if (!exactFields(trace, ["loggingAvailable", "phases", "admission", "events"]))
    return refuse({ phase: "execution", reason: "unknown-envelope-field" });
  const admission = admissionFailure(trace.admission);
  if (admission !== undefined) return refuse({ phase: "admission", reason: admission });
  if (!boundedList(trace.events, 32)) return refuse({ phase: "execution", reason: "event-limit" });

  let previous = 0;
  let continued = 0;
  let first: Failure | undefined =
    trace.loggingAvailable === true
      ? undefined
      : { phase: "execution", reason: "lost-evidence-sink" };
  for (const [index, [type, fields]] of launch.entries()) {
    const event = trace.events[index];
    const valid =
      exactFields(event, ["type", "at", ...fields]) &&
      event.type === type &&
      natural(event.at) &&
      event.at >= previous;
    if (!valid) {
      if (first !== undefined) return refuse(first);
      if (event === undefined) return refuse({ phase: type, reason: `interrupted:${type}` });
      if (isRecord(event) && event.type === "lost-journal")
        return refuse({ phase: "intent", reason: "lost-journal" });
      const reason =
        type === "parent-guard"
          ? "no-parent-guard"
          : isRecord(event) && event.type === "eof"
            ? "eof-on-private-channel"
            : type === "inspect" && isRecord(event) && event.type === "start"
              ? "start-twice"
              : "event-order";
      return refuse({ phase: "execution", reason });
    }
    if (!isRecord(event) || !natural(event.at))
      return refuse({ phase: "execution", reason: "event-time" });
    const reason = launchReason(expected, type, event);
    if (reason !== undefined) first ??= { phase: "execution", reason };
    previous = event.at;
    if (type === "continue") continued = previous;
  }
  first ??= executionFailure(trace.phases, continued, previous);
  const recovered = recovery(expected, trace.events, launch.length, previous, recoveryEvidence);
  const failure = first ?? recovered.failure;
  if (failure !== undefined)
    return refuse(failure, recovered.failure === undefined, recovered.outcomes);
  return {
    ...scope,
    kind: "complete",
    phase: "cleanup",
    cleanup: "complete",
    reservation: "released",
    ...(recovered.forced ? { forcedDisposal: true } : {}),
  };
}
