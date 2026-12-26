import { describe, expect, it } from "vitest";
import { advanceNode } from "./config";
import { syntheticNode } from "./synthetic";

describe("D3–D4 synthetic installation and clock", () => {
  it("admits normal content only after held proof, one release and new-boot proof", () => {
    const { expected, trace } = syntheticNode();
    expect(advanceNode(expected, trace)).toEqual({
      kind: "admit",
      synthetic: true,
      phase: "normal",
      installerReleases: 1,
    });
  });
  it.each([
    ["cp1", "10.79.0.2"],
    ["cp2", "10.79.0.3"],
    ["cp3", "10.79.0.4"],
    ["worker", "10.79.0.5"],
  ])("accepts independently bound node %s", (node, address) => {
    const { expected, trace } = syntheticNode();
    expected.node = node;
    expected.address = address;
    trace.identity.node = node;
    trace.identity.address = address;
    trace.identity.lease = address;
    for (const event of trace.events) {
      if (event.talosIdentity !== undefined) event.talosIdentity = node;
      if (event.lease !== undefined) event.lease = address;
    }
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "admit",
      synthetic: true,
      phase: "normal",
    });
  });
  const faults: [string, (fixture: ReturnType<typeof syntheticNode>) => void][] = [
    [
      "route drift",
      ({ trace }) => {
        trace.identity.route = "10.80.0.0/24";
      },
    ],
    [
      "MAC drift",
      ({ trace }) => {
        trace.identity.mac = "02:00:00:00:00:03";
      },
    ],
    [
      "wrong boot media",
      ({ trace }) => {
        trace.identity.media = "media-other";
      },
    ],
    [
      "wrong peer interface",
      ({ trace }) => {
        trace.identity.peer += 1;
      },
    ],
    [
      "legacy installer override",
      ({ trace }) => {
        trace.held.legacyOverride = true;
      },
    ],
    [
      "prefetch enabled",
      ({ trace }) => {
        trace.held.prefetch = true;
      },
    ],
    [
      "external discovery",
      ({ trace }) => {
        trace.held.externalDiscovery = true;
      },
    ],
    [
      "wrong installer digest",
      ({ trace }) => {
        trace.held.installer = "sha256:" + "0".repeat(64);
      },
    ],
    [
      "untrusted root",
      ({ trace }) => {
        trace.held.root = "other-ca";
      },
    ],
    [
      "wrong registry SAN",
      ({ trace }) => {
        trace.held.san = "example.invalid";
      },
    ],
    [
      "nonlocal time source",
      ({ trace }) => {
        trace.held.timeServer = "example.invalid";
      },
    ],
    [
      "backwards clock",
      ({ trace }) => {
        const event = trace.events[10];
        if (event) event.monotonicMs = 999;
      },
    ],
    [
      "L1 outside tolerance",
      ({ trace }) => {
        const event = trace.events[3];
        if (event && event.l1Ms !== undefined) event.l1Ms += 60001;
      },
    ],
    [
      "content served before proof",
      ({ trace }) => {
        const event = trace.events[4];
        if (event) event.contentBytes = 1;
      },
    ],
    [
      "wrong authenticated Talos identity",
      ({ trace }) => {
        const event = trace.events[4];
        if (event) event.talosIdentity = "other";
      },
    ],
    [
      "wrong release selector",
      ({ trace }) => {
        trace.released.selector = "true";
      },
    ],
    [
      "missing rebinding",
      ({ trace }) => {
        trace.events.splice(9, 1);
      },
    ],
    [
      "no new boot",
      ({ trace }) => {
        const event = trace.events[8];
        if (event) event.boot = "boot-1";
      },
    ],
    [
      "unknown envelope field",
      ({ trace }) => {
        Object.assign(trace, { unexpected: true });
      },
    ],
    [
      "foreign address",
      ({ trace }) => {
        trace.identity.address = "10.79.0.250";
      },
    ],
    [
      "lease drift",
      ({ trace }) => {
        trace.identity.lease = "10.79.0.3";
      },
    ],
    [
      "early installer",
      ({ trace }) => {
        trace.events.unshift({
          type: "content",
          boot: "boot-1",
          resolver: true,
          talosIdentity: "cp1",
          contentBytes: 1,
        });
      },
    ],
    [
      "nonblank disk",
      ({ trace }) => {
        const event = trace.events[0];
        if (event) event.count = 2;
      },
    ],
    [
      "wrong hold selector",
      ({ trace }) => {
        trace.held.selector = 'disk.dev_path == "/dev/vda"';
      },
    ],
    [
      "stored configuration mismatch",
      ({ trace }) => {
        trace.stored.skipFallback = false;
      },
    ],
    [
      "external mirror",
      ({ trace }) => {
        trace.held.mirror = "https://example.invalid";
      },
    ],
    [
      "invalid certificate time",
      ({ trace }) => {
        const event = trace.events[3];
        if (event) event.utcMs = 0;
      },
    ],
    [
      "rtc outside tolerance",
      ({ trace }) => {
        const event = trace.events[3];
        if (event && event.rtcMs !== undefined) event.rtcMs += 5001;
      },
    ],
    [
      "no time exchange",
      ({ trace }) => {
        const event = trace.events[3];
        if (event) event.exchange = false;
      },
    ],
    [
      "missing effective trust",
      ({ trace }) => {
        const event = trace.events[4];
        if (event) event.resolver = false;
      },
    ],
    [
      "missing durable proof",
      ({ trace }) => {
        trace.events.splice(5, 1);
      },
    ],
    [
      "repeat release",
      ({ trace }) => {
        const event = trace.events[7];
        if (event) trace.events.splice(8, 0, structuredClone(event));
      },
    ],
    [
      "stale boot proof",
      ({ trace }) => {
        const event = trace.events[10];
        if (event) event.boot = "boot-1";
      },
    ],
    [
      "disk replacement",
      ({ trace }) => {
        const event = trace.events[9];
        if (event) event.disk = "disk-2";
      },
    ],
    [
      "missing post reboot trust",
      ({ trace }) => {
        trace.events.splice(11, 1);
      },
    ],
  ];
  it.each(faults)("refuses %s and keeps normal content closed", (_name, mutate) => {
    const fixture = syntheticNode();
    mutate(fixture);
    expect(advanceNode(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      phase: "stopped",
      normalContent: false,
    });
  });
});

