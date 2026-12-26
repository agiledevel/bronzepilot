import { describe, expect, it } from "vitest";
import { verifyReceipts } from "./receipts";
import { hashSyntheticJournal, syntheticReceipts } from "./synthetic";

describe("D7 synthetic durable CA receipt", () => {
  it("permits the first operator request after durable verified publication", () => {
    const { expected, trace } = syntheticReceipts();
    expect(verifyReceipts(expected, trace)).toEqual({
      kind: "committed",
      synthetic: true,
      dispatch: true,
    });
  });
  it.each([0, 1, 2, 3, 4, 5, 6, 7])("refuses an interrupted publication at record %i", (index) => {
    const { expected, trace } = syntheticReceipts();
    trace.records.splice(index, 1);
    hashSyntheticJournal(trace.records);
    expect(verifyReceipts(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      dispatch: false,
    });
  });
  it.each([0, 1, 2, 3, 4, 5, 6, 7])("refuses a nondurable publication record %i", (index) => {
    const { expected, trace } = syntheticReceipts();
    const record = trace.records[index];
    if (!record) throw new Error("synthetic record invariant");
    record.durable = false;
    hashSyntheticJournal(trace.records);
    expect(verifyReceipts(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      dispatch: false,
    });
  });
  const faults: [string, (fixture: ReturnType<typeof syntheticReceipts>) => void][] = [
    [
      "unknown envelope field",
      ({ trace }) => {
        Object.assign(trace, { unexpected: true });
      },
    ],
    [
      "stale run",
      ({ trace }) => {
        trace.binding.run = "other";
      },
    ],
    [
      "wrong source",
      ({ trace }) => {
        trace.binding.source = "f".repeat(40);
      },
    ],
    [
      "missing node proof",
      ({ trace }) => {
        trace.nodeProofs.pop();
      },
    ],
    [
      "second bootstrap",
      ({ trace }) => {
        trace.bootstrapCount = 2;
      },
    ],
    [
      "unauthenticated bootstrap",
      ({ trace }) => {
        trace.bootstrapAuthenticated = false;
      },
    ],
    [
      "public destination",
      ({ trace }) => {
        trace.export.private = false;
      },
    ],
    [
      "wrong server",
      ({ trace }) => {
        trace.export.server = "https://example.invalid";
      },
    ],
    [
      "same CA",
      ({ trace }) => {
        trace.export.kubernetesCa = trace.export.talosCa;
      },
    ],
    [
      "link",
      ({ trace }) => {
        trace.link = true;
      },
    ],
    [
      "original changed",
      ({ trace }) => {
        trace.recheckedIdentity.object = "manifest-replaced";
      },
    ],
    [
      "extra field changed",
      ({ trace }) => {
        trace.manifestAfter.kubernetes.context = "foreign";
      },
    ],
    [
      "seed changed",
      ({ trace }) => {
        trace.seedAfter = "changed-seed";
      },
    ],
    [
      "torn record",
      ({ trace }) => {
        const record = trace.records[2];
        if (record) record.hash = `sha256:${"0".repeat(64)}`;
      },
    ],
    [
      "reordered record",
      ({ trace }) => {
        trace.records.reverse();
      },
    ],
    [
      "missing durable receipt",
      ({ trace }) => {
        const record = trace.records[7];
        if (record) record.durable = false;
      },
    ],
  ];
  it.each(faults)("refuses %s before operator dispatch", (_name, mutate) => {
    const fixture = syntheticReceipts();
    mutate(fixture);
    if (_name !== "torn record") hashSyntheticJournal(fixture.trace.records);
    expect(verifyReceipts(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      dispatch: false,
    });
  });
});

it("reports the earliest journal failure with run and fixture server", () => {
  const { expected, trace } = syntheticReceipts();
  trace.bootstrapCount = 2;
  trace.export.server = "https://example.invalid";
  expect(verifyReceipts(expected, trace)).toMatchObject({
    kind: "refused",
    run: expected.run,
    target: expected.server,
    reason: "bootstrap-count",
  });
});
