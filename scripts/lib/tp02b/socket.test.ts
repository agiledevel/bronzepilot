import { describe, expect, it } from "vitest";
import { advanceSocket } from "./socket";
import { syntheticSocket, syntheticSocketSet } from "./synthetic";

describe("D5 synthetic socket identity", () => {
  it("acknowledges the same inspected set exactly once", () => {
    const { expected, trace } = syntheticSocket();
    expect(advanceSocket(expected, trace)).toEqual({
      kind: "acknowledged",
      synthetic: true,
      run: expected.run,
      target: expected.harness,
      phase: "acknowledged",
      count: 1,
    });
  });
  it("uses exactly the direct inspect and reset arguments", () => {
    const { expected, trace } = syntheticSocket();
    expect(trace.inspectArgs).toEqual([
      "-H",
      "-nt",
      "state",
      "established",
      "dst",
      "10.79.0.1",
      "dport",
      "=",
      ":6443",
    ]);
    expect(trace.resetArgs).toEqual([
      "-K",
      "state",
      "established",
      "dst",
      "10.79.0.1",
      "dport",
      "=",
      ":6443",
    ]);
    expect(advanceSocket(expected, trace).kind).toBe("acknowledged");
  });
  it.each(["inspectArgs", "resetArgs"] as const)("rejects the legacy prefix in %s", (field) => {
    const { expected, trace } = syntheticSocket();
    trace[field] = ["-n", "ss", ...trace[field]];
    expect(advanceSocket(expected, trace)).toMatchObject({ kind: "refused", laterDispatch: false });
  });
  const faults: [string, (fixture: ReturnType<typeof syntheticSocket>) => void][] = [
    [
      "wrong phase",
      ({ trace }) => {
        trace.phase = "cleanup";
      },
    ],
    [
      "wrong caller",
      ({ trace }) => {
        trace.caller = "foreign";
      },
    ],
    [
      "wrong harness",
      ({ trace }) => {
        trace.harness = "foreign";
      },
    ],
    [
      "bridge drift",
      ({ trace }) => {
        trace.bridge += 1;
      },
    ],
    [
      "empty inspect set",
      ({ trace }) => {
        trace.inspected = [];
      },
    ],
    [
      "wrong sanitized line count",
      ({ trace }) => {
        trace.sanitizedLines = 0;
      },
    ],
    [
      "receipt run mismatch",
      ({ trace }) => {
        trace.receipt.run = "other";
      },
    ],
    [
      "receipt invocation mismatch",
      ({ trace }) => {
        trace.receipt.invocation = "other";
      },
    ],
    [
      "wrong destination",
      ({ trace }) => {
        const socket = trace.inspected[0];
        if (socket) socket.remote = "10.79.0.2:6443";
      },
    ],
    [
      "changed inode",
      ({ trace }) => {
        const socket = trace.rechecked[0];
        if (socket) socket.inode = "1";
      },
    ],
    [
      "changed descriptor",
      ({ trace }) => {
        const socket = trace.rechecked[0];
        if (socket) socket.fd = "fd-4";
      },
    ],
    [
      "socket closed",
      ({ trace }) => {
        const socket = trace.rechecked[0];
        if (socket) socket.state = "closed";
      },
    ],
    [
      "foreign acknowledgement",
      ({ trace }) => {
        trace.acknowledged.push("foreign");
      },
    ],
    [
      "unknown envelope field",
      ({ trace }) => {
        Object.assign(trace, { unexpected: true });
      },
    ],
    [
      "foreign owner",
      ({ trace }) => {
        const socket = trace.inspected[0];
        if (socket) socket.owner = "foreign";
      },
    ],
    [
      "wrong arguments",
      ({ trace }) => {
        trace.resetArgs.push("extra");
      },
    ],
    [
      "namespace drift",
      ({ trace }) => {
        trace.namespace = "other";
      },
    ],
    [
      "stale receipt",
      ({ trace }) => {
        trace.receipt.consumedMs = 6001;
        trace.acknowledgementMs = 6002;
      },
    ],
    [
      "replayed receipt",
      ({ trace }) => {
        trace.receipt.uses = 2;
      },
    ],
    [
      "replaced cookie",
      ({ trace }) => {
        const socket = trace.rechecked[0];
        if (socket) socket.cookie = [999, 456];
      },
    ],
    [
      "wildcard cookie",
      ({ trace }) => {
        const socket = trace.inspected[0];
        if (socket) socket.cookie = [4294967295, 4294967295];
      },
    ],
    [
      "missing recheck",
      ({ trace }) => {
        trace.rechecked = [];
      },
    ],
    [
      "missing acknowledgement",
      ({ trace }) => {
        trace.acknowledged = [];
      },
    ],
    [
      "late acknowledgement",
      ({ trace }) => {
        trace.acknowledgementMs = 7001;
      },
    ],
    [
      "state transition after recheck",
      ({ trace }) => {
        trace.afterRecheckTransition = true;
      },
    ],
    [
      "unbounded set",
      ({ trace }) => {
        const isolated = syntheticSocketSet(65);
        Object.assign(trace, isolated.trace);
      },
    ],
  ];
  it.each(faults)("refuses %s without later dispatch", (_name, mutate) => {
    const fixture = syntheticSocket();
    mutate(fixture);
    const { expected } = fixture;
    const overrides: Record<string, string> = {
      "namespace drift": "namespace",
      "unbounded set": "socket-limit",
      "missing acknowledgement": "partial-acknowledgement",
    };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const phase = /acknowledgement|state transition/.test(_name)
      ? "acknowledge"
      : /receipt/.test(_name)
        ? "receipt"
        : /recheck|replaced|closed|inode|descriptor/.test(_name)
          ? "recheck"
          : "inspect";
    expect(advanceSocket(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.harness,
      phase,
      reason,
      laterDispatch: false,
    });
  });
});

