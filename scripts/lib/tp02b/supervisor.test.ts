import { describe, expect, it } from "vitest";
import { advanceSupervisor } from "./supervisor";
import { syntheticSupervisor } from "./synthetic";

function finishAfter(
  trace: ReturnType<typeof syntheticSupervisor>["trace"],
  index: number,
  durationMs: number,
): void {
  const event = trace.events[index];
  if (!event || event.doneAt === undefined) throw new Error("synthetic event timing invariant");
  const nextAt = event.at + durationMs;
  const shift = nextAt - event.doneAt;
  event.doneAt = nextAt;
  for (const later of trace.events.slice(index + 1)) {
    later.at += shift;
    if (later.doneAt !== undefined) later.doneAt += shift;
  }
}

describe("D6 synthetic supervisor", () => {
  it("releases only after proved exit, reap and exact cleanup", () => {
    const { expected, trace } = syntheticSupervisor();
    expect(advanceSupervisor(expected, trace)).toEqual({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "cleanup",
      cleanup: "complete",
      reservation: "released",
    });
  });
  it.each([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17])(
    "fails closed when interrupted at event %i",
    (index) => {
      const { expected, trace } = syntheticSupervisor();
      const interrupted = trace.events[index];
      if (!interrupted) throw new Error("synthetic interruption invariant");
      trace.events.splice(index);
      expect(advanceSupervisor(expected, trace)).toMatchObject({
        kind: "refused",
        synthetic: true,
        run: expected.run,
        target: expected.process,
        phase: interrupted.type,
        reason: `interrupted:${interrupted.type}`,
        dispatch: false,
      });
    },
  );
  it("latches the first failure despite a later ownership fault", () => {
    const { expected, trace } = syntheticSupervisor();
    const first = trace.events[0];
    const later = trace.events[10];
    if (!first || !later) throw new Error("synthetic event invariant");
    first.type = "lost-journal";
    later.process = "reused";
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      reason: "lost-journal",
      dispatch: false,
    });
  });
  it("runs cleanup independently when the evidence sink is lost", () => {
    const { expected, trace } = syntheticSupervisor();
    trace.loggingAvailable = false;
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      cleanup: "complete",
      reservation: "released",
      dispatch: false,
    });
  });
  it("retains reservation when recovery ownership is ambiguous", () => {
    const { expected, trace } = syntheticSupervisor();
    const event = trace.events[10];
    if (!event) throw new Error("synthetic event invariant");
    event.process = "reused";
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      cleanup: "retained",
      reservation: "retained",
      dispatch: false,
    });
  });
  const faults: [string, (fixture: ReturnType<typeof syntheticSupervisor>) => void][] = [
    [
      "EOF on private channel",
      ({ trace }) => {
        const event = trace.events[6];
        if (event) event.type = "eof";
      },
    ],
    [
      "parent died",
      ({ trace }) => {
        const event = trace.events[2];
        if (event) event.parent = "dead-parent";
      },
    ],
    [
      "lost journal",
      ({ trace }) => {
        const event = trace.events[0];
        if (event) event.type = "lost-journal";
      },
    ],
    [
      "disconnected control",
      ({ trace }) => {
        const event = trace.events[6];
        if (event) event.channels = 0;
      },
    ],
    [
      "unpaused device",
      ({ trace }) => {
        const event = trace.events[6];
        if (event) event.paused = false;
      },
    ],
    [
      "wrong executable",
      ({ trace }) => {
        const event = trace.events[6];
        if (event) event.executable = false;
      },
    ],
    [
      "changed input",
      ({ trace }) => {
        const event = trace.events[6];
        if (event) event.inputs = false;
      },
    ],
    [
      "missing registered handle",
      ({ trace }) => {
        const event = trace.events[3];
        if (event) event.handle = "other";
      },
    ],
    [
      "acknowledged shutdown without exit",
      ({ trace }) => {
        const event = trace.events[15];
        if (event) event.type = "shutdown-ack";
      },
    ],
    [
      "owned termination timeout",
      ({ trace }) => {
        finishAfter(trace, 12, 15001);
      },
    ],
    [
      "survivor observation timeout",
      ({ trace }) => {
        finishAfter(trace, 13, 15001);
      },
    ],
    [
      "powerdown timeout",
      ({ trace }) => {
        finishAfter(trace, 14, 45001);
      },
    ],
    [
      "cleanup timeout",
      ({ trace }) => {
        finishAfter(trace, 17, 30001);
      },
    ],
    [
      "dispatch not stopped by minute 70",
      ({ trace }) => {
        const event = trace.events[9];
        if (event) {
          const offset = 70 * 60 * 1000 + 1 - event.at;
          for (const later of trace.events.slice(9)) {
            later.at += offset;
            if (later.doneAt !== undefined) later.doneAt += offset;
          }
        }
      },
    ],
    [
      "insufficient scratch",
      ({ trace }) => {
        trace.admission.scratchFreeGiB = 127;
      },
    ],
    [
      "wrong guest count",
      ({ trace }) => {
        trace.admission.nodes = 3;
      },
    ],
    [
      "unknown envelope field",
      ({ trace }) => {
        Object.assign(trace, { unexpected: true });
      },
    ],
    [
      "inadequate free CPUs",
      ({ trace }) => {
        trace.admission.hostCpus = 15;
      },
    ],
    [
      "insufficient headroom",
      ({ trace }) => {
        trace.admission.headroomGiB = 7;
      },
    ],
    [
      "no durable intent",
      ({ trace }) => {
        const event = trace.events[0];
        if (event) event.durable = false;
      },
    ],
    [
      "no parent guard",
      ({ trace }) => {
        trace.events.splice(2, 1);
      },
    ],
    [
      "no armed receipt",
      ({ trace }) => {
        const event = trace.events[4];
        if (event) event.durable = false;
      },
    ],
    [
      "start twice",
      ({ trace }) => {
        const event = trace.events[5];
        if (event) trace.events.splice(6, 0, structuredClone(event));
      },
    ],
    [
      "private channels missing",
      ({ trace }) => {
        const event = trace.events[6];
        if (event) event.channels = 1;
      },
    ],
    [
      "recycled process",
      ({ trace }) => {
        const event = trace.events[10];
        if (event) event.process = "reused";
      },
    ],
    [
      "stale boot",
      ({ trace }) => {
        const event = trace.events[10];
        if (event) event.boot = "stale";
      },
    ],
    [
      "destroy timeout",
      ({ trace }) => {
        finishAfter(trace, 11, 120001);
      },
    ],
    [
      "surviving writer",
      ({ trace }) => {
        const event = trace.events[13];
        if (event) event.survivors = 1;
      },
    ],
    [
      "no exit",
      ({ trace }) => {
        trace.events.splice(15, 1);
      },
    ],
    [
      "no reap",
      ({ trace }) => {
        trace.events.splice(16, 1);
      },
    ],
    [
      "inexact cleanup",
      ({ trace }) => {
        const event = trace.events[17];
        if (event) event.exact = false;
      },
    ],
    [
      "hard deadline",
      ({ trace }) => {
        const powerdown = trace.events[14];
        const exit = trace.events[15];
        const reap = trace.events[16];
        const cleanup = trace.events[17];
        if (powerdown && exit && reap && cleanup) {
          powerdown.at = 4499990;
          powerdown.doneAt = 4499991;
          exit.at = 4499992;
          reap.at = 4499993;
          cleanup.at = 4499994;
          cleanup.doneAt = 4500001;
        }
      },
    ],
  ];
  it.each(faults)("refuses %s and stops dispatch", (_name, mutate) => {
    const fixture = syntheticSupervisor();
    mutate(fixture);
    const { expected } = fixture;
    const overrides: Record<string, string> = { "recycled process": "ownership-ambiguous" };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const phase =
      _name === "lost journal"
        ? "intent"
        : _name === "hard deadline"
          ? "cleanup"
          : /recycled|stale boot|destroy|termination|surviv|exit|reap|cleanup|powerdown|shutdown/.test(
                _name,
              )
            ? "recovery"
            : /scratch|CPUs|headroom|guest count/.test(_name)
              ? "admission"
              : "execution";
    expect(advanceSupervisor(fixture.expected, fixture.trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase,
      reason,
      dispatch: false,
    });
  });
});