it("reports the first node identity failure before a later trust fault", () => {
  const { expected, trace } = syntheticNode();
  trace.identity.lease = "10.79.0.250";
  const trust = trace.events[4];
  if (!trust) throw new Error("synthetic trust invariant");
  trust.resolver = false;
  expect(advanceNode(expected, trace)).toMatchObject({
    kind: "refused",
    run: expected.run,
    target: expected.node,
    reason: "identity",
  });
});

describe("D4 independent clock tolerance boundaries", () => {
  it("accepts L1 at 60 seconds and its RTC at 5 seconds from L1", () => {
    const { expected, trace } = syntheticNode();
    const clock = trace.events[3];
    if (!clock || clock.utcMs === undefined) throw new Error("synthetic clock invariant");
    clock.l1Ms = clock.utcMs + 60000;
    clock.rtcMs = clock.l1Ms + 5000;
    const nextClock = trace.events[10];
    if (!nextClock || nextClock.utcMs === undefined)
      throw new Error("synthetic next clock invariant");
    nextClock.l1Ms = nextClock.utcMs + 60000;
    nextClock.rtcMs = nextClock.l1Ms + 5000;
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "admit",
      synthetic: true,
      phase: "normal",
    });
  });
  it("refuses L1 beyond 60 seconds even if RTC tracks L1", () => {
    const { expected, trace } = syntheticNode();
    const clock = trace.events[3];
    if (!clock || clock.utcMs === undefined) throw new Error("synthetic clock invariant");
    clock.l1Ms = clock.utcMs + 60001;
    clock.rtcMs = clock.l1Ms;
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "refused",
      run: expected.run,
      target: expected.node,
      reason: "clock-l1",
      normalContent: false,
    });
  });
});
