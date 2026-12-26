import { createHash } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import { isRecord } from "../validation.ts";
import { advanceNode, type NodeExpectation } from "./config.ts";
import { checkLaunch, type LaunchExpectation } from "./firmware.ts";
import { verifyClosure, type ClosureExpectation } from "./oci.ts";
import { advanceSocket, type SocketExpectation } from "./socket.ts";
import { advanceSupervisor, type SupervisorExpectation } from "./supervisor.ts";
import { boundedList, exactFields, identityLabel, type Fields } from "./trace-values.ts";

/** Independent pins for a fabricated evidence journal. */
export interface ReceiptExpectation {
  run: string;
  source: string;
  base: string;
  lockHash: string;
  manifestHash: string;
  server: string;
  nodeProofs: string[];
}
/** Only synthetic evidence outcomes are expressible. */
export type ReceiptDecision =
  | { kind: "pending" }
  | {
      kind: "committed";
      synthetic: true;
      run: string;
      target: string;
      phase: "dispatch";
      dispatch: true;
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      dispatch: false;
      phase: string;
    };
const receiptBindings = ["source", "base", "manifestHash", "lockHash", "server"] as const;
const journalOrder = [
  "intent",
  "temp-exclusive",
  "temp-sync",
  "original-recheck",
  "rename",
  "directory-sync",
  "reread",
  "receipt",
  "version",
];
type Fault = { phase: string; reason: string };
const journalFault = (reason: string): Fault => ({ phase: "journal", reason });