describe("D6 phase deadlines", () => {
  const phases = [
    ["boot", 180000],
    ["create", 600000],
    ["bridge", 120000],
    ["authenticated-readiness", 300000],
    ["apply", 30000],
    ["bootstrap", 30000],
    ["export", 30000],
    ["membership", 120000],
  ] as const;
  function insertPhases(
    trace: ReturnType<typeof syntheticSupervisor>["trace"],
    durations: readonly (readonly [string, number])[],
  ) {
    const overrides = new Map(durations);
    const used = new Set<string>();
    let at = 10;
    for (const phase of trace.phases) {
      phase.start = at;
      const duration = used.has(phase.phase) ? 1 : (overrides.get(phase.phase) ?? 1);
      used.add(phase.phase);
      phase.end = at + duration;
      at = phase.end + 1;
    }
    const offset = Math.max(0, at - 299);
    for (const event of trace.events.slice(8)) {
      event.at += offset;
      if (event.doneAt !== undefined) event.doneAt += offset;
    }
  }
  it.each(phases)("permits %s at the inclusive %i ms boundary", (phase, limit) => {
    const { expected, trace } = syntheticSupervisor();
    insertPhases(trace, [[phase, limit]]);
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "cleanup",
    });
  });
  it.each(phases)("stops on %s duration greater than %i ms", (phase, limit) => {
    const { expected, trace } = syntheticSupervisor();
    insertPhases(trace, [[phase, limit + 1]]);
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "execution",
      dispatch: false,
      reason: `deadline:${phase}`,
    });
  });
  it.each([
    [2700000, "complete"],
    [2700001, "refused"],
  ] as const)("bounds combined build and harness time at 45 minutes (%i ms)", (total, kind) => {
    const { expected, trace } = syntheticSupervisor();
    insertPhases(trace, [
      ["build", 600000],
      ["harnesses", total - 600000],
    ]);
    const wanted =
      kind === "complete"
        ? { kind, synthetic: true, run: expected.run, target: expected.process, phase: "cleanup" }
        : {
            kind,
            synthetic: true,
            run: expected.run,
            target: expected.process,
            phase: "execution",
            reason: "deadline:build-and-harnesses",
            dispatch: false,
          };
    expect(advanceSupervisor(expected, trace)).toMatchObject(wanted);
  });
});

