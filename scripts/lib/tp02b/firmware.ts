import { isDeepStrictEqual } from "node:util";
import { isRecord } from "../validation.ts";
import { exactFields } from "./trace-values.ts";

/** A synthetic probe records absence or a complete immutable package member. */
export interface FirmwareProbe {
  path: string;
  member: null | {
    canonicalPath: string;
    package: string;
    mode: number;
    size: number;
    sha256: string;
    readable: boolean;
    immutable: boolean;
    aliasConfined: boolean;
  };
}

/** Independently pinned bundle and donors for a simulated launch. */
export interface LaunchExpectation {
  run: string;
  currentOwnerIncarnation: string;
  /** Run independently bound to the previously observed handoff. */
  handoffRun: string;
  /** Owner incarnation independently bound to the previously observed handoff. */
  handoffOwnerIncarnation: string;
  handoffPhase: "initial" | "successor";
  executable: string;
  executablePin: { size: number; sha256: string };
  dataDirectory: string;
  libraries: { path: string; sha256: string; size: number }[];
  priorVarsObject: string;
  freshResetAuthorized: boolean;
  biosSha256: string;
  codeSha256: string;
  varsSha256: string;
  /** Invented immutable inventory, independently supplied from probe observations. */
  firmwareInventory: {
    approvedCodePath: string;
    approvedVarsPath: string;
    code: FirmwareProbe[];
    vars: FirmwareProbe[];
  };
  node: string;
  root: string;
}

/** A launch decision authorizes only a simulated transition. */
export type LaunchDecision =
  | { kind: "pending" }
  | {
      kind: "admit";
      synthetic: true;
      run: string;
      target: string;
      phase: "handoff";
      next: "handoff";
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      phase: string;
      next: "stopped";
    };

const prefixes = [
  "/usr/share/ovmf",
  "/usr/share/OVMF",
  "/usr/share/qemu",
  "/usr/share/ovmf/x64",
  "/opt/homebrew/share/qemu",
  "/run/libvirt/nix-ovmf",
];
const secureCode = [
  "OVMF_CODE_4M.secboot.fd",
  "OVMF_CODE.secboot.4m.fd",
  "OVMF_CODE.secboot.fd",
  "OVMF.secboot.fd",
  "edk2-x86_64-secure-code.fd",
  "ovmf-x86_64-ms-4m-code.bin",
];
const ordinaryCode = [
  "OVMF_CODE_4M.fd",
  "OVMF_CODE.4m.fd",
  "OVMF_CODE.fd",
  "OVMF.fd",
  "edk2-x86_64-code.fd",
  "ovmf-x86_64-4m-code.bin",
];
const vars = [
  "OVMF_VARS_4M.fd",
  "OVMF_VARS.4m.fd",
  "OVMF_VARS.fd",
  "edk2-i386-vars.fd",
  "ovmf-x86_64-4m-vars.bin",
];
const paths = (names: string[]) =>
  prefixes.flatMap((prefix) => names.map((name) => `${prefix}/${name}`));
const codePaths = [...paths(secureCode), ...paths(ordinaryCode)];
const varsPaths = paths(vars);
const digestPattern = /^[a-f0-9]{64}$/u;
const envelopeFields = [
  "executable",
  "executableContent",
  "librariesVerified",
  "libraries",
  "dataDirectory",
  "bios",
  "machine",
  "qemuVersion",
  "kvm",
  "nic",
  "share",
  "code",
  "vars",
  "gateCount",
  "alternateExecutable",
  "predecessorQuiesced",
  "stores",
  "successor",
  "previousVarsObject",
  "previousVarsVerified",
  "previousWriter",
  "resetAuthorized",
];

function isList(value: unknown): value is unknown[] {
  return Array.isArray(value);
}

function hasKeys(record: Record<string, unknown>, keys: readonly string[]): boolean {
  return (
    Object.keys(record).length === keys.length && keys.every((key) => Object.hasOwn(record, key))
  );
}

function isDigest(value: unknown): value is string {
  return typeof value === "string" && digestPattern.test(value);
}