function hash(bytes: string | Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function decodedCa(value: unknown): Buffer | undefined {
  if (typeof value !== "string" || value.length === 0 || value.length > 64 * 1024) return undefined;
  const decoded = Buffer.from(value, "base64");
  return decoded.toString("base64") === value ? decoded : undefined;
}

function bindingFault(expected: ReceiptExpectation, actual: unknown): string | undefined {
  if (!exactFields(actual, ["run", "nodeProofs", ...receiptBindings])) return "binding-fields";
  if (actual.run !== expected.run) return "stale-run";
  for (const field of receiptBindings) {
    if (actual[field] !== expected[field]) return `binding:${field}`;
  }
  return isDeepStrictEqual(actual.nodeProofs, expected.nodeProofs) ? undefined : "stale-node-proof";
}

function publicationFault(expected: ReceiptExpectation, records: unknown): Fault | undefined {
  if (!boundedList(records, journalOrder.length)) return journalFault("record-limit");
  let previousHash = "genesis";
  for (const [index, raw] of records.entries()) {
    if (
      !exactFields(raw, [
        "sequence",
        "type",
        "path",
        "run",
        "durable",
        "binding",
        "nodeProofs",
        "previousHash",
        "hash",
      ])
    )
      return journalFault("record-fields");
    const { sequence, type, path, run, durable, binding, nodeProofs } = raw;
    if (sequence !== index + 1) return journalFault("reordered-record");
    if (run !== expected.run) return journalFault("stale-run");
    const bindingFailure = bindingFault(expected, binding);
    if (bindingFailure !== undefined) return journalFault(bindingFailure);
    if (!isDeepStrictEqual(nodeProofs, expected.nodeProofs))
      return journalFault("stale-node-proof");
    if (type !== journalOrder[index]) {
      if (type === "version" && records.some((item) => isRecord(item) && item.type === "receipt"))
        return { phase: "dispatch", reason: "version-before-receipt" };
      return journalFault(`missing-record:${journalOrder[index]}`);
    }
    if (durable !== true) return journalFault(`record-not-durable:${journalOrder[index]}`);
    if (type === "version" && path !== "/version")
      return { phase: "dispatch", reason: "first-request-path" };
    if (type !== "version" && path !== "") return journalFault("unexpected-request-path");
    const digest = `sha256:${hash(JSON.stringify({ sequence, type, path, run, durable, binding, nodeProofs, previousHash }))}`;
    if (raw.previousHash !== previousHash || raw.hash !== digest)
      return journalFault("torn-record");
    previousHash = digest;
  }
  return records.length === journalOrder.length
    ? undefined
    : journalFault(`missing-record:${journalOrder[records.length]}`);
}

function manifestFault(
  expected: ReceiptExpectation,
  trace: Fields,
  ca: Buffer,
): string | undefined {
  if (trace.link !== false) return "link";
  if (!identityLabel(trace.seedBefore) || trace.seedBefore !== trace.seedAfter)
    return "seed-changed";
  const original = trace.originalIdentity;
  if (
    !exactFields(original, ["object", "hash"]) ||
    !identityLabel(original.object) ||
    original.hash !== expected.manifestHash ||
    !isDeepStrictEqual(original, trace.recheckedIdentity)
  )
    return "original-changed";
  const before = trace.manifestBefore;
  if (
    !exactFields(before, ["fixture", "kubernetes"]) ||
    before.fixture !== "synthetic" ||
    !exactFields(before.kubernetes, ["server", "certificateAuthoritySha256", "context"]) ||
    before.kubernetes.server !== expected.server ||
    before.kubernetes.context !== "admin" ||
    typeof before.kubernetes.certificateAuthoritySha256 !== "string" ||
    !/^[a-f0-9]{64}$/u.test(before.kubernetes.certificateAuthoritySha256) ||
    hash(JSON.stringify(before)) !== expected.manifestHash
  )
    return "original-changed";
  const fingerprint = hash(ca);
  if (fingerprint === before.kubernetes.certificateAuthoritySha256) return "unchanged-ca";
  return isDeepStrictEqual(trace.manifestAfter, {
    ...before,
    kubernetes: { ...before.kubernetes, certificateAuthoritySha256: fingerprint },
  })
    ? undefined
    : "extra-field-changed";
}

/**
 * Check invented journal records and publication ordering without file access.
 * The standalone record check accepts omitted write evidence. Scenario qualification requires it.
 */
export function verifyReceipts(
  expected: ReceiptExpectation,
  trace: unknown,
  writeEvidence?: unknown,
): ReceiptDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.server } as const;
  const refuse = (phase: string, reason: string): ReceiptDecision => ({
    ...scope,
    kind: "refused",
    phase,
    reason,
    dispatch: false,
  });
  if (
    !exactFields(trace, [
      "binding",
      "nodeProofs",
      "bootstrapCount",
      "bootstrapAuthenticated",
      "export",
      "records",
      "originalIdentity",
      "recheckedIdentity",
      "manifestBefore",
      "manifestAfter",
      "seedBefore",
      "seedAfter",
      "link",
    ])
  )
    return refuse("journal", "unknown-envelope-field");
  if (!boundedList(trace.nodeProofs, 4) || trace.nodeProofs.length !== 4)
    return refuse("proof", "missing-node-proof");
  if (
    !isDeepStrictEqual(trace.nodeProofs, expected.nodeProofs) ||
    !trace.nodeProofs.every(identityLabel) ||
    new Set(trace.nodeProofs).size !== 4
  )
    return refuse("proof", "stale-node-proof");
  const mismatch = bindingFault(expected, trace.binding);
  if (mismatch !== undefined) return refuse("journal", mismatch);
  if (trace.bootstrapCount !== 1) return refuse("bootstrap", "bootstrap-count");
  if (trace.bootstrapAuthenticated !== true)
    return refuse("bootstrap", "unauthenticated-bootstrap");
  const exported = trace.export;
  if (
    !exactFields(exported, [
      "source",
      "destinationAbsent",
      "private",
      "context",
      "server",
      "talosCa",
      "kubernetesCa",
    ])
  )
    return refuse("export", "export-fields");
  if (exported.source !== "talos") return refuse("export", "export:source");
  if (exported.context !== "admin") return refuse("export", "export:context");
  if (exported.server !== expected.server || expected.server !== "https://10.79.0.1:6443")
    return refuse("export", "wrong-server");
  if (exported.private !== true || exported.destinationAbsent !== true)
    return refuse("export", "public-destination");
  const ca = decodedCa(exported.kubernetesCa);
  const talosCa = decodedCa(exported.talosCa);
  if (ca === undefined || talosCa === undefined) return refuse("export", "invalid-ca");
  if (ca.equals(talosCa)) return refuse("export", "same-ca");
  const manifest = manifestFault(expected, trace, ca);
  if (manifest !== undefined) return refuse("journal", manifest);
  if (writeEvidence !== undefined) {
    if (
      !exactFields(writeEvidence, ["targetDirectory", "tempDirectory", "writeResult"]) ||
      !identityLabel(writeEvidence.targetDirectory) ||
      !identityLabel(writeEvidence.tempDirectory)
    )
      return refuse("journal", "write-evidence");
    if (writeEvidence.tempDirectory !== writeEvidence.targetDirectory)
      return refuse("journal", "temporary-directory-mismatch");
    if (writeEvidence.writeResult !== "ok")
      return refuse(
        "journal",
        writeEvidence.writeResult === "disk-full" ? "write-disk-full" : "write-failed",
      );
  }
  const publication = publicationFault(expected, trace.records);
  if (publication !== undefined) return refuse(publication.phase, publication.reason);
  return { ...scope, kind: "committed", phase: "dispatch", dispatch: true };
}