it("binds the first latched supervisor failure to its run and process", () => {
  const { expected, trace } = syntheticSupervisor();
  const first = trace.events[0];
  const later = trace.events[10];
  if (!first || !later) throw new Error("synthetic event invariant");
  first.type = "lost-journal";
  later.process = "reused";
  expect(advanceSupervisor(expected, trace)).toMatchObject({
    kind: "refused",
    run: expected.run,
    target: expected.process,
    phase: "intent",
    reason: "lost-journal",
    dispatch: false,
  });
});

describe("D6 deadline escalation and hard-end boundaries", () => {
  function escalation() {
    const fixture = syntheticSupervisor();
    const powerdown = fixture.trace.events[14];
    const exit = fixture.trace.events[15];
    const reap = fixture.trace.events[16];
    const cleanup = fixture.trace.events[17];
    if (!powerdown || !exit || !reap || !cleanup) throw new Error("synthetic cleanup invariant");
    powerdown.doneAt = powerdown.at + 45000;
    const term = { type: "outer-term", at: powerdown.doneAt, doneAt: powerdown.doneAt + 15000 };
    const kill = { type: "outer-kill", at: term.doneAt, doneAt: term.doneAt + 15000 };
    exit.at = kill.doneAt + 1;
    reap.at = exit.at + 1;
    cleanup.at = reap.at + 1;
    cleanup.doneAt = cleanup.at + 1;
    fixture.trace.events.splice(15, 0, term, kill);
    return fixture;
  }
  it("permits bounded powerdown and both escalation stages", () => {
    const { expected, trace } = escalation();
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "cleanup",
    });
  });
  it.each([
    [15, "outer-term"],
    [16, "outer-kill"],
  ] as const)("refuses an overlong %s escalation", (index, phase) => {
    const { expected, trace } = escalation();
    const event = trace.events[index];
    if (!event || event.doneAt === undefined) throw new Error("synthetic escalation invariant");
    event.doneAt = event.at + 15001;
    for (const later of trace.events.slice(index + 1)) {
      later.at += 1;
      if (later.doneAt !== undefined) later.doneAt += 1;
    }
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "recovery",
      dispatch: false,
      reason: `deadline:${phase}`,
    });
  });
  it("permits dispatch stop at exactly 70 minutes and cleanup at exactly 75", () => {
    const { expected, trace } = syntheticSupervisor();
    const stop = trace.events[9];
    const recovery = trace.events[10];
    const destroy = trace.events[11];
    const terminate = trace.events[12];
    const survivor = trace.events[13];
    const powerdown = trace.events[14];
    const exit = trace.events[15];
    const reap = trace.events[16];
    const cleanup = trace.events[17];
    if (
      !stop ||
      !recovery ||
      !destroy ||
      !terminate ||
      !survivor ||
      !powerdown ||
      !exit ||
      !reap ||
      !cleanup
    )
      throw new Error("synthetic cleanup invariant");
    stop.at = 4200000;
    recovery.at = 4200001;
    destroy.at = 4200002;
    destroy.doneAt = 4200003;
    terminate.at = 4200004;
    terminate.doneAt = 4200005;
    survivor.at = 4200006;
    survivor.doneAt = 4200007;
    powerdown.at = 4499990;
    powerdown.doneAt = 4499991;
    exit.at = 4499992;
    reap.at = 4499993;
    cleanup.at = 4499994;
    cleanup.doneAt = 4500000;
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "cleanup",
    });
  });
});

