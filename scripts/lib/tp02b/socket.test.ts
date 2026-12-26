import { describe, expect, it } from "vitest";
import { advanceSocket } from "./socket";
import { syntheticSocket } from "./synthetic";

describe("D5 synthetic socket identity", () => {
  it("acknowledges the same inspected set exactly once", () => {
    const { expected, trace } = syntheticSocket();
    expect(advanceSocket(expected, trace)).toEqual({
      kind: "acknowledged",
      synthetic: true,
      count: 1,
    });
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
        const socket = trace.inspected[0];
        if (socket) trace.inspected = Array.from({ length: 65 }, () => structuredClone(socket));
      },
    ],
  ];
  it.each(faults)("refuses %s without later dispatch", (_name, mutate) => {
    const fixture = syntheticSocket();
    mutate(fixture);
    expect(advanceSocket(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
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
    reason: "namespace",
  });
});