/** Independent pins for every synthetic module and expected watch identity. */
export interface ScenarioExpectation extends ReceiptExpectation {
  closure: ClosureExpectation;
  launch: LaunchExpectation;
  nodes: NodeExpectation[];
  socket: SocketExpectation;
  supervisor: SupervisorExpectation;
  expectedUid: string;
  evidencePhases: string[];
}
/** Independently supplied synthetic consume, handoff and durable-commit bindings. */
export interface ScenarioBindings {
  recoveryEvidence: {
    expectedProvider: string;
    providerState: string;
    expectedInterface: string;
    observedInterface: string;
    innerDestroy: string;
  };
  writeEvidence: { targetDirectory: string; tempDirectory: string; writeResult: string };
  closureReceipt: {
    run: string;
    target: string;
    ownerIncarnation: string;
    phase: "consume";
    snapshotId: string;
    snapshotRun: string;
    snapshotOwnerIncarnation: string;
  };
  launchReceipt: {
    run: string;
    target: string;
    ownerIncarnation: string;
    phase: "initial" | "successor";
    handoffRun: string;
    handoffOwnerIncarnation: string;
  };
  durableCommit: {
    run: string;
    target: string;
    caFingerprint: string;
    manifestDigest: string;
    receiptHash: string;
    publicationDigest: string;
    journalDigest: string;
  };
}
type CleanupOutcomes = {
  inner: "orderly" | "failed" | "ambiguous";
  outer: "complete" | "failed";
  outerReaped: boolean;
};
/** Synthetic evidence summary, including both independent cleanup results. */
export type ScenarioDecision =
  | { kind: "pending" }
  | {
      kind: "complete";
      synthetic: true;
      run: string;
      target: string;
      phase: "complete";
      innerCleanup: "orderly";
      outerCleanup: "complete";
    }
  | {
      kind: "incomplete";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      success: false;
      phase: string;
      cleanupOutcomes?: CleanupOutcomes;
    };
