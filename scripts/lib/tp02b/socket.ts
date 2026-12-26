import { isDeepStrictEqual } from "node:util";
import { boundedList, exactFields, identityLabel, natural } from "./trace-values.ts";
import type { Fields } from "./trace-values.ts";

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

const endpoint = "10.79.0.1:6443";
const filter = ["state", "established", "dst", "10.79.0.1", "dport", "=", ":6443"];
const inspectArgs = ["-n", "ss", "-H", "-nt", ...filter];
const resetArgs = ["-n", "ss", "-K", ...filter];
const socketFields = [
  "owner",
  "process",
  "fd",
  "inode",
  "local",
  "remote",
  "interface",
  "namespace",
  "state",
  "family",
  "protocol",
  "cookie",
];
const traceFields = [
  "phase",
  "caller",
  "harness",
  "namespace",
  "bridge",
  "inspectArgs",
  "resetArgs",
  "inspected",
  "sanitizedLines",
  "receipt",
  "rechecked",
  "acknowledged",
  "acknowledgementDetails",
  "afterRecheckTransition",
  "acknowledgementMs",
];
type SocketIdentity = Fields & { inode: string; local: string };

function socketIdentity(expected: SocketExpectation, candidate: unknown): SocketIdentity | string {
  if (!exactFields(candidate, socketFields)) return "socket-identity";
  if (candidate.owner !== expected.harness) return "foreign-owner";
  if (candidate.remote !== endpoint) return "wrong-destination";
  if (candidate.namespace !== expected.namespace) return "namespace";
  if (candidate.interface !== expected.bridge) return "bridge-drift";
  if (
    candidate.family !== "ipv4" ||
    candidate.protocol !== "tcp" ||
    candidate.state !== "established"
  )
    return "socket-closed";
  const { cookie, inode, local, process, fd } = candidate;
  const maxWord = 0xffffffff;
  if (
    !boundedList(cookie, 2) ||
    cookie.length !== 2 ||
    !cookie.every((word) => natural(word) && word <= maxWord)
  )
    return "socket-cookie";
  if (cookie.every((word) => word === maxWord)) return "wildcard-cookie";
  if (
    typeof inode !== "string" ||
    !/^[1-9][0-9]{0,19}$/u.test(inode) ||
    BigInt(inode) > 0xffffffffffffffffn ||
    !identityLabel(process) ||
    !identityLabel(fd) ||
    typeof local !== "string" ||
    !/^10\.79\.0\.[1-5]:[1-9][0-9]{0,4}$/u.test(local) ||
    Number(local.split(":")[1]) > 65535
  )
    return "socket-identity";
  return { ...candidate, inode, local };
}

function recheckedSockets(
  expected: SocketExpectation,
  inspected: Map<string, SocketIdentity>,
  rechecked: unknown,
): string | undefined {
  if (!boundedList(rechecked, 64) || rechecked.length !== inspected.size) return "missing-recheck";
  const seen = new Set<string>();
  for (const candidate of rechecked) {
    const socket = socketIdentity(expected, candidate);
    if (typeof socket === "string") return socket;
    const original = inspected.get(socket.inode);
    if (original === undefined || seen.has(socket.inode)) return "changed-inode";
    if (socket.fd !== original.fd) return "changed-descriptor";
    if (!isDeepStrictEqual(socket.cookie, original.cookie)) return "replaced-cookie";
    if (!isDeepStrictEqual(socket, original)) return "changed-socket-identity";
    seen.add(socket.inode);
  }
  return undefined;
}