it("reports the earliest synthetic socket inspection fault with run and harness", () => {
  const { expected, trace } = syntheticSocket();
  trace.namespace = "other";
  trace.receipt.uses = 2;
  expect(advanceSocket(expected, trace)).toMatchObject({
    kind: "refused",
    run: expected.run,
    target: expected.harness,
    phase: "inspect",
    reason: "namespace",
    laterDispatch: false,
  });
});

describe("D5 distinct synthetic socket sets", () => {
  it("accepts 64 independently distinct inspected and rechecked identities", async () => {
    const { syntheticSocketSet } = await import("./synthetic");
    const { expected, trace, receiptIdentities } = syntheticSocketSet(64);
    Object.assign(trace.receipt, { identities: receiptIdentities });
    expect(advanceSocket(expected, trace)).toMatchObject({
      kind: "acknowledged",
      synthetic: true,
      run: expected.run,
      target: expected.harness,
      phase: "acknowledged",
      count: 64,
    });
  });
  it("refuses 65 distinct identities with consistent receipt and recheck", async () => {
    const { syntheticSocketSet } = await import("./synthetic");
    const { expected, trace, receiptIdentities } = syntheticSocketSet(65);
    Object.assign(trace.receipt, { identities: receiptIdentities });
    expect(advanceSocket(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "inspect",
      run: expected.run,
      target: expected.harness,
      reason: "socket-limit",
      laterDispatch: false,
    });
  });
  it("refuses partial acknowledgement of a valid two-socket identity set", async () => {
    const { syntheticSocketSet } = await import("./synthetic");
    const { expected, trace, receiptIdentities } = syntheticSocketSet(2);
    Object.assign(trace.receipt, { identities: receiptIdentities });
    trace.acknowledged.pop();
    trace.acknowledgementDetails.pop();
    expect(advanceSocket(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "acknowledge",
      run: expected.run,
      target: expected.harness,
      reason: "partial-acknowledgement",
      laterDispatch: false,
    });
  });
});

it("refuses an acknowledgement with a changed cookie for the same tuple and inode", async () => {
  const { syntheticSocketSet } = await import("./synthetic");
  const { expected, trace } = syntheticSocketSet(2);
  const acknowledgement = trace.acknowledgementDetails[1];
  if (!acknowledgement) throw new Error("synthetic acknowledgement invariant");
  acknowledgement.cookie = [999, 999];
  expect(advanceSocket(expected, trace)).toMatchObject({
    kind: "refused",
    phase: "acknowledge",
    run: expected.run,
    target: expected.harness,
    reason: "acknowledgement-identity",
    laterDispatch: false,
  });
});