const scenarioFields = [
  "receipt",
  "closure",
  "launch",
  "nodes",
  "socket",
  "supervisor",
  "run",
  "lockHash",
  "eventCount",
  "events",
  "recordBytes",
  "totalEvidenceBytes",
  "streamBytes",
  "supervisorStreams",
  "journalBytes",
  "journal",
  "records",
  "talosVersion",
  "talos",
  "kubernetesVersion",
  "pods",
  "watchRecovered",
  "resumedUid",
  "expectedUid",
  "uidGuardedAbsence",
  "innerCleanup",
  "outerContained",
  "outerExited",
  "outerReaped",
  "outerCleanup",
  "forcedDisposal",
  "publication",
];
const talosCases = [
  "reads_and_streams_the_allowlisted_fixture",
  "reads_with_a_reader_identity_and_denies_a_credential_without_the_probe_roles",
  "fails_closed_on_targets_and_authority_that_do_not_match",
  "fails_over_to_a_reachable_allowlisted_endpoint",
];
const finalOrder = [
  "exclusive",
  "write",
  "sync",
  "reread",
  "non-overwriting-rename",
  "directory-sync",
  "final-readback",
  "receipt",
];
const recordFields = [
  "phase",
  "run",
  "sanitized",
  "source",
  "base",
  "lockHash",
  "manifestHash",
  "message",
];
const evidenceBindings = ["source", "base", "lockHash", "manifestHash"] as const;
const privateKey = /-----BEGIN [A-Z ]*PRIVATE KEY-----/u;
const privateIdentifier = /\b(?:pid|uid|inode|cookie)\s+\d+\b/u;

function evidenceFault(expected: ScenarioExpectation, trace: Fields): string | undefined {
  if (trace.lockHash !== expected.lockHash) return "mismatched-hash";
  if (!boundedList(trace.events, 1024)) return "event-limit";
  if (trace.eventCount !== trace.events.length || !trace.events.every(identityLabel))
    return "event-count";
  if (!boundedList(trace.supervisorStreams, 2) || trace.supervisorStreams.length !== 2)
    return "stream-size";
  const streamLengths: number[] = [];
  for (const stream of trace.supervisorStreams) {
    if (!(stream instanceof Uint8Array) || stream.byteLength > 65_536) return "stream-size";
    streamLengths.push(stream.byteLength);
  }
  if (!(trace.journal instanceof Uint8Array) || trace.journal.byteLength > 262_144)
    return "journal-size";
  if (
    trace.journalBytes !== trace.journal.byteLength ||
    !isDeepStrictEqual(trace.streamBytes, streamLengths)
  )
    return "evidence-count";
  if (!boundedList(trace.records, 64)) return "evidence-size";
  const seen = new Set<string>();
  const sizes: number[] = [];
  let allowedMessages = true;
  for (const record of trace.records) {
    if (!exactFields(record, recordFields)) return "unexpected-evidence-field";
    if (typeof record.message !== "string" || record.message.length > 4096) return "record-size";
    if (record.run !== expected.run) return "evidence-binding:run";
    for (const field of evidenceBindings) {
      if (record[field] !== expected[field]) return `evidence-binding:${field}`;
    }
    if (typeof record.phase !== "string" || !expected.evidencePhases.includes(record.phase))
      return "unknown-phase-record";
    if (seen.has(record.phase)) return "duplicate-phase-record";
    seen.add(record.phase);
    const size = Buffer.byteLength(JSON.stringify(record));
    if (size > 4096) return "record-size";
    sizes.push(size);
    if (privateKey.test(record.message)) return "sensitive-content";
    if (privateIdentifier.test(record.message)) return "identifier-in-public-summary";
    if (record.sanitized !== true) return "unsanitized-output";
    allowedMessages &&= record.message === `synthetic ${record.phase}`;
  }
  if (seen.size !== expected.evidencePhases.length) return "missing-phase-record";
  if (!isDeepStrictEqual([...seen], expected.evidencePhases)) return "phase-record-order";
  const total = sizes.reduce((sum, size) => sum + size, 0);
  if (total > 65_536) return "evidence-size";
  if (!allowedMessages) return "unsanitized-output";
  if (trace.totalEvidenceBytes !== total || !isDeepStrictEqual(trace.recordBytes, sizes))
    return "evidence-count";
  return undefined;
}