describe("D6 mandatory ordered phases", () => {
  it.each([
    "boot",
    "create",
    "bridge",
    "authenticated-readiness",
    "apply",
    "bootstrap",
    "export",
    "membership",
    "build",
    "harnesses",
  ])("does not complete without %s", (phase) => {
    const { expected, trace } = syntheticSupervisor();
    trace.phases = trace.phases.filter((item) => item.phase !== phase);
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "execution",
      run: expected.run,
      target: expected.process,
      reason: `missing-phase:${phase}`,
      dispatch: false,
    });
  });
  it("retains resources and reservation when a cleanup writer identity is ambiguous", () => {
    const { expected, trace } = syntheticSupervisor();
    const recovery = trace.events[10];
    if (!recovery) throw new Error("synthetic recovery invariant");
    recovery.process = "reused";
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      phase: "recovery",
      run: expected.run,
      target: expected.process,
      reason: "ownership-ambiguous",
      dispatch: false,
      cleanup: "retained",
      reservation: "retained",
    });
  });
});

describe("D6 ordered phases and independent apply deadlines", () => {
  function setApplyDuration(
    trace: ReturnType<typeof syntheticSupervisor>["trace"],
    node: string,
    action: string,
    duration: number,
  ): void {
    const target = trace.phases.find(
      (phase) => phase.phase === "apply" && phase.node === node && phase.action === action,
    );
    if (!target) throw new Error("synthetic apply invariant");
    const delta = duration - (target.end - target.start);
    target.end += delta;
    let seen = false;
    for (const phase of trace.phases) {
      if (phase === target) {
        seen = true;
        continue;
      }
      if (seen) {
        phase.start += delta;
        phase.end += delta;
      }
    }
    for (const event of trace.events.slice(8)) {
      event.at += delta;
      if (event.doneAt !== undefined) event.doneAt += delta;
    }
  }
  it("refuses an out-of-order phase permutation even when timestamps remain chronological", () => {
    const { expected, trace } = syntheticSupervisor();
    const bridge = trace.phases[2];
    const readiness = trace.phases[3];
    if (!bridge || !readiness) throw new Error("synthetic phase invariant");
    [bridge.phase, readiness.phase] = [readiness.phase, bridge.phase];
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "execution",
      reason: "phase-order",
      dispatch: false,
    });
  });
  it.each(
    ["cp1", "cp2", "cp3", "worker"].flatMap((node) =>
      ["hold", "release"].map((action) => [node, action] as const),
    ),
  )("bounds %s %s apply independently", (node, action) => {
    const { expected, trace } = syntheticSupervisor();
    setApplyDuration(trace, node, action, 30001);
    expect(advanceSupervisor(expected, trace)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "execution",
      reason: "deadline:apply",
      failedApply: { node, action },
      dispatch: false,
    });
  });
  it.each(
    ["cp1", "cp2", "cp3", "worker"].flatMap((node) =>
      ["hold", "release"].map((action) => [node, action] as const),
    ),
  )("accepts %s %s apply at exactly 30 seconds", (node, action) => {
    const { expected, trace } = syntheticSupervisor();
    setApplyDuration(trace, node, action, 30000);
    expect(advanceSupervisor(expected, trace)).toEqual({
      kind: "complete",
      synthetic: true,
      run: expected.run,
      target: expected.process,
      phase: "cleanup",
      cleanup: "complete",
      reservation: "released",
    });
  });
});
