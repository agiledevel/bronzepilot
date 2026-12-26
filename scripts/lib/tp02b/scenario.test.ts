import { describe, expect, it } from "vitest";
import { verifyReceipts, verifyScenario } from "./receipts";
import { verifyClosure } from "./oci";
import { checkLaunch } from "./firmware";
import { hashSyntheticJournal, syntheticDigest, syntheticScenario } from "./synthetic";

function updateEvidenceCounters(trace: ReturnType<typeof syntheticScenario>["trace"]): void {
  trace.recordBytes = trace.records.map(
    (record) => new TextEncoder().encode(JSON.stringify(record)).length,
  );
  trace.totalEvidenceBytes = trace.recordBytes.reduce((sum, size) => sum + size, 0);
}

/** Keeps a deliberately changed synthetic receipt/publication internally coherent. */
function synchronizeJournal(
  fixture: ReturnType<typeof syntheticScenario>,
  publicationChanged = false,
): void {
  const { trace, bindings } = fixture;
  const commit = bindings.durableCommit;
  const receipt = trace.receipt.records.find((record) => record.type === "receipt");
  if (receipt) commit.receiptHash = receipt.hash;
  if (publicationChanged)
    commit.publicationDigest = syntheticDigest(
      new TextEncoder().encode(JSON.stringify(trace.publication)),
    );
  const committed = {
    run: commit.run,
    target: commit.target,
    caFingerprint: commit.caFingerprint,
    manifestDigest: commit.manifestDigest,
    receiptHash: commit.receiptHash,
    publicationDigest: commit.publicationDigest,
  };
  trace.journal = new TextEncoder().encode(
    JSON.stringify({ records: trace.receipt.records, committed }),
  );
  trace.journalBytes = trace.journal.length;
  commit.journalDigest = syntheticDigest(trace.journal);
}

