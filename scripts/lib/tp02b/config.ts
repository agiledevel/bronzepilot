import { isDeepStrictEqual } from "node:util";
import { isRecord } from "../validation.ts";
import { boundedList, exactFields, identityLabel, natural } from "./trace-values.ts";
import type { Fields } from "./trace-values.ts";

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

const addresses = { cp1: "10.79.0.2", cp2: "10.79.0.3", cp3: "10.79.0.4", worker: "10.79.0.5" };
const releaseSelector = 'disk.dev_path == "/dev/vda"';
const mirrorPaths = {
  "factory.talos.dev": "/factory",
  "ghcr.io": "/ghcr",
  "registry.k8s.io": "/k8s",
};
const installer = "sha256:dd83f0d347dc1112cc396cd1307fed051422eb98cb0571fe7b52d9a4c607dbe1";

function validIdentity(expected: NodeExpectation, identity: unknown): boolean {
  const fixed = Object.entries(addresses).find(([node]) => node === expected.node);
  return (
    fixed?.[1] === expected.address &&
    expected.role === (expected.node === "worker" ? "worker" : "control-plane") &&
    [
      expected.run,
      expected.boot,
      expected.launcher,
      expected.disk,
      expected.media,
      expected.namespace,
    ].every(identityLabel) &&
    /^02(?::[0-9a-f]{2}){5}$/u.test(expected.mac) &&
    natural(expected.bridge) &&
    expected.bridge > 0 &&
    natural(expected.peer) &&
    expected.peer > 0 &&
    expected.peer !== expected.bridge &&
    isDeepStrictEqual(identity, { ...expected, route: "10.79.0.0/24", lease: expected.address })
  );
}

function heldMismatch(expected: NodeExpectation, held: unknown): string | undefined {
  if (!isRecord(held)) return "hold-configuration";
  if (held.selector !== "false") return "wrong-hold-selector";
  if (held.role !== expected.role) return "role";
  if (held.legacyOverride !== false) return "legacy-installer-override";
  if (held.prefetch !== false) return "prefetch-enabled";
  if (held.externalDiscovery !== false) return "external-discovery";
  if (held.installer !== installer) return "wrong-installer-digest";
  if (held.ca !== "synthetic-ca" || held.root !== held.ca) return "untrusted-root";
  if (held.san !== "10.79.0.1") return "wrong-registry-san";
  if (held.timeServer !== "10.79.0.1") return "nonlocal-time-source";
  if (held.timeTimeoutFallback !== false) return "time-fallback";
  if (
    held.mirror !== "https://10.79.0.1:5000" ||
    held.skipFallback !== true ||
    !isDeepStrictEqual(held.hosts, Object.keys(mirrorPaths))
  )
    return "external-mirror";
  if (isRecord(held.mirrorPaths) && new Set(Object.values(held.mirrorPaths)).size < 3)
    return "mirror-path-collision";
  if (!isDeepStrictEqual(held.mirrorPaths, mirrorPaths)) return "mirror-path";
  return Object.keys(held).length === 15 ? undefined : "hold-configuration";
}

type Clock = { monotonicMs: number; utcMs: number; l1Ms?: number };
function clockResult(expected: NodeExpectation, event: Fields, previous: Clock): Clock | string {
  const { monotonicMs, utcMs, l1Ms, rtcMs, exchange } = event;
  if (
    !natural(monotonicMs) ||
    !natural(utcMs) ||
    monotonicMs <= previous.monotonicMs ||
    utcMs < previous.utcMs
  )
    return "backwards-clock";
  const projected = expected.utcAnchorMs + (monotonicMs - expected.monotonicAnchorMs);
  if (!natural(projected) || utcMs !== projected) return "clock-projection";
  if (!natural(l1Ms) || Math.abs(l1Ms - projected) > 60_000) return "clock-l1";
  if (previous.l1Ms !== undefined && l1Ms < previous.l1Ms) return "backwards-l1-clock";
  if (!natural(rtcMs) || Math.abs(rtcMs - l1Ms) > 5_000) return "rtc-outside-tolerance";
  if (
    !natural(expected.certificateNotBeforeMs) ||
    !natural(expected.certificateNotAfterMs) ||
    [utcMs, l1Ms, rtcMs].some(
      (time) => time < expected.certificateNotBeforeMs || time > expected.certificateNotAfterMs,
    )
  )
    return "certificate-validity";
  if (exchange !== true) return "no-time-exchange";
  return { monotonicMs, utcMs, l1Ms };
}