function nodeProofs(expected: ScenarioExpectation, nodes: unknown): string[] | Fault {
  const fail = (reason: string): Fault => ({ phase: "node", reason });
  if (!boundedList(nodes, 4) || nodes.length !== 4 || expected.nodes.length !== 4)
    return fail("missing-worker-proof");
  const addresses = new Set<unknown>();
  const macs = new Set<unknown>();
  const proofs: string[] = [];
  for (const [index, input] of nodes.entries()) {
    const pin = expected.nodes[index];
    if (
      pin === undefined ||
      pin.run !== expected.run ||
      !exactFields(input, ["expected", "trace"]) ||
      !isDeepStrictEqual(input.expected, pin)
    )
      return fail("node-expectation");
    if (!isRecord(input.trace) || !isRecord(input.trace.identity)) return fail("node-identity");
    const { address, mac } = input.trace.identity;
    if (addresses.has(address)) return fail("duplicate-node-address");
    if (macs.has(mac)) return fail("duplicate-node-mac");
    addresses.add(address);
    macs.add(mac);
  }
  for (const [index, input] of nodes.entries()) {
    const pin = expected.nodes[index];
    if (pin === undefined || !isRecord(input) || !isRecord(input.trace))
      return fail("node-identity");
    const result = advanceNode(pin, input.trace);
    if (result.kind === "refused")
      return fail(
        result.reason === "stale-boot-proof"
          ? "stale-node-receipt"
          : result.failurePhase === "identity"
            ? "changed-node-identity-across-ownership"
            : `node:${result.reason}`,
      );
    if (result.kind !== "admit" || !boundedList(input.trace.events, 32))
      return fail("node-incomplete");
    const last = input.trace.events.at(-1);
    if (!isRecord(last) || !identityLabel(last.boot)) return fail("node-proof-boot-mismatch");
    proofs.push(`${pin.node}:${last.boot}`);
  }
  return proofs;
}

function podFault(pods: unknown): string | undefined {
  if (!boundedList(pods, 201) || pods.length !== 201) return "missing-pod";
  const uids = new Set<string>();
  const names = new Set<string>();
  for (const pod of pods) {
    if (
      !exactFields(pod, ["name", "uid", "complete"]) ||
      !identityLabel(pod.uid) ||
      !identityLabel(pod.name) ||
      pod.complete !== true
    )
      return "incomplete-pod";
    if (uids.has(pod.uid)) return "duplicate-uid";
    if (names.has(pod.name)) return "duplicate-pod";
    uids.add(pod.uid);
    names.add(pod.name);
  }
  return undefined;
}

function durableCommitFault(
  expected: ScenarioExpectation,
  trace: Fields,
  binding: unknown,
): Fault | undefined {
  const fail = (phase: string, reason: string): Fault => ({ phase, reason });
  if (!isRecord(binding)) return fail("publication", "commit-missing");
  if (
    !exactFields(binding, [
      "run",
      "target",
      "caFingerprint",
      "manifestDigest",
      "receiptHash",
      "publicationDigest",
      "journalDigest",
    ])
  )
    return fail("publication", "commit-fields");
  const { journalDigest, ...committed } = binding;
  if (committed.run !== expected.run || committed.target !== expected.server)
    return fail("publication", "commit-identity");

  const journal = trace.journal;
  if (!(journal instanceof Uint8Array) || journal.byteLength === 0)
    return fail("evidence", "journal-content");
  // Hash and parse the same snapshot of the bounded input bytes.
  const bytes = Buffer.from(journal);
  if (`sha256:${hash(bytes)}` !== journalDigest) return fail("evidence", "journal-content");
  let parsed: unknown;
  try {
    parsed = JSON.parse(new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes));
  } catch {
    return fail("evidence", "journal-content");
  }
  if (!exactFields(parsed, ["records", "committed"])) return fail("evidence", "journal-content");
  if (!isDeepStrictEqual(parsed.committed, committed))
    return fail("evidence", "journal-commit-mismatch");

  const receipt = trace.receipt;
  if (
    !isRecord(receipt) ||
    !boundedList(receipt.records, journalOrder.length) ||
    !isDeepStrictEqual(parsed.records, receipt.records)
  )
    return fail("evidence", "journal-records-mismatch");
  const record = receipt.records.find((entry) => isRecord(entry) && entry.type === "receipt");
  const ca = isRecord(receipt.export) ? decodedCa(receipt.export.kubernetesCa) : undefined;
  if (ca === undefined || hash(ca) !== committed.caFingerprint)
    return fail("receipt", "committed-ca-mismatch");
  if (`sha256:${hash(JSON.stringify(receipt.manifestAfter))}` !== committed.manifestDigest)
    return fail("receipt", "committed-manifest-mismatch");
  if (!isRecord(record) || record.hash !== committed.receiptHash)
    return fail("receipt", "receipt-hash-mismatch");
  if (`sha256:${hash(JSON.stringify(trace.publication))}` !== committed.publicationDigest)
    return fail("publication", "publication-binding");
  return undefined;
}