describe("D8 integrated synthetic outcome", () => {
  it("reports only synthetic success after complete evidence and both cleanup results", () => {
    const { expected, trace, bindings } = syntheticScenario();
    expect(verifyScenario(expected, trace, bindings)).toEqual({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "complete",
      innerCleanup: "orderly",
      outerCleanup: "complete",
    });
  });
  const faults: [string, (fixture: ReturnType<typeof syntheticScenario>) => void][] = [
    [
      "duplicate node address",
      ({ trace }) => {
        const first = trace.nodes[0];
        const next = trace.nodes[1];
        if (first && next) next.trace.identity.address = first.trace.identity.address;
      },
    ],
    [
      "missing worker proof",
      ({ trace }) => {
        trace.nodes.pop();
      },
    ],
    [
      "duplicate node MAC",
      ({ trace }) => {
        const first = trace.nodes[0];
        const next = trace.nodes[1];
        if (first && next) next.trace.identity.mac = first.trace.identity.mac;
      },
    ],
    [
      "changed node identity across ownership",
      ({ trace }) => {
        const node = trace.nodes[0];
        if (!node) throw new Error("synthetic cp1 invariant");
        node.trace.identity.launcher = "different-launcher";
      },
    ],
    [
      "stale node receipt",
      ({ trace }) => {
        const node = trace.nodes[0];
        if (!node) throw new Error("synthetic cp1 invariant");
        const event = node.trace.events[10];
        if (event) event.boot = node.expected.boot;
      },
    ],
    [
      "changed firmware donor",
      ({ trace }) => {
        const probe = trace.launch.observed.code[0];
        if (probe?.member) probe.member.sha256 = "f".repeat(64);
      },
    ],
    [
      "missing image content",
      ({ trace }) => {
        trace.closure.observed.objects.pop();
      },
    ],
    [
      "socket replacement",
      ({ trace }) => {
        const socket = trace.socket.trace.rechecked[0];
        if (socket) socket.cookie = [1, 2];
      },
    ],
    [
      "ambiguous process ownership",
      ({ trace }) => {
        const event = trace.supervisor.trace.events[10];
        if (event) event.process = "reused";
      },
    ],
    [
      "raw private key in evidence",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) record.message = "-----BEGIN PRIVATE KEY-----";
        updateEvidenceCounters(trace);
      },
    ],
    [
      "identifier in public summary",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) record.message = "pid 12345";
        updateEvidenceCounters(trace);
      },
    ],
    [
      "unexpected evidence field",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) Object.assign(record, { unexpected: true });
      },
    ],
    [
      "unknown envelope field",
      ({ trace }) => {
        Object.assign(trace, { unexpected: true });
      },
    ],
    [
      "mismatched run",
      ({ trace }) => {
        trace.run = "other";
      },
    ],
    [
      "mismatched hash",
      ({ trace }) => {
        trace.lockHash = "e".repeat(64);
      },
    ],
    [
      "too many events",
      ({ trace }) => {
        trace.events = Array.from({ length: 1025 }, (_, index) => `event-${index}`);
        trace.eventCount = trace.events.length;
      },
    ],
    [
      "oversized phase record",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) record.message = "x".repeat(4097);
        updateEvidenceCounters(trace);
      },
    ],
    [
      "oversized evidence",
      ({ trace }) => {
        for (const record of trace.records) record.message = "x".repeat(3700);
        updateEvidenceCounters(trace);
      },
    ],
    [
      "oversized stream",
      ({ trace }) => {
        trace.supervisorStreams[0] = new Uint8Array(65537);
        trace.streamBytes[0] = 65537;
      },
    ],
    [
      "oversized journal",
      ({ trace }) => {
        trace.journal = new Uint8Array(262145);
        trace.journalBytes = trace.journal.length;
      },
    ],
    [
      "unsanitized output",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) record.sanitized = false;
        updateEvidenceCounters(trace);
      },
    ],
    [
      "wrong Talos version",
      ({ trace }) => {
        trace.talosVersion = "v0";
      },
    ],
    [
      "missing Talos outcome",
      ({ trace }) => {
        trace.talos.pop();
      },
    ],
    [
      "wrong Kubernetes version",
      ({ trace }) => {
        trace.kubernetesVersion = "v0";
      },
    ],
    [
      "missing pod",
      ({ trace }) => {
        trace.pods.pop();
      },
    ],
    [
      "duplicate UID",
      ({ trace }) => {
        const first = trace.pods[0];
        const next = trace.pods[1];
        if (first && next) next.uid = first.uid;
      },
    ],
    [
      "incomplete pod",
      ({ trace }) => {
        const pod = trace.pods[0];
        if (pod) pod.complete = false;
      },
    ],
    [
      "watch not recovered",
      ({ trace }) => {
        trace.watchRecovered = false;
      },
    ],
    [
      "wrong resumed UID",
      ({ trace }) => {
        trace.resumedUid = "other";
      },
    ],
    [
      "missing UID-guarded absence",
      ({ trace }) => {
        trace.uidGuardedAbsence = false;
      },
    ],
    [
      "inner cleanup failed",
      ({ trace }) => {
        trace.innerCleanup = "failed";
      },
    ],
    [
      "outer not reaped",
      ({ trace }) => {
        trace.outerReaped = false;
      },
    ],
    [
      "outer cleanup failed",
      ({ trace }) => {
        trace.outerCleanup = "failed";
      },
    ],
    [
      "forced disposal",
      ({ trace }) => {
        trace.forcedDisposal = true;
      },
    ],
    [
      "lost final receipt",
      ({ trace }) => {
        trace.publication.pop();
      },
    ],
    [
      "missing CA receipt",
      ({ trace }) => {
        trace.receipt.records.splice(7, 1);
        trace.receipt.records.forEach((record, index) => {
          record.sequence = index + 1;
        });
        hashSyntheticJournal(trace.receipt.records);
      },
    ],
  ];
  it.each(faults)("marks %s incomplete", (_name, mutate) => {
    const fixture = syntheticScenario();
    mutate(fixture);
    if (_name === "missing CA receipt") synchronizeJournal(fixture);
    if (_name === "lost final receipt") synchronizeJournal(fixture, true);
    const { expected } = fixture;
    const overrides: Record<string, string> = {
      "mismatched run": "run-mismatch",
      "lost final receipt": "publication-missing:receipt",
      "raw private key in evidence": "sensitive-content",
      "oversized phase record": "record-size",
      "oversized evidence": "evidence-size",
      "oversized stream": "stream-size",
      "oversized journal": "journal-size",
      "too many events": "event-limit",
      "wrong resumed UID": "watch-identity",
    };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const phase =
      _name === "mismatched run"
        ? "identity"
        : _name === "lost final receipt"
          ? "publication"
          : _name === "wrong resumed UID" || _name === "watch not recovered"
            ? "watch"
            : _name === "missing CA receipt"
              ? "receipt"
              : /node|worker|boot/.test(_name)
                ? "node"
                : /firmware/.test(_name)
                  ? "firmware"
                  : /image/.test(_name)
                    ? "closure"
                    : /socket/.test(_name)
                      ? "socket"
                      : /process/.test(_name)
                        ? "supervisor"
                        : /pod|Kubernetes|UID|watch/.test(_name)
                          ? "kubernetes"
                          : /Talos/.test(_name)
                            ? "talos"
                            : /cleanup|disposal|reaped/.test(_name)
                              ? "cleanup"
                              : "evidence";
    expect(verifyScenario(fixture.expected, fixture.trace, fixture.bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase,
      reason,
      success: false,
    });
  });
});