const steps = [
  ["blank-disk", "nonblank-disk", ["disk", "count"]],
  ["apply-hold", "missing-hold", []],
  ["pending", "missing-pending", []],
  ["clock", "missing-clock", ["monotonicMs", "utcMs", "l1Ms", "rtcMs", "exchange"]],
  ["trust", "missing-effective-trust", ["resolver", "talosIdentity", "contentBytes"]],
  ["durable-proof", "missing-durable-proof", []],
  ["installer-only", "missing-installer-gate", []],
  ["authenticated-release", "missing-release", ["selector", "outcome"]],
  ["reboot", "no-new-boot", ["previousBoot"]],
  [
    "rebind",
    "missing-rebinding",
    ["launcher", "disk", "media", "mac", "namespace", "bridge", "peer", "lease", "firmware"],
  ],
  ["clock", "missing-post-reboot-clock", ["monotonicMs", "utcMs", "l1Ms", "rtcMs", "exchange"]],
  ["trust", "missing-post-reboot-trust", ["resolver", "talosIdentity", "contentBytes"]],
  ["normal-content", "missing-normal-content", []],
] as const;

/** Validate an invented ordered node trace against independent identity and time. */
export function advanceNode(expected: NodeExpectation, trace: unknown): NodeDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.node } as const;
  const refuse = (failurePhase: string, reason: string): NodeDecision => ({
    ...scope,
    kind: "refused",
    phase: "stopped",
    failurePhase,
    reason,
    normalContent: false,
    installerContent: false,
    retryAllowed: false,
  });
  if (!exactFields(trace, ["identity", "held", "released", "stored", "events"]))
    return refuse("transition", "unknown-envelope-field");
  if (!validIdentity(expected, trace.identity)) {
    const identity = isRecord(trace.identity) ? trace.identity : {};
    const reason =
      identity.route !== "10.79.0.0/24"
        ? "route-drift"
        : identity.media !== expected.media
          ? "wrong-boot-media"
          : identity.mac !== expected.mac
            ? "mac-drift"
            : identity.peer !== expected.peer
              ? "wrong-peer-interface"
              : "identity";
    return refuse("identity", reason);
  }
  const configFault = heldMismatch(expected, trace.held);
  if (configFault !== undefined) return refuse("configuration", configFault);
  if (!isRecord(trace.stored) || !isDeepStrictEqual(trace.stored, trace.held))
    return refuse("configuration", "stored-configuration-mismatch");
  if (!isRecord(trace.released) || trace.released.selector !== releaseSelector)
    return refuse("configuration", "wrong-release-selector");
  if (!isDeepStrictEqual(trace.released, { ...trace.stored, selector: releaseSelector }))
    return refuse("configuration", "release-configuration-mismatch");
  if (!boundedList(trace.events, 32)) return refuse("transition", "event-limit");

  let boot = expected.boot;
  let clock: Clock = { monotonicMs: expected.monotonicAnchorMs, utcMs: expected.utcAnchorMs };
  for (const [index, [type, missing, fields]] of steps.entries()) {
    const event = trace.events[index];
    if (isRecord(event) && event.type === "content")
      return refuse("configuration", "early-installer");
    if (type === "reboot" && isRecord(event) && event.type === "authenticated-release")
      return refuse("transition", "repeat-release");
    if (!exactFields(event, ["type", "boot", ...fields]) || event.type !== type)
      return refuse("transition", missing);
    if (type === "reboot") {
      if (!identityLabel(event.boot) || event.boot === boot || event.previousBoot !== boot)
        return refuse("transition", "no-new-boot");
      boot = event.boot;
    } else if (event.boot !== boot) return refuse("transition", "stale-boot-proof");

    switch (type) {
      case "blank-disk":
        if (event.count !== 1 || event.disk !== expected.disk)
          return refuse("transition", "nonblank-disk");
        break;
      case "clock": {
        const result = clockResult(expected, event, clock);
        if (typeof result === "string") return refuse("clock", result);
        clock = result;
        break;
      }
      case "trust":
        if (event.contentBytes !== 0) return refuse("transition", "content-served-before-proof");
        if (event.talosIdentity !== expected.node)
          return refuse("identity", "wrong-authenticated-talos-identity");
        if (event.resolver !== true)
          return refuse(
            "transition",
            index === 4 ? "missing-effective-trust" : "missing-post-reboot-trust",
          );
        break;
      case "authenticated-release":
        if (event.selector !== releaseSelector)
          return refuse("configuration", "wrong-release-selector");
        if (event.outcome !== "applied")
          return refuse(
            "release",
            event.outcome === "interrupted"
              ? "release-interrupted"
              : event.outcome === "ambiguous"
                ? "release-ambiguous"
                : "release-failed",
          );
        break;
      case "rebind":
        if (event.disk !== expected.disk) return refuse("transition", "disk-replacement");
        if (
          !isDeepStrictEqual(event, {
            type,
            boot,
            disk: expected.disk,
            launcher: expected.launcher,
            media: expected.media,
            mac: expected.mac,
            namespace: expected.namespace,
            bridge: expected.bridge,
            peer: expected.peer,
            lease: expected.address,
            firmware: true,
          })
        )
          return refuse("transition", "missing-rebinding");
        break;
      default:
        break;
    }
  }
  if (trace.events.length !== steps.length) return refuse("transition", "extra-event");
  return { ...scope, kind: "admit", phase: "normal", installerReleases: 1 };
}