/** Validate an invented trace using separate pins and independently supplied receipts. */
export function verifyScenario(
  expected: ScenarioExpectation,
  trace: unknown,
  bindings: unknown,
): ScenarioDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.server } as const;
  const fail = (
    phase: string,
    reason: string,
    cleanupOutcomes?: CleanupOutcomes,
  ): ScenarioDecision => ({
    ...scope,
    kind: "incomplete",
    phase,
    reason,
    success: false,
    ...(cleanupOutcomes === undefined ? {} : { cleanupOutcomes }),
  });
  if (!exactFields(trace, scenarioFields)) return fail("evidence", "unknown-envelope-field");
  if (trace.run !== expected.run) return fail("identity", "run-mismatch");

  const evidence = evidenceFault(expected, trace);
  if (evidence !== undefined) return fail("evidence", evidence);
  if (
    !exactFields(bindings, [
      "closureReceipt",
      "launchReceipt",
      "durableCommit",
      "recoveryEvidence",
      "writeEvidence",
    ])
  )
    return fail("evidence", "bindings-fields");
  const inputs = bindings;
  const closure = expected.closure;
  if (
    !exactFields(trace.closure, ["expected", "observed"]) ||
    !isDeepStrictEqual(trace.closure.expected, closure) ||
    closure.run !== expected.run
  )
    return fail("closure", "closure-expectation");
  const closureDecision = verifyClosure(closure, trace.closure.observed, inputs.closureReceipt);
  if (closureDecision.kind !== "verified")
    return fail(
      "closure",
      closureDecision.kind === "pending"
        ? "closure-incomplete"
        : closureDecision.reason === "missing-object"
          ? "missing-image-content"
          : `closure:${closureDecision.reason}`,
    );
  const launch = expected.launch;
  if (
    !exactFields(trace.launch, ["expected", "observed"]) ||
    !isDeepStrictEqual(trace.launch.expected, launch) ||
    launch.run !== expected.run
  )
    return fail("firmware", "firmware-expectation");
  const launchDecision = checkLaunch(launch, trace.launch.observed, inputs.launchReceipt);
  if (launchDecision.kind !== "admit")
    return fail(
      "firmware",
      launchDecision.kind === "pending"
        ? "firmware-incomplete"
        : launchDecision.reason === "substituted-donor"
          ? "changed-firmware-donor"
          : `firmware:${launchDecision.reason}`,
    );
  const proofs = nodeProofs(expected, trace.nodes);
  if (!Array.isArray(proofs)) return fail(proofs.phase, proofs.reason);
  if (!isDeepStrictEqual(proofs, expected.nodeProofs))
    return fail("proof", "node-proof-boot-mismatch");
  const receipt = verifyReceipts(expected, trace.receipt, inputs.writeEvidence ?? null);
  if (receipt.kind !== "committed")
    return fail(
      "receipt",
      receipt.kind === "pending"
        ? "receipt-incomplete"
        : receipt.reason === "missing-record:receipt"
          ? "missing-ca-receipt"
          : `receipt:${receipt.reason}`,
    );
  if (
    !exactFields(trace.socket, ["expected", "trace"]) ||
    !isDeepStrictEqual(trace.socket.expected, expected.socket) ||
    expected.socket.run !== expected.run
  )
    return fail("socket", "socket-expectation");
  const socket = advanceSocket(expected.socket, trace.socket.trace);
  if (socket.kind !== "acknowledged")
    return fail(
      "socket",
      socket.kind === "pending"
        ? "socket-incomplete"
        : socket.reason === "replaced-cookie"
          ? "socket-replacement"
          : `socket:${socket.reason}`,
    );
  if (
    !exactFields(trace.supervisor, ["expected", "trace"]) ||
    !isDeepStrictEqual(trace.supervisor.expected, expected.supervisor) ||
    expected.supervisor.run !== expected.run
  )
    return fail("supervisor", "supervisor-expectation");
  const supervisor = advanceSupervisor(
    expected.supervisor,
    trace.supervisor.trace,
    inputs.recoveryEvidence ?? null,
  );
  const recovery = supervisor.kind === "refused" ? supervisor.recoveryOutcomes : undefined;
  const outerReaped =
    trace.outerExited === true &&
    trace.outerReaped === true &&
    (supervisor.kind === "complete" || recovery?.outerReaped === true);
  const exitProved = trace.outerContained === true && outerReaped;
  const outerComplete =
    exitProved &&
    trace.outerCleanup === "complete" &&
    (supervisor.kind === "complete" || recovery?.outerCleanup === "complete");
  const innerProved = supervisor.kind === "complete" || recovery?.innerCleanup === "orderly";
  const innerFailed = trace.innerCleanup === "failed" || recovery?.innerCleanup === "failed";
  const outcomes: CleanupOutcomes = {
    inner: innerFailed
      ? "failed"
      : innerProved && trace.innerCleanup === "orderly"
        ? "orderly"
        : "ambiguous",
    outer: outerComplete ? "complete" : "failed",
    outerReaped,
  };
  if (supervisor.kind !== "complete")
    return fail(
      "supervisor",
      supervisor.kind === "pending"
        ? "supervisor-incomplete"
        : supervisor.reason === "ownership-ambiguous"
          ? "ambiguous-process-ownership"
          : `supervisor:${supervisor.reason}`,
      recovery === undefined ? undefined : outcomes,
    );

  if (trace.talosVersion !== "v1.14.9") return fail("talos", "wrong-talos-version");
  if (!isDeepStrictEqual(trace.talos, talosCases)) return fail("talos", "missing-talos-outcome");
  if (trace.kubernetesVersion !== "v1.36.8") return fail("kubernetes", "wrong-kubernetes-version");
  const pods = podFault(trace.pods);
  if (pods !== undefined) return fail("kubernetes", pods);
  if (trace.watchRecovered !== true) return fail("watch", "watch-not-recovered");
  if (trace.expectedUid !== expected.expectedUid || trace.resumedUid !== expected.expectedUid)
    return fail("watch", "watch-identity");
  if (trace.uidGuardedAbsence !== true) return fail("kubernetes", "missing-uid-guarded-absence");
  if (trace.forcedDisposal !== false || supervisor.forcedDisposal)
    return fail("cleanup", "forced-disposal", outcomes);
  if (outcomes.inner !== "orderly") return fail("cleanup", "inner-cleanup-failed", outcomes);
  if (!exitProved) return fail("cleanup", "outer-not-reaped", outcomes);
  if (outcomes.outer === "failed") return fail("cleanup", "outer-cleanup-failed", outcomes);
  const publication = trace.publication;
  if (!boundedList(publication, finalOrder.length)) return fail("publication", "publication-order");
  const missing = finalOrder.find((step) => !publication.includes(step));
  if (missing !== undefined) return fail("publication", `publication-missing:${missing}`);
  if (publication.indexOf("directory-sync") > publication.indexOf("receipt"))
    return fail("publication", "directory-sync-after-receipt");
  if (!isDeepStrictEqual(publication, finalOrder)) return fail("publication", "publication-order");
  const commit = durableCommitFault(expected, trace, inputs.durableCommit);
  if (commit !== undefined) return fail(commit.phase, commit.reason);
  return {
    ...scope,
    kind: "complete",
    phase: "complete",
    innerCleanup: "orderly",
    outerCleanup: "complete",
  };
}