it("reports the first incomplete outcome with run and fixture server", () => {
  const { expected, trace, bindings } = syntheticScenario();
  trace.run = "other";
  trace.publication.pop();
  expect(verifyScenario(expected, trace, bindings)).toMatchObject({
    kind: "incomplete",
    run: expected.run,
    target: expected.server,
    phase: "identity",
    reason: "run-mismatch",
    success: false,
  });
});

describe("D8 publication barriers", () => {
  it.each([0, 1, 2, 3, 4, 5, 6, 7])(
    "cannot complete when publication step %i is absent",
    (index) => {
      const fixture = syntheticScenario();
      const { expected, trace, bindings } = fixture;
      const missing = trace.publication[index];
      if (!missing) throw new Error("synthetic publication invariant");
      trace.publication.splice(index, 1);
      synchronizeJournal(fixture, true);
      expect(verifyScenario(expected, trace, bindings)).toMatchObject({
        kind: "incomplete",
        run: expected.run,
        target: expected.server,
        phase: "publication",
        reason: `publication-missing:${missing}`,
        success: false,
      });
    },
  );
  it("does not report success when directory sync follows the final receipt", () => {
    const fixture = syntheticScenario();
    const { expected, trace, bindings } = fixture;
    trace.publication = [
      "exclusive",
      "write",
      "sync",
      "reread",
      "non-overwriting-rename",
      "final-readback",
      "receipt",
      "directory-sync",
    ];
    synchronizeJournal(fixture, true);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      run: expected.run,
      target: expected.server,
      phase: "publication",
      reason: "directory-sync-after-receipt",
      success: false,
    });
  });
});

describe("D8 independently pinned integrated evidence", () => {
  it("rejects coordinated replacement of embedded and observed firmware pins", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.launch.expected.codeSha256 = "f".repeat(64);
    const donor = trace.launch.observed.code[0];
    const code = trace.launch.observed.stores[0];
    if (!donor?.member || !code) throw new Error("synthetic firmware invariant");
    donor.member.sha256 = trace.launch.expected.codeSha256;
    code.sha256 = trace.launch.expected.codeSha256;
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "firmware",
      run: expected.run,
      target: expected.server,
      reason: "firmware-expectation",
      success: false,
    });
  });
  it("rejects a replaced expected and observed watch UID", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.expectedUid = "replacement";
    trace.resumedUid = "replacement";
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "watch",
      run: expected.run,
      target: expected.server,
      reason: "watch-identity",
      success: false,
    });
  });
  it("counts actual serialized evidence bytes rather than supplied counters", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const record = trace.records[0];
    if (!record) throw new Error("synthetic evidence invariant");
    record.message = "x".repeat(4097);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "evidence",
      run: expected.run,
      target: expected.server,
      reason: "record-size",
      success: false,
    });
  });
  it("counts actual events rather than the declared event count", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.events = Array.from({ length: 1025 }, (_, index) => `event-${index}`);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "evidence",
      run: expected.run,
      target: expected.server,
      reason: "event-limit",
      success: false,
    });
  });
});

