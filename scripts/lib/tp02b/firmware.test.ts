import { describe, expect, it } from "vitest";
import { checkLaunch } from "./firmware";
import { syntheticLaunch } from "./synthetic";

describe("D2 synthetic firmware handoff", () => {
  it("admits only a complete pinned initial handoff", () => {
    const { expected, observed } = syntheticLaunch();
    expect(observed.code).toHaveLength(72);
    expect(observed.vars).toHaveLength(30);
    expect(checkLaunch(expected, observed)).toEqual({
      kind: "admit",
      synthetic: true,
      next: "handoff",
    });
  });
  it("accepts a successor with verified predecessor writes to the same VARS object", () => {
    const { expected, observed } = syntheticLaunch();
    observed.successor = true;
    const store = observed.stores[1];
    if (!store) throw new Error("synthetic VARS invariant");
    store.sha256 = "f".repeat(64);
    store.writers = ["predecessor"];
    expect(checkLaunch(expected, observed)).toEqual({
      kind: "admit",
      synthetic: true,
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
      ({ observed }) => {
        observed.successor = true;
        const store = observed.stores[1];
        if (store) store.object = "replacement";
      },
    ],
    [
      "unverified predecessor history",
      ({ observed }) => {
        observed.successor = true;
        observed.previousVarsVerified = false;
      },
    ],
    [
      "changed successor CODE",
      ({ observed }) => {
        observed.successor = true;
        const store = observed.stores[0];
        if (store) store.sha256 = "f".repeat(64);
      },
    ],
    [
      "active predecessor",
      ({ observed }) => {
        observed.successor = true;
        observed.predecessorQuiesced = false;
      },
    ],
  ];
  it.each(faults)("refuses %s before handoff", (_name, mutate) => {
    const fixture = syntheticLaunch();
    mutate(fixture);
    expect(checkLaunch(fixture.expected, fixture.observed)).toMatchObject({
      kind: "refused",
      synthetic: true,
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
    reason: "probe-order",
  });
});
