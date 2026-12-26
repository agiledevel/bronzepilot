import { describe, expect, it } from "vitest";
import { verifyScenario } from "./receipts";
import { syntheticScenario } from "./synthetic";

describe("D8 integrated synthetic outcome", () => {
  it("reports only synthetic success after complete evidence and both cleanup results", () => {
    const { expected, trace } = syntheticScenario();
    expect(verifyScenario(expected, trace)).toEqual({
      kind: "complete",
      synthetic: true,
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
        trace.node.trace.identity.launcher = "different-launcher";
      },
    ],
    [
      "stale node receipt",
      ({ trace }) => {
        const event = trace.node.trace.events[10];
        if (event) event.boot = "boot-1";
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
        if (record) Object.assign(record, { privateKey: "synthetic private data" });
      },
    ],
    [
      "identifier in public summary",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) Object.assign(record, { summary: "pid 12345" });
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
        trace.eventCount = 1025;
      },
    ],
    [
      "oversized phase record",
      ({ trace }) => {
        trace.recordBytes[0] = 4097;
      },
    ],
    [
      "oversized evidence",
      ({ trace }) => {
        trace.totalEvidenceBytes = 65537;
      },
    ],
    [
      "oversized stream",
      ({ trace }) => {
        trace.streamBytes[0] = 65537;
      },
    ],
    [
      "oversized journal",
      ({ trace }) => {
        trace.journalBytes = 262145;
      },
    ],
    [
      "unsanitized output",
      ({ trace }) => {
        const record = trace.records[0];
        if (record) record.sanitized = false;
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
      },
    ],
  ];
  it.each(faults)("marks %s incomplete", (_name, mutate) => {
    const fixture = syntheticScenario();
    mutate(fixture);
    expect(verifyScenario(fixture.expected, fixture.trace)).toMatchObject({
      kind: "incomplete",
      synthetic: true,
      success: false,
    });
  });
});

it("reports the first incomplete outcome with run and fixture server", () => {
  const { expected, trace } = syntheticScenario();
  trace.run = "other";
  trace.publication.pop();
  expect(verifyScenario(expected, trace)).toMatchObject({
    kind: "incomplete",
    run: expected.run,
    target: expected.server,
    reason: "run-mismatch",
  });
});

describe("D8 publication barriers", () => {
  it.each([0, 1, 2, 3, 4, 5, 6, 7])(
    "cannot complete when publication step %i is absent",
    (index) => {
      const { expected, trace } = syntheticScenario();
      trace.publication.splice(index, 1);
      expect(verifyScenario(expected, trace)).toMatchObject({
        kind: "incomplete",
        run: expected.run,
        target: expected.server,
        success: false,
      });
    },
  );
  it("does not report success when the renamed publication lacks directory sync", () => {
    const { expected, trace } = syntheticScenario();
    trace.publication = [
      "exclusive",
      "write",
      "sync",
      "reread",
      "non-overwriting-rename",
      "final-readback",
      "receipt",
    ];
    expect(verifyScenario(expected, trace)).toMatchObject({
      kind: "incomplete",
      run: expected.run,
      target: expected.server,
      success: false,
    });
  });
});