it("counts the actual supervisor stream even when the counter understates it", () => {
  const { expected, trace, bindings } = syntheticScenario();
  trace.supervisorStreams[0] = new Uint8Array(65537);
  expect(verifyScenario(expected, trace, bindings)).toMatchObject({
    kind: "incomplete",
    phase: "evidence",
    run: expected.run,
    target: expected.server,
    reason: "stream-size",
    success: false,
  });
});

describe("D8 actual serialized evidence limits", () => {
  it("rejects more than 64 KiB of real serialized records with consistent counters", () => {
    const { expected, trace, bindings } = syntheticScenario();
    for (const record of trace.records) record.message = "x".repeat(3700);
    trace.recordBytes = trace.records.map(
      (record) => new TextEncoder().encode(JSON.stringify(record)).length,
    );
    trace.totalEvidenceBytes = trace.recordBytes.reduce((sum, size) => sum + size, 0);
    expect(trace.recordBytes.every((size) => size <= 4096)).toBe(true);
    expect(trace.totalEvidenceBytes).toBeGreaterThan(65536);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "evidence",
      run: expected.run,
      target: expected.server,
      reason: "evidence-size",
      success: false,
    });
  });
  it("rejects an oversized actual journal despite a small declared counter", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.journal = new Uint8Array(262145);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "evidence",
      run: expected.run,
      target: expected.server,
      reason: "journal-size",
      success: false,
    });
  });
  it("rejects sensitive material inside an otherwise valid evidence field", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const record = trace.records[0];
    if (!record) throw new Error("synthetic evidence invariant");
    record.message = "-----BEGIN PRIVATE KEY-----";
    trace.recordBytes = trace.records.map(
      (item) => new TextEncoder().encode(JSON.stringify(item)).length,
    );
    trace.totalEvidenceBytes = trace.recordBytes.reduce((sum, size) => sum + size, 0);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      phase: "evidence",
      run: expected.run,
      target: expected.server,
      reason: "sensitive-content",
      success: false,
    });
  });
});

describe("D8 independently bound embedded module expectations", () => {
  it("rejects coordinated replacement of closure reference metadata", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const embedded = trace.closure.expected.roots[0];
    const observed = trace.closure.observed.roots[0];
    const query = trace.closure.expected.queries[0];
    if (!embedded || !observed || !query) throw new Error("synthetic closure invariant");
    embedded.tag = "replacement";
    observed.tag = "replacement";
    query.reference = "replacement";
    trace.closure.expected.expandedReferences[0] = `${embedded.repository}:replacement`;
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "closure",
      reason: "closure-expectation",
      success: false,
    });
  });
  it("rejects coordinated replacement of node launcher identity", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const node = trace.nodes[0];
    if (!node) throw new Error("synthetic cp1 invariant");
    node.expected.launcher = "replacement";
    node.trace.identity.launcher = "replacement";
    const rebind = node.trace.events[9];
    if (!rebind) throw new Error("synthetic rebind invariant");
    rebind.launcher = "replacement";
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "node",
      reason: "node-expectation",
      success: false,
    });
  });
  it("rejects coordinated replacement of socket harness identity", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.socket.expected.harness = "replacement";
    trace.socket.trace.harness = "replacement";
    for (const collection of [
      trace.socket.trace.inspected,
      trace.socket.trace.rechecked,
      trace.socket.trace.receipt.identities,
      trace.socket.trace.acknowledgementDetails,
    ])
      for (const socket of collection) socket.owner = "replacement";
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "socket",
      reason: "socket-expectation",
      success: false,
    });
  });
  it("rejects coordinated replacement of supervisor process identity", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.supervisor.expected.process = "replacement";
    for (const index of [3, 10]) {
      const event = trace.supervisor.trace.events[index];
      if (!event) throw new Error("synthetic process invariant");
      event.process = "replacement";
    }
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "supervisor",
      reason: "supervisor-expectation",
      success: false,
    });
  });
  it("propagates an independently supplied OCI blob-size refusal without reading blob bytes", async () => {
    const { syntheticDeclaredBlob } = await import("./synthetic");
    const { expected, trace, bindings } = syntheticScenario();
    const closure = syntheticDeclaredBlob(512 * 1024 * 1024 + 1);
    expected.closure = structuredClone(closure.expected);
    trace.closure = { expected: structuredClone(closure.expected), observed: closure.observed };
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "closure",
      reason: "closure:blob-size",
      success: false,
    });
    expect(closure.blobReads()).toBe(0);
  });
});

