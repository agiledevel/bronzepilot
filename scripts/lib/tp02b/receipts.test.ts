import { describe, expect, it } from "vitest";
import { verifyReceipts } from "./receipts";
import { hashSyntheticJournal, syntheticReceipts } from "./synthetic";

describe("D7 synthetic durable CA receipt", () => {
  it("permits the first operator request after durable verified publication", () => {
    const { expected, trace } = syntheticReceipts();
    expect(verifyReceipts(expected, trace)).toEqual({
      kind: "committed",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "dispatch",
      dispatch: true,
    });
  });
  it.each([0, 1, 2, 3, 4, 5, 6, 7])("refuses an interrupted publication at record %i", (index) => {
    const { expected, trace } = syntheticReceipts();
    const removed = trace.records[index];
    if (!removed) throw new Error("synthetic record invariant");
    trace.records.splice(index, 1);
    trace.records.forEach((record, recordIndex) => {
      record.sequence = recordIndex + 1;
    });
    hashSyntheticJournal(trace.records);
    expect(verifyReceipts(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase: "journal",
      reason: `missing-record:${removed.type}`,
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
      run: expected.run,
      target: expected.server,
      phase: "journal",
      reason: `record-not-durable:${record.type}`,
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
    const { expected } = fixture;
    const overrides: Record<string, string> = {
      "second bootstrap": "bootstrap-count",
      "wrong source": "binding:source",
      "missing durable receipt": "record-not-durable:receipt",
    };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const phase = /bootstrap/.test(_name)
      ? "bootstrap"
      : /node proof/.test(_name)
        ? "proof"
        : /destination|server|CA/.test(_name)
          ? "export"
          : "journal";
    expect(verifyReceipts(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.server,
      phase,
      reason,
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
    phase: "bootstrap",
    reason: "bootstrap-count",
    dispatch: false,
  });
});

describe("D7 independent receipt provenance", () => {
  it("refuses a full but stale proof set even when each record is rehashed", () => {
    const { expected, trace } = syntheticReceipts();
    trace.nodeProofs[0] = "cp1:stale-boot";
    trace.binding.nodeProofs[0] = "cp1:stale-boot";
    for (const record of trace.records) {
      record.nodeProofs[0] = "cp1:stale-boot";
      record.binding.nodeProofs[0] = "cp1:stale-boot";
    }
    hashSyntheticJournal(trace.records);
    expect(verifyReceipts(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "proof",
      run: expected.run,
      target: expected.server,
      reason: "stale-node-proof",
      dispatch: false,
    });
  });
  it.each(["source", "base", "manifestHash", "lockHash"] as const)(
    "refuses independently mismatched %s in a hash-consistent chain",
    (field) => {
      const { expected, trace } = syntheticReceipts();
      trace.binding[field] = "f".repeat(trace.binding[field].length);
      for (const record of trace.records) record.binding[field] = trace.binding[field];
      hashSyntheticJournal(trace.records);
      expect(verifyReceipts(expected, trace)).toMatchObject({
        kind: "refused",
        phase: "journal",
        run: expected.run,
        target: expected.server,
        reason: `binding:${field}`,
        dispatch: false,
      });
    },
  );
  it.each([
    ["source", "other"],
    ["context", "other"],
  ] as const)("refuses wrong export %s", (field, value) => {
    const { expected, trace } = syntheticReceipts();
    trace.export[field] = value;
    expect(verifyReceipts(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "export",
      run: expected.run,
      target: expected.server,
      reason: `export:${field}`,
      dispatch: false,
    });
  });
  it("refuses the first version request before durable readback", () => {
    const { expected, trace } = syntheticReceipts();
    const early = trace.records[6];
    const last = trace.records[8];
    if (!early || !last) throw new Error("synthetic journal invariant");
    early.type = "version";
    early.path = "/version";
    last.type = "reread";
    last.path = "";
    hashSyntheticJournal(trace.records);
    expect(verifyReceipts(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "dispatch",
      run: expected.run,
      target: expected.server,
      reason: "version-before-receipt",
      dispatch: false,
    });
  });
});

it("requires the first operator request to target /version", () => {
  const { expected, trace } = syntheticReceipts();
  const request = trace.records[8];
  if (!request) throw new Error("synthetic request invariant");
  request.path = "/healthz";
  hashSyntheticJournal(trace.records);
  expect(verifyReceipts(expected, trace)).toMatchObject({
    kind: "refused",
    synthetic: true,
    run: expected.run,
    target: expected.server,
    phase: "dispatch",
    reason: "first-request-path",
    dispatch: false,
  });
});