function positiveSize(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function bundleMismatch(
  expected: LaunchExpectation,
  observed: Record<string, unknown>,
): string | undefined {
  if (!hasKeys(observed, envelopeFields)) return "unknown-envelope-field";
  if (observed.executable !== expected.executable || observed.alternateExecutable !== false)
    return "alternate-executable";
  if (
    !isDeepStrictEqual(observed.executableContent, expected.executablePin) ||
    !positiveSize(expected.executablePin.size) ||
    !isDigest(expected.executablePin.sha256)
  )
    return "executable-pin";
  if (observed.librariesVerified !== true) return "library-not-pinned";
  if (
    !isDeepStrictEqual(observed.libraries, expected.libraries) ||
    expected.libraries.some(({ size, sha256 }) => !positiveSize(size) || !isDigest(sha256))
  )
    return "library-pin";
  if (observed.dataDirectory !== expected.dataDirectory) return "wrong-data-directory";
  if (observed.nic !== false) return "nic-added";
  if (observed.share !== false) return "share-added";
  if (observed.machine !== "q35-10.0") return "wrong-machine";
  if (observed.qemuVersion !== "10.0.16") return "wrong-qemu-version";
  if (observed.kvm !== true) return "kvm-required";
  if (!isRecord(observed.bios) || observed.bios.size !== 262144) return "wrong-bios-length";
  if (
    !hasKeys(observed.bios, ["size", "sha256"]) ||
    observed.bios.sha256 !== expected.biosSha256 ||
    !isDigest(expected.biosSha256)
  )
    return "bios-pin";
  return undefined;
}

type ProbeResult = { size: number } | { reason: string };

function donor(expected: LaunchExpectation, probes: unknown, kind: "code" | "vars"): ProbeResult {
  const order = kind === "code" ? codePaths : varsPaths;
  const { firmwareInventory } = expected;
  const approvedPath =
    kind === "code" ? firmwareInventory.approvedCodePath : firmwareInventory.approvedVarsPath;
  const hash = kind === "code" ? expected.codeSha256 : expected.varsSha256;
  const inventory = new Map(firmwareInventory[kind].map((probe) => [probe.path, probe.member]));
  if (
    inventory.size !== firmwareInventory[kind].length ||
    [...inventory.keys()].some((path) => !order.includes(path))
  )
    return { reason: "probe-inventory" };
  if (!isList(probes)) return { reason: "probe-order" };
  if (probes.length > order.length) return { reason: "extra-probe" };
  if (probes.length < order.length)
    return { reason: kind === "vars" ? "missing-vars-probe" : "probe-order" };
  let selected: number | undefined;
  for (const [ordinal, path] of order.entries()) {
    const probe = probes[ordinal];
    if (!isRecord(probe) || !hasKeys(probe, ["path", "member"])) return { reason: "probe-order" };
    if (probe.path !== path) return { reason: "reordered-probes" };
    const member = probe.member;
    if (member === null) continue;
    if (
      !isRecord(member) ||
      !hasKeys(member, [
        "canonicalPath",
        "package",
        "mode",
        "size",
        "sha256",
        "readable",
        "immutable",
        "aliasConfined",
      ])
    )
      return { reason: "substituted-donor" };
    if (member.package !== "ovmf=2024.02-2ubuntu0.10") return { reason: "package-substitution" };
    if (member.immutable !== true || member.mode !== 0o444) return { reason: "mutable-donor" };
    if (member.aliasConfined !== true) return { reason: "unconfined-alias" };
    if (member.canonicalPath !== path) return { reason: "donor-canonical-path-substitution" };
    if (member.readable !== true) return { reason: "unreadable-donor" };
    if (!positiveSize(member.size) || !isDigest(member.sha256))
      return { reason: "substituted-donor" };
    if (selected === undefined) {
      if (
        path !== approvedPath ||
        (kind === "code" && !secureCode.some((name) => path.endsWith(`/${name}`)))
      )
        return { reason: `approved-${kind}` };
      if (member.sha256 !== hash) return { reason: "substituted-donor" };
      if (member.size !== inventory.get(path)?.size) return { reason: "donor-size" };
      selected = member.size;
    }
    if (!isDeepStrictEqual(member, inventory.get(path))) return { reason: "probe-inventory" };
  }
  return selected === undefined ? { reason: "missing-donor" } : { size: selected };
}

function storeMismatch(
  expected: LaunchExpectation,
  store: unknown,
  kind: "code" | "vars",
  size: number,
): string | undefined {
  if (
    !isRecord(store) ||
    !hasKeys(store, [
      "kind",
      "node",
      "root",
      "object",
      "size",
      "sha256",
      "link",
      "writers",
      "verifiedCopy",
    ]) ||
    store.kind !== kind ||
    typeof store.object !== "string" ||
    store.object.length === 0
  )
    return "flash-store";
  if (store.node !== expected.node) return "cross-node-store";
  if (store.root !== expected.root) return "wrong-store-root";
  if (store.link !== false) return "linked-store";
  if (store.verifiedCopy !== true) return "store-copy-not-verified";
  if (store.size !== size || !isDigest(store.sha256)) return "store-content";
  return undefined;
}

function handoffMismatch(
  expected: LaunchExpectation,
  observed: Record<string, unknown>,
  codeSize: number,
  varsSize: number,
): string | undefined {
  if (observed.gateCount !== 1) return "missing-gate";
  if (!isList(observed.stores) || observed.stores.length !== 2) return "extra-flash-drive";
  const [code, varsStore] = observed.stores;
  const mismatch =
    storeMismatch(expected, code, "code", codeSize) ??
    storeMismatch(expected, varsStore, "vars", varsSize);
  if (mismatch !== undefined) return mismatch;
  if (!isRecord(code) || !isRecord(varsStore)) return "flash-store";
  if (code.object === varsStore.object) return "store-identity-reused";
  if (observed.successor !== true && observed.successor !== false) return "successor-state";
  if (observed.resetAuthorized !== true && observed.resetAuthorized !== false)
    return "reset-unauthorized";
  if (observed.successor && observed.predecessorQuiesced !== true) return "active-predecessor";
  if (
    observed.successor &&
    (observed.previousVarsVerified !== true || observed.previousWriter !== "predecessor")
  )
    return "unverified-predecessor-history";
  if (code.sha256 !== expected.codeSha256)
    return observed.successor ? "changed-successor-code" : "store-content";
  if (observed.resetAuthorized && (!observed.successor || !expected.freshResetAuthorized))
    return "reset-unauthorized";
  if (observed.resetAuthorized) {
    if (
      varsStore.object === expected.priorVarsObject ||
      observed.previousVarsObject !== varsStore.object ||
      varsStore.sha256 !== expected.varsSha256
    )
      return "vars-identity";
  } else {
    if (
      varsStore.object !== expected.priorVarsObject ||
      (observed.successor && observed.previousVarsObject !== expected.priorVarsObject)
    )
      return "vars-identity";
    if (!observed.successor && varsStore.sha256 !== expected.varsSha256) return "store-content";
  }
  const varsWriter =
    observed.successor && !observed.resetAuthorized ? "predecessor" : "provisioner";
  if (
    !isDeepStrictEqual(code.writers, ["provisioner"]) ||
    !isDeepStrictEqual(varsStore.writers, [varsWriter])
  )
    return "competing-writer";
  return undefined;
}

function ownershipFailure(
  expected: LaunchExpectation,
  observed: Record<string, unknown>,
  receipt: unknown,
): string | undefined {
  if (!isRecord(receipt)) return "ownership-missing";
  if (
    !exactFields(receipt, [
      "run",
      "target",
      "ownerIncarnation",
      "phase",
      "handoffRun",
      "handoffOwnerIncarnation",
    ])
  )
    return "ownership-fields";
  if (receipt.run !== expected.run) return "ownership-run";
  if (receipt.target !== expected.node) return "ownership-target";
  if (receipt.ownerIncarnation !== expected.currentOwnerIncarnation) return "ownership-owner";
  if (
    receipt.phase !== expected.handoffPhase ||
    observed.successor !== (expected.handoffPhase === "successor")
  )
    return "ownership-phase";
  if (receipt.handoffRun !== expected.handoffRun || expected.handoffRun !== expected.run)
    return "handoff-run";
  if (
    receipt.handoffOwnerIncarnation !== expected.handoffOwnerIncarnation ||
    expected.handoffOwnerIncarnation !== expected.currentOwnerIncarnation
  )
    return "handoff-owner";
  return undefined;
}

/**
 * Check invented launch metadata against independently pinned identities.
 * The first failed bundle, probe or handoff check stops the synthetic transition.
 * No executable, firmware, filesystem object or process is opened.
 * The current handoff must match the independently recorded run, owner and phase.
 */
export function checkLaunch(
  expected: LaunchExpectation,
  observed: unknown,
  handoffReceipt: unknown,
): LaunchDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.node } as const;
  const refuse = (phase: string, reason: string): LaunchDecision => ({
    ...scope,
    kind: "refused",
    phase,
    reason,
    next: "stopped",
  });
  if (!isRecord(observed)) return refuse("bundle", "unknown-envelope-field");
  const bundleFailure = bundleMismatch(expected, observed);
  if (bundleFailure !== undefined) return refuse("bundle", bundleFailure);
  const code = donor(expected, observed.code, "code");
  if ("reason" in code) return refuse("probe", code.reason);
  const variables = donor(expected, observed.vars, "vars");
  if ("reason" in variables) return refuse("probe", variables.reason);
  const handoffFailure = handoffMismatch(expected, observed, code.size, variables.size);
  const failure = handoffFailure ?? ownershipFailure(expected, observed, handoffReceipt);
  return failure === undefined
    ? { ...scope, kind: "admit", phase: "handoff", next: "handoff" }
    : refuse("handoff", failure);
}
