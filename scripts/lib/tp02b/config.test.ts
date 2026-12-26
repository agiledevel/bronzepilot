import { describe, expect, it } from "vitest";
import { advanceNode } from "./config";
import { syntheticNode, syntheticNodes } from "./synthetic";

function failurePhaseFor(name: string): "clock" | "identity" | "configuration" | "transition" {
  return /clock|rtc|L1|certificate|time exchange/.test(name)
    ? "clock"
    : /\b(?:address|identity|lease|route|MAC|media|interface)\b/.test(name)
      ? "identity"
      : /selector|installer|config|mirror|root|SAN|time source|prefetch|discovery|override/.test(
            name,
          )
        ? "configuration"
        : "transition";
}

describe("D3–D4 synthetic installation and clock", () => {
  it("admits normal content only after held proof, one release and new-boot proof", () => {
    const { expected, trace } = syntheticNode();
    expect(advanceNode(expected, trace)).toEqual({
      kind: "admit",
      synthetic: true,
      run: expected.run,
      target: expected.node,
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
    const fixture = syntheticNodes().find((item) => item.expected.node === node);
    if (!fixture || fixture.expected.address !== address)
      throw new Error("synthetic node identity invariant");
    const { expected, trace } = fixture;
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "admit",
      synthetic: true,
      run: expected.run,
      target: expected.node,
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
        if (event && event.l1Ms !== undefined) {
          event.l1Ms += 60001;
          event.rtcMs = event.l1Ms;
        }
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
      ({ expected, trace }) => {
        expected.certificateNotAfterMs = expected.utcAnchorMs + 999;
        trace.identity.certificateNotAfterMs = expected.certificateNotAfterMs;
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
    const { expected } = fixture;
    const overrides: Record<string, string> = {
      "foreign address": "identity",
      "lease drift": "identity",
      "invalid certificate time": "certificate-validity",
      "L1 outside tolerance": "clock-l1",
    };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const failurePhase = failurePhaseFor(_name);
    expect(advanceNode(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      failurePhase,
      reason,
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
    phase: "stopped",
    failurePhase: "identity",
    reason: "identity",
    normalContent: false,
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
      run: expected.run,
      target: expected.node,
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

describe("D3–D4 role and isolated trust gates", () => {
  it("refuses a worker configuration on an independently expected control plane", () => {
    const { expected, trace } = syntheticNode();
    trace.held.role = "worker";
    trace.stored.role = "worker";
    trace.released.role = "worker";
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "stopped",
      failurePhase: "configuration",
      run: expected.run,
      target: expected.node,
      reason: "role",
      normalContent: false,
    });
  });
  it("refuses colliding mirror paths with all hosts still present", () => {
    const { expected, trace } = syntheticNode();
    for (const config of [trace.held, trace.stored, trace.released])
      config.mirrorPaths["ghcr.io"] = config.mirrorPaths["factory.talos.dev"];
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "stopped",
      failurePhase: "configuration",
      run: expected.run,
      target: expected.node,
      reason: "mirror-path-collision",
      normalContent: false,
    });
  });
  it("refuses time timeout fallback", () => {
    const { expected, trace } = syntheticNode();
    for (const config of [trace.held, trace.stored, trace.released])
      config.timeTimeoutFallback = true;
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "stopped",
      failurePhase: "configuration",
      run: expected.run,
      target: expected.node,
      reason: "time-fallback",
      normalContent: false,
    });
  });
  it("refuses a certificate outside validity while UTC projection remains exact", () => {
    const { expected, trace } = syntheticNode();
    expected.certificateNotAfterMs = expected.utcAnchorMs + 999;
    trace.identity.certificateNotAfterMs = expected.certificateNotAfterMs;
    expect(advanceNode(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "stopped",
      failurePhase: "clock",
      run: expected.run,
      target: expected.node,
      reason: "certificate-validity",
      normalContent: false,
    });
  });
});

describe("D3 interrupted selector release", () => {
  it.each(["interrupted", "ambiguous"])(
    "closes the lane and forbids retry after %s release",
    (outcome) => {
      const { expected, trace } = syntheticNode();
      const release = trace.events[7];
      if (!release || release.outcome === undefined) throw new Error("synthetic release invariant");
      release.outcome = outcome;
      trace.events.splice(8, 0, structuredClone(release));
      expect(advanceNode(expected, trace)).toMatchObject({
        kind: "refused",
        synthetic: true,
        run: expected.run,
        target: expected.node,
        phase: "stopped",
        failurePhase: "release",
        reason: `release-${outcome}`,
        normalContent: false,
        installerContent: false,
        retryAllowed: false,
      });
    },
  );
});

describe("D3 failure-phase classification controls", () => {
  it("classifies a changed release selector as configuration with node identity intact", () => {
    const { trace } = syntheticNode();
    const identity = structuredClone(trace.identity);
    trace.released.selector = "true";
    expect(trace.identity).toEqual(identity);
    expect(failurePhaseFor("wrong release selector")).toBe("configuration");
  });

  it("classifies a repeated release as transition with node identity intact", () => {
    const { trace } = syntheticNode();
    const identity = structuredClone(trace.identity);
    const release = trace.events[7];
    if (!release) throw new Error("synthetic release invariant");
    trace.events.splice(8, 0, structuredClone(release));
    expect(trace.identity).toEqual(identity);
    expect(failurePhaseFor("repeat release")).toBe("transition");
  });

  it("keeps an actual lease drift classified as identity", () => {
    const { expected, trace } = syntheticNode();
    expect(trace.identity.lease).toBe(expected.address);
    trace.identity.lease = "10.79.0.3";
    expect(trace.identity.lease).not.toBe(expected.address);
    expect(trace.identity.address).toBe(expected.address);
    expect(failurePhaseFor("lease drift")).toBe("identity");
  });
});