describe("D8 per-record evidence binding", () => {
  it.each(["source", "base", "lockHash", "manifestHash"] as const)(
    "rejects one mismatched record %s while counters remain exact",
    (field) => {
      const { expected, trace, bindings } = syntheticScenario();
      const record = trace.records[0];
      if (!record) throw new Error("synthetic evidence invariant");
      record[field] = "f".repeat(record[field].length);
      updateEvidenceCounters(trace);
      expect(verifyScenario(expected, trace, bindings)).toMatchObject({
        kind: "incomplete",
        synthetic: true,
        run: expected.run,
        target: expected.server,
        phase: "evidence",
        reason: `evidence-binding:${field}`,
        success: false,
      });
    },
  );
  it.each(["missing", "duplicate"] as const)(
    "rejects a %s phase record with accurate counters",
    (fault) => {
      const { expected, trace, bindings } = syntheticScenario();
      const record = trace.records[0];
      if (!record) throw new Error("synthetic evidence invariant");
      if (fault === "missing") trace.records.shift();
      else trace.records.push(structuredClone(record));
      updateEvidenceCounters(trace);
      expect(verifyScenario(expected, trace, bindings)).toMatchObject({
        kind: "incomplete",
        synthetic: true,
        run: expected.run,
        target: expected.server,
        phase: "evidence",
        reason: `${fault}-phase-record`,
        success: false,
      });
    },
  );
});

it.each([0, 1, 2, 3])(
  "refuses a durable receipt bound to a different post-reboot incarnation for node %i",
  (index) => {
    const fixture = syntheticScenario();
    const { expected, trace, bindings } = fixture;
    const node = trace.nodes[index];
    if (!node) throw new Error("synthetic node invariant");
    const replacementProof = `${node.expected.node}:boot-2-other`;
    expected.nodeProofs[index] = replacementProof;
    trace.receipt.nodeProofs[index] = replacementProof;
    trace.receipt.binding.nodeProofs[index] = replacementProof;
    for (const record of trace.receipt.records) {
      record.nodeProofs[index] = replacementProof;
      record.binding.nodeProofs[index] = replacementProof;
    }
    hashSyntheticJournal(trace.receipt.records);
    synchronizeJournal(fixture);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "proof",
      reason: "node-proof-boot-mismatch",
      success: false,
    });
  },
);

