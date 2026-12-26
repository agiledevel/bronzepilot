import { describe, expect, it } from "vitest";
import { checkLaunch as checkLaunchUnderTest } from "./firmware";
import type { LaunchExpectation, LaunchDecision } from "./firmware";
import { syntheticLaunch } from "./synthetic";

function launchReceipt(expected: LaunchExpectation) {
  return {
    run: expected.run,
    target: expected.node,
    ownerIncarnation: expected.currentOwnerIncarnation,
    handoffRun: expected.handoffRun,
    handoffOwnerIncarnation: expected.handoffOwnerIncarnation,
    phase: expected.handoffPhase,
  };
}

function checkLaunch(expected: LaunchExpectation, observed: unknown): LaunchDecision {
  return checkLaunchUnderTest(expected, observed, launchReceipt(expected));
}

function markSuccessor(
  expected: LaunchExpectation,
  observed: ReturnType<typeof syntheticLaunch>["observed"],
): void {
  expected.handoffPhase = "successor";
  observed.successor = true;
  const vars = observed.stores[1];
  if (!vars) throw new Error("synthetic VARS invariant");
  vars.writers = ["predecessor"];
}

describe("D2 synthetic firmware handoff", () => {
  it("admits only a complete pinned initial handoff", () => {
    const { expected, observed } = syntheticLaunch();
    expect(observed.code).toHaveLength(72);
    expect(observed.vars).toHaveLength(30);
    expect(checkLaunch(expected, observed)).toEqual({
      kind: "admit",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      next: "handoff",
    });
  });
  it("accepts a successor with verified predecessor writes to the same VARS object", () => {
    const { expected, observed } = syntheticLaunch();
    markSuccessor(expected, observed);
    const store = observed.stores[1];
    if (!store) throw new Error("synthetic VARS invariant");
    store.sha256 = "f".repeat(64);
    store.writers = ["predecessor"];
    expect(checkLaunch(expected, observed)).toEqual({
      kind: "admit",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      next: "handoff",
    });
  });
  const faults: [string, (fixture: ReturnType<typeof syntheticLaunch>) => void][] = [
    [
      "extra probe",
      ({ observed }) => {
        const probe = observed.code[0];
        if (probe) observed.code.push(structuredClone(probe));
      },
    ],
    [
      "package substitution",
      ({ observed }) => {
        const probe = observed.code[0];
        if (probe?.member) probe.member.package = "other";
      },
    ],
    [
      "mutable donor",
      ({ observed }) => {
        const probe = observed.code[0];
        if (probe?.member) probe.member.immutable = false;
      },
    ],
    [
      "donor canonical path substitution",
      ({ observed }) => {
        const probe = observed.code[0];
        if (probe?.member) probe.member.canonicalPath = "/outside/donor";
      },
    ],
    [
      "library not pinned",
      ({ observed }) => {
        observed.librariesVerified = false;
      },
    ],
    [
      "wrong data directory",
      ({ observed }) => {
        observed.dataDirectory = "/other";
      },
    ],
    [
      "NIC added",
      ({ observed }) => {
        observed.nic = true;
      },
    ],
    [
      "share added",
      ({ observed }) => {
        observed.share = true;
      },
    ],
    [
      "wrong machine",
      ({ observed }) => {
        observed.machine = "other";
      },
    ],
    [
      "store identity reused",
      ({ observed }) => {
        const code = observed.stores[0];
        const vars = observed.stores[1];
        if (code && vars) vars.object = code.object;
      },
    ],
    [
      "store copy not verified",
      ({ observed }) => {
        const store = observed.stores[0];
        if (store) store.verifiedCopy = false;
      },
    ],
    [
      "wrong store root",
      ({ observed }) => {
        const store = observed.stores[1];
        if (store) store.root = "/other";
      },
    ],
    [
      "unknown envelope field",
      ({ observed }) => {
        Object.assign(observed, { unexpected: true });
      },
    ],
    [
      "missing secure probe",
      ({ observed }) => {
        observed.code.splice(4, 1);
      },
    ],
    [
      "reordered probes",
      ({ observed }) => {
        observed.code.reverse();
      },
    ],
    [
      "missing vars probe",
      ({ observed }) => {
        observed.vars.pop();
      },
    ],
    [
      "unreadable donor",
      ({ observed }) => {
        const probe = observed.code[0];
        if (probe?.member) probe.member.readable = false;
      },
    ],
    [
      "unconfined alias",
      ({ observed }) => {
        const probe = observed.vars[0];
        if (probe?.member) probe.member.aliasConfined = false;
      },
    ],
    [
      "substituted donor",
      ({ observed }) => {
        const probe = observed.code[0];
        if (probe?.member) probe.member.sha256 = "e".repeat(64);
      },
    ],
    [
      "wrong BIOS length",
      ({ observed }) => {
        observed.bios.size += 1;
      },
    ],
    [
      "alternate executable",
      ({ observed }) => {
        observed.alternateExecutable = true;
      },
    ],
    [
      "missing gate",
      ({ observed }) => {
        observed.gateCount = 0;
      },
    ],
    [
      "extra flash drive",
      ({ observed }) => {
        const store = observed.stores[0];
        if (store) observed.stores.push(structuredClone(store));
      },
    ],
    [
      "cross-node store",
      ({ observed }) => {
        const store = observed.stores[0];
        if (store) store.node = "other";
      },
    ],
    [
      "linked store",
      ({ observed }) => {
        const store = observed.stores[0];
        if (store) store.link = true;
      },
    ],
    [
      "competing writer",
      ({ observed }) => {
        const store = observed.stores[1];
        if (store) store.writers.push("other");
      },
    ],
    [
      "replaced successor VARS object",
      ({ expected, observed }) => {
        markSuccessor(expected, observed);
        const store = observed.stores[1];
        if (store) store.object = "replacement";
      },
    ],
    [
      "unverified predecessor history",
      ({ expected, observed }) => {
        markSuccessor(expected, observed);
        observed.previousVarsVerified = false;
      },
    ],
    [
      "changed successor CODE",
      ({ expected, observed }) => {
        markSuccessor(expected, observed);
        const store = observed.stores[0];
        if (store) store.sha256 = "f".repeat(64);
      },
    ],
    [
      "active predecessor",
      ({ expected, observed }) => {
        markSuccessor(expected, observed);
        observed.predecessorQuiesced = false;
      },
    ],
  ];
  it.each(faults)("refuses %s before handoff", (_name, mutate) => {
    const fixture = syntheticLaunch();
    mutate(fixture);
    const { expected } = fixture;
    const overrides: Record<string, string> = {
      "missing secure probe": "probe-order",
      "replaced successor VARS object": "vars-identity",
    };
    const reason = overrides[_name] ?? _name.toLowerCase().replaceAll(" ", "-");
    const phase = /probe|donor|package|alias/.test(_name)
      ? "probe"
      : /store|flash|writer|predecessor|successor|gate/.test(_name)
        ? "handoff"
        : "bundle";
    expect(checkLaunch(fixture.expected, fixture.observed)).toMatchObject({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase,
      reason,
      next: "stopped",
    });
  });
});