/** Check fabricated inspection, receipt, recheck and acknowledgements in order. */
export function advanceSocket(expected: SocketExpectation, trace: unknown): SocketDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.harness } as const;
  const refuse = (phase: string, reason: string): SocketDecision => ({
    ...scope,
    kind: "refused",
    phase,
    reason,
    laterDispatch: false,
  });
  if (!exactFields(trace, traceFields)) return refuse("inspect", "unknown-envelope-field");
  if (trace.phase !== "watch") return refuse("inspect", "wrong-phase");
  if (trace.caller !== expected.caller) return refuse("inspect", "wrong-caller");
  if (trace.harness !== expected.harness) return refuse("inspect", "wrong-harness");
  if (trace.namespace !== expected.namespace) return refuse("inspect", "namespace");
  if (trace.bridge !== expected.bridge) return refuse("inspect", "bridge-drift");
  if (
    !isDeepStrictEqual(trace.inspectArgs, inspectArgs) ||
    !isDeepStrictEqual(trace.resetArgs, resetArgs)
  )
    return refuse("inspect", "wrong-arguments");
  if (!boundedList(trace.inspected, 64)) return refuse("inspect", "socket-limit");
  if (trace.inspected.length === 0) return refuse("inspect", "empty-inspect-set");
  const inspected = new Map<string, SocketIdentity>();
  const tuples = new Set<string>();
  const descriptors = new Set<string>();
  const cookies = new Set<string>();
  for (const candidate of trace.inspected) {
    const socket = socketIdentity(expected, candidate);
    if (typeof socket === "string") return refuse("inspect", socket);
    if (inspected.has(socket.inode) || tuples.has(socket.local))
      return refuse("inspect", "duplicate-socket");
    const descriptor = JSON.stringify([socket.process, socket.fd]);
    const cookie = JSON.stringify(socket.cookie);
    if (descriptors.has(descriptor)) return refuse("inspect", "duplicate-process-fd");
    if (cookies.has(cookie)) return refuse("inspect", "duplicate-cookie");
    descriptors.add(descriptor);
    cookies.add(cookie);
    inspected.set(socket.inode, socket);
    tuples.add(socket.local);
  }
  if (trace.sanitizedLines !== inspected.size)
    return refuse("inspect", "wrong-sanitized-line-count");

  const receipt = trace.receipt;
  if (!exactFields(receipt, ["run", "invocation", "issuedMs", "consumedMs", "uses", "identities"]))
    return refuse("receipt", "receipt-fields");
  if (receipt.run !== expected.run) return refuse("receipt", "receipt-run-mismatch");
  if (receipt.invocation !== expected.invocation)
    return refuse("receipt", "receipt-invocation-mismatch");
  if (receipt.uses !== 1) return refuse("receipt", "replayed-receipt");
  if (
    !natural(receipt.issuedMs) ||
    !natural(receipt.consumedMs) ||
    receipt.consumedMs < receipt.issuedMs ||
    receipt.consumedMs - receipt.issuedMs > 5000
  )
    return refuse("receipt", "stale-receipt");
  if (recheckedSockets(expected, inspected, receipt.identities) !== undefined)
    return refuse("receipt", "receipt-identities");
  const recheck = recheckedSockets(expected, inspected, trace.rechecked);
  if (recheck !== undefined) return refuse("recheck", recheck);

  if (trace.afterRecheckTransition !== false)
    return refuse("acknowledge", "state-transition-after-recheck");
  if (
    !natural(trace.acknowledgementMs) ||
    trace.acknowledgementMs < receipt.consumedMs ||
    trace.acknowledgementMs - receipt.consumedMs > 5000
  )
    return refuse("acknowledge", "late-acknowledgement");
  if (
    !boundedList(trace.acknowledged, 64) ||
    trace.acknowledged.some((inode) => typeof inode !== "string" || !inspected.has(inode))
  )
    return refuse("acknowledge", "foreign-acknowledgement");
  if (
    new Set(trace.acknowledged).size !== inspected.size ||
    trace.acknowledged.length !== inspected.size
  )
    return refuse("acknowledge", "partial-acknowledgement");
  if (
    !boundedList(trace.acknowledgementDetails, 64) ||
    trace.acknowledgementDetails.length !== inspected.size
  )
    return refuse("acknowledge", "partial-acknowledgement");
  if (recheckedSockets(expected, inspected, trace.acknowledgementDetails) !== undefined)
    return refuse("acknowledge", "acknowledgement-identity");
  return { ...scope, kind: "acknowledged", phase: "acknowledged", count: inspected.size };
}