describe("D8 independently supplied ownership and durable commit", () => {
  it("accepts separately supplied current receipts and a coherent committed journal", () => {
    const { expected, trace, bindings } = syntheticScenario();
    expect(bindings.closureReceipt.ownerIncarnation).toBe(expected.closure.currentOwnerIncarnation);
    expect(bindings.launchReceipt.ownerIncarnation).toBe(expected.launch.currentOwnerIncarnation);
    expect(bindings.durableCommit.caFingerprint).toBe(
      trace.receipt.manifestAfter.kubernetes.certificateAuthoritySha256,
    );
    expect(bindings.durableCommit.journalDigest).toBe(syntheticDigest(trace.journal));
    expect(verifyScenario(expected, trace, bindings)).toEqual({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "complete",
      innerCleanup: "orderly",
      outerCleanup: "complete",
    });
  });
  it("refuses an advanced closure owner without a new consume receipt", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const originalObserved = structuredClone(trace.closure.observed);
    const receipt = structuredClone(bindings.closureReceipt);
    expected.closure.currentOwnerIncarnation = "owner-b:2";
    expected.closure.snapshotOwnerIncarnation = "owner-b:2";
    trace.closure.expected.currentOwnerIncarnation = "owner-b:2";
    trace.closure.expected.snapshotOwnerIncarnation = "owner-b:2";
    expect(trace.closure.observed).toEqual(originalObserved);
    expect(bindings.closureReceipt).toEqual(receipt);
    expect(
      verifyClosure(expected.closure, trace.closure.observed, bindings.closureReceipt),
    ).toMatchObject({ kind: "refused", reason: "ownership-owner", served: [] });
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "closure",
      reason: "closure:ownership-owner",
      success: false,
    });
  });
  it("refuses an advanced launch owner without a new handoff receipt", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const originalObserved = structuredClone(trace.launch.observed);
    const receipt = structuredClone(bindings.launchReceipt);
    expected.launch.currentOwnerIncarnation = "owner-b:2";
    expected.launch.handoffOwnerIncarnation = "owner-b:2";
    trace.launch.expected.currentOwnerIncarnation = "owner-b:2";
    trace.launch.expected.handoffOwnerIncarnation = "owner-b:2";
    expect(trace.launch.observed).toEqual(originalObserved);
    expect(bindings.launchReceipt).toEqual(receipt);
    expect(
      checkLaunch(expected.launch, trace.launch.observed, bindings.launchReceipt),
    ).toMatchObject({ kind: "refused", reason: "ownership-owner", next: "stopped" });
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "firmware",
      reason: "firmware:ownership-owner",
      success: false,
    });
  });
  it.each(["closure", "launch"] as const)(
    "refuses a missing separately supplied %s receipt",
    (scope) => {
      const { expected, trace, bindings } = syntheticScenario();
      const missing =
        scope === "closure"
          ? { ...bindings, closureReceipt: undefined }
          : { ...bindings, launchReceipt: undefined };
      expect(verifyScenario(expected, trace, missing)).toMatchObject({
        kind: "incomplete",
        synthetic: true,
        run: expected.run,
        target: expected.server,
        phase: scope === "closure" ? "closure" : "firmware",
        reason: scope === "closure" ? "closure:ownership-missing" : "firmware:ownership-missing",
        success: false,
      });
    },
  );
  it("refuses a missing separately supplied durable commit", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const missing = { ...bindings, durableCommit: undefined };
    expect(verifyScenario(expected, trace, missing)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "publication",
      reason: "commit-missing",
      success: false,
    });
  });
  it("refuses an empty journal even when its byte count is also zero", () => {
    const { expected, trace, bindings } = syntheticScenario();
    expect(trace.receipt.records.length).toBeGreaterThan(0);
    trace.journal = new Uint8Array();
    trace.journalBytes = 0;
    expect(verifyReceipts(expected, trace.receipt)).toMatchObject({
      kind: "committed",
      dispatch: true,
    });
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "evidence",
      reason: "journal-content",
      success: false,
    });
  });
  it("refuses same-length journal mutation with an unchanged committed digest", () => {
    const { expected, trace, bindings } = syntheticScenario();
    trace.journal = trace.journal.slice();
    const byte = trace.journal[0];
    if (byte === undefined) throw new Error("synthetic journal invariant");
    trace.journal[0] = byte ^ 1;
    expect(trace.journal.length).toBe(trace.journalBytes);
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "evidence",
      reason: "journal-content",
      success: false,
    });
  });
  it("refuses a substituted synthetic CA and matching candidate fingerprint against the original durable commit", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const originalRecords = structuredClone(trace.receipt.records);
    const originalJournal = trace.journal.slice();
    const originalCommit = structuredClone(bindings.durableCommit);
    const replacement = new TextEncoder().encode("other-synthetic-kubernetes-ca");
    trace.receipt.export.kubernetesCa = Buffer.from(replacement).toString("base64");
    trace.receipt.manifestAfter.kubernetes.certificateAuthoritySha256 =
      syntheticDigest(replacement).slice(7);
    expect(trace.receipt.records).toEqual(originalRecords);
    expect(trace.journal).toEqual(originalJournal);
    expect(bindings.durableCommit).toEqual(originalCommit);
    expect(verifyReceipts(expected, trace.receipt)).toMatchObject({
      kind: "committed",
      dispatch: true,
    });
    expect(verifyScenario(expected, trace, bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "receipt",
      reason: "committed-ca-mismatch",
      success: false,
    });
  });
});