it("reports the first probe failure with the expected run and node", () => {
  const { expected, observed } = syntheticLaunch();
  observed.code.splice(4, 1);
  observed.gateCount = 0;
  expect(checkLaunch(expected, observed)).toMatchObject({
    kind: "refused",
    run: expected.run,
    target: expected.node,
    phase: "probe",
    reason: "probe-order",
    next: "stopped",
  });
});

describe("D2 independent bundle and VARS identity", () => {
  it("rejects a changed library despite the observed verification flag", () => {
    const { expected, observed } = syntheticLaunch();
    const library = observed.libraries[0];
    if (!library) throw new Error("synthetic library invariant");
    library.sha256 = "f".repeat(64);
    expect(checkLaunch(expected, observed)).toMatchObject({
      kind: "refused",
      phase: "bundle",
      run: expected.run,
      target: expected.node,
      reason: "library-pin",
      next: "stopped",
    });
  });
  it("rejects coordinated replacement of current and claimed previous VARS identities", () => {
    const { expected, observed } = syntheticLaunch();
    const vars = observed.stores[1];
    if (!vars) throw new Error("synthetic VARS invariant");
    markSuccessor(expected, observed);
    vars.object = "replacement";
    observed.previousVarsObject = "replacement";
    expect(checkLaunch(expected, observed)).toMatchObject({
      kind: "refused",
      phase: "handoff",
      run: expected.run,
      target: expected.node,
      reason: "vars-identity",
      next: "stopped",
    });
  });
  it.each([true, false])("fresh reset requires independent authorization (%s)", (authorized) => {
    const { expected, observed } = syntheticLaunch();
    expected.freshResetAuthorized = authorized;
    markSuccessor(expected, observed);
    observed.resetAuthorized = true;
    const vars = observed.stores[1];
    if (!vars) throw new Error("synthetic VARS invariant");
    vars.object = "fresh-vars";
    vars.writers = ["provisioner"];
    observed.previousVarsObject = "fresh-vars";
    const decision = checkLaunch(expected, observed);
    const wanted = authorized
      ? {
          kind: "admit",
          synthetic: true,
          run: expected.run,
          target: expected.node,
          phase: "handoff",
          next: "handoff",
        }
      : {
          kind: "refused",
          synthetic: true,
          phase: "handoff",
          run: expected.run,
          target: expected.node,
          reason: "reset-unauthorized",
          next: "stopped",
        };
    expect(decision).toEqual(wanted);
  });
});

it("rejects replaced executable bytes even at the independently pinned path", () => {
  const { expected, observed } = syntheticLaunch();
  observed.executableContent.sha256 = "f".repeat(64);
  expect(checkLaunch(expected, observed)).toMatchObject({
    kind: "refused",
    synthetic: true,
    run: expected.run,
    target: expected.node,
    phase: "bundle",
    reason: "executable-pin",
    next: "stopped",
  });
});