describe("D8 durable journal commit binding", () => {
  function rewriteJournal(
    fixture: ReturnType<typeof syntheticScenario>,
    records = fixture.trace.receipt.records,
  ): void {
    const commit = fixture.bindings.durableCommit;
    const committed = {
      run: commit.run,
      target: commit.target,
      caFingerprint: commit.caFingerprint,
      manifestDigest: commit.manifestDigest,
      receiptHash: commit.receiptHash,
      publicationDigest: commit.publicationDigest,
    };
    fixture.trace.journal = new TextEncoder().encode(JSON.stringify({ records, committed }));
    fixture.trace.journalBytes = fixture.trace.journal.length;
    commit.journalDigest = syntheticDigest(fixture.trace.journal);
  }
  it("binds original records, CA, manifest and final publication to the supplied journal digest", () => {
    const { expected, trace, bindings } = syntheticScenario();
    const commit = bindings.durableCommit;
    const receipt = trace.receipt.records.find((record) => record.type === "receipt");
    if (!receipt) throw new Error("synthetic receipt invariant");
    expect(commit.receiptHash).toBe(receipt.hash);
    expect(commit.caFingerprint).toBe(
      trace.receipt.manifestAfter.kubernetes.certificateAuthoritySha256,
    );
    expect(commit.manifestDigest).toBe(
      syntheticDigest(new TextEncoder().encode(JSON.stringify(trace.receipt.manifestAfter))),
    );
    expect(commit.publicationDigest).toBe(
      syntheticDigest(new TextEncoder().encode(JSON.stringify(trace.publication))),
    );
    expect(commit.journalDigest).toBe(syntheticDigest(trace.journal));
    const { journalDigest: _journalDigest, ...committed } = commit;
    expect(JSON.parse(new TextDecoder().decode(trace.journal))).toEqual({
      records: trace.receipt.records,
      committed,
    });
    expect(trace.journal.length).toBeLessThanOrEqual(262144);
    expect(verifyScenario(expected, trace, bindings)).toEqual({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "complete",
      innerCleanup: "orderly",
      outerCleanup: "complete",
    });
  });
  it("refuses a coherent journal whose records differ from the actual receipt chain", () => {
    const fixture = syntheticScenario();
    const records = structuredClone(fixture.trace.receipt.records);
    const request = records.find((record) => record.type === "version");
    if (!request) throw new Error("synthetic request invariant");
    request.path = "/healthz";
    hashSyntheticJournal(records);
    rewriteJournal(fixture, records);
    expect(verifyScenario(fixture.expected, fixture.trace, fixture.bindings)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      run: fixture.expected.run,
      target: fixture.expected.server,
      phase: "evidence",
      reason: "journal-records-mismatch",
      success: false,
    });
  });
  it.each(["manifestDigest", "receiptHash", "publicationDigest"] as const)(
    "refuses a coherent journal and supplied commit with substituted %s",
    (field) => {
      const fixture = syntheticScenario();
      fixture.bindings.durableCommit[field] = `sha256:${"f".repeat(64)}`;
      rewriteJournal(fixture);
      const reason =
        field === "manifestDigest"
          ? "committed-manifest-mismatch"
          : field === "receiptHash"
            ? "receipt-hash-mismatch"
            : "publication-binding";
      const phase = field === "publicationDigest" ? "publication" : "receipt";
      expect(verifyScenario(fixture.expected, fixture.trace, fixture.bindings)).toMatchObject({
        kind: "incomplete",
        synthetic: true,
        run: fixture.expected.run,
        target: fixture.expected.server,
        phase,
        reason,
        success: false,
      });
    },
  );
});