describe("D2 ownership at synthetic launch consumption", () => {
  it("admits a current initial handoff with its matching receipt", () => {
    const { expected, observed } = syntheticLaunch();
    const receipt = launchReceipt(expected);
    expect(checkLaunchUnderTest(expected, observed, receipt)).toEqual({
      kind: "admit",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      next: "handoff",
    });
  });
  it("admits a current successor handoff with its matching receipt", () => {
    const { expected, observed } = syntheticLaunch();
    markSuccessor(expected, observed);
    const receipt = launchReceipt(expected);
    expect(checkLaunchUnderTest(expected, observed, receipt)).toEqual({
      kind: "admit",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      next: "handoff",
    });
  });
  it.each(["run", "target", "owner"] as const)("refuses a receipt replayed across %s", (fault) => {
    const { expected, observed } = syntheticLaunch();
    const receipt = launchReceipt(expected);
    if (fault === "run") expected.run = "run-new";
    if (fault === "target") receipt.target = "other-node";
    if (fault === "owner") expected.currentOwnerIncarnation = "owner-b:2";
    expect(checkLaunchUnderTest(expected, observed, receipt)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      reason: `ownership-${fault}`,
      next: "stopped",
    });
  });
  it("refuses an initial observation and receipt at a trusted successor handoff", () => {
    const { expected, observed } = syntheticLaunch();
    const receipt = launchReceipt(expected);
    expected.handoffPhase = "successor";
    expect(observed.successor).toBe(false);
    expect(receipt.phase).toBe("initial");
    expect(checkLaunchUnderTest(expected, observed, receipt)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      reason: "ownership-phase",
      next: "stopped",
    });
  });
  it("refuses a launch with no current ownership receipt", () => {
    const { expected, observed } = syntheticLaunch();
    expect(checkLaunchUnderTest(expected, observed, undefined)).toEqual({
      kind: "refused",
      synthetic: true,
      run: expected.run,
      target: expected.node,
      phase: "handoff",
      reason: "ownership-missing",
      next: "stopped",
    });
  });
});

describe("D2 independently bound handoff provenance", () => {
  it.each(["run", "owner"] as const)(
    "accepts an unchanged handoff bound to its original %s",
    (_field) => {
      const { expected, observed } = syntheticLaunch();
      const receipt = launchReceipt(expected);
      expect(expected.handoffRun).toBe(expected.run);
      expect(expected.handoffOwnerIncarnation).toBe(expected.currentOwnerIncarnation);
      expect(checkLaunchUnderTest(expected, observed, receipt)).toEqual({
        kind: "admit",
        synthetic: true,
        run: expected.run,
        target: expected.node,
        phase: "handoff",
        next: "handoff",
      });
    },
  );
  it.each(["run", "owner"] as const)(
    "refuses coordinated relabeling of prior handoff %s",
    (field) => {
      const { expected, observed } = syntheticLaunch();
      const originalObservation = structuredClone(observed);
      const originalPins = structuredClone({
        executablePin: expected.executablePin,
        libraries: expected.libraries,
        bios: expected.biosSha256,
        code: expected.codeSha256,
        vars: expected.varsSha256,
        priorVarsObject: expected.priorVarsObject,
      });
      const priorRun = expected.handoffRun;
      const priorOwner = expected.handoffOwnerIncarnation;
      const receipt = launchReceipt(expected);
      if (field === "run") {
        expected.run = "run-2";
        receipt.run = expected.run;
        receipt.handoffRun = expected.run;
      }
      if (field === "owner") {
        expected.currentOwnerIncarnation = "owner-b:2";
        receipt.ownerIncarnation = expected.currentOwnerIncarnation;
        receipt.handoffOwnerIncarnation = expected.currentOwnerIncarnation;
      }
      expect(receipt.run).toBe(expected.run);
      expect(receipt.target).toBe(expected.node);
      expect(receipt.ownerIncarnation).toBe(expected.currentOwnerIncarnation);
      expect(receipt.handoffRun).toBe(expected.run);
      expect(receipt.handoffOwnerIncarnation).toBe(expected.currentOwnerIncarnation);
      expect(receipt.phase).toBe(expected.handoffPhase);
      expect(expected.handoffRun).toBe(priorRun);
      expect(expected.handoffOwnerIncarnation).toBe(priorOwner);
      expect(observed).toEqual(originalObservation);
      expect({
        executablePin: expected.executablePin,
        libraries: expected.libraries,
        bios: expected.biosSha256,
        code: expected.codeSha256,
        vars: expected.varsSha256,
        priorVarsObject: expected.priorVarsObject,
      }).toEqual(originalPins);
      expect(checkLaunchUnderTest(expected, observed, receipt)).toEqual({
        kind: "refused",
        synthetic: true,
        run: expected.run,
        target: expected.node,
        phase: "handoff",
        reason: `handoff-${field}`,
        next: "stopped",
      });
    },
  );
});
