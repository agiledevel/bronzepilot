import { createHash } from "node:crypto";
import type { ClosureExpectation, Descriptor, RootLock, StoredObject } from "./oci";
import type { FirmwareProbe, LaunchExpectation } from "./firmware";
import type { ReceiptExpectation, ScenarioBindings } from "./receipts";

const encoder = new TextEncoder();
const dockerIndex = "application/vnd.docker.distribution.manifest.list.v2+json";
const dockerManifest = "application/vnd.docker.distribution.manifest.v2+json";
const ociIndex = "application/vnd.oci.image.index.v1+json";
const ociManifest = "application/vnd.oci.image.manifest.v1+json";
const dockerLayer = "application/vnd.docker.image.rootfs.diff.tar.gzip";
const ociLayer = "application/vnd.oci.image.layer.v1.tar+gzip";

/** Compute an identity for invented bytes; this is not upstream metadata. */
export function syntheticDigest(bytes: Uint8Array): string {
  return `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
}

function object(value: string): StoredObject {
  const bytes = encoder.encode(value);
  return { digest: syntheticDigest(bytes), bytes };
}

function edge(
  value: StoredObject,
  mediaType: string,
  declaredSize = value.virtual?.advertisedBytes ?? value.bytes.length,
): Descriptor {
  return { digest: value.digest, size: declaredSize, mediaType };
}

/** Builds an independent synthetic graph with the reviewed graph's edge counts. */
export function syntheticClosure(
  firstBlobBytes?: Uint8Array,
  blobSizes?: Record<number, number>,
  generatedTailBytes = 0,
): {
  expected: ClosureExpectation;
  observed: { roots: RootLock[]; objects: StoredObject[]; responses: Record<string, string[]> };
} {
  const blobs = Array.from({ length: 76 }, (_, n) => object(`invented-blob-${n}`));
  if (firstBlobBytes) {
    if (generatedTailBytes > 0) {
      const emitted = new Uint8Array(firstBlobBytes.length + generatedTailBytes);
      emitted.set(firstBlobBytes);
      blobs[0] = {
        digest: syntheticDigest(emitted),
        bytes: firstBlobBytes,
        virtual: { advertisedBytes: emitted.length, generatedTailBytes },
      };
    } else blobs[0] = { digest: syntheticDigest(firstBlobBytes), bytes: firstBlobBytes };
  }
  const roots: RootLock[] = [];
  const objects: StoredObject[] = [...blobs];
  const responses: Record<string, string[]> = {};
  let position = 0;
  for (let n = 0; n < 11; n += 1) {
    const manifestType = n < 6 || n === 10 ? dockerManifest : ociManifest;
    const indexType = n < 6 ? dockerIndex : ociIndex;
    const configObject = blobs[n];
    if (!configObject) throw new Error("synthetic blob invariant");
    const config = edge(configObject, "application/vnd.synthetic.config+json", blobSizes?.[n]);
    const layers: Descriptor[] = [];
    const count = n < 7 ? 10 : 9;
    for (let layer = 0; layer < count; layer += 1) {
      const blobIndex =
        position < 60 ? position : position < 72 ? position - 60 : 60 + ((position - 72) % 16);
      const blob = blobs[blobIndex];
      if (!blob) throw new Error("synthetic blob invariant");
      layers.push(edge(blob, n < 6 ? dockerLayer : ociLayer, blobSizes?.[blobIndex]));
      position += 1;
    }
    const manifestObject = object(
      JSON.stringify({ schemaVersion: 2, mediaType: manifestType, config, layers }),
    );
    const manifest = edge(manifestObject, manifestType);
    const selectedOrdinal = 2;
    const childCount = n < 2 ? 6 : 5;
    const children = Array.from({ length: childCount }, (_, child): Descriptor => {
      if (child === selectedOrdinal)
        return { ...manifest, platform: { os: "linux", architecture: "amd64" } };
      const other = object(`unmaterialized-${n}-${child}`);
      return {
        ...edge(other, manifestType),
        platform: { os: "linux", architecture: `other-${child}` },
        annotations: { synthetic: "true" },
      };
    });
    const indexObject = object(
      JSON.stringify({ schemaVersion: 2, mediaType: indexType, manifests: children }),
    );
    const root: RootLock = {
      repository: `example.test/repo-${n === 1 ? 0 : n}`,
      tag: `tag-${n}`,
      index: edge(indexObject, indexType),
      indexHttpType: indexType,
      indexDocumentType: indexType,
      children,
      selectedOrdinal,
      manifest,
      manifestHttpType: manifestType,
      manifestDocumentType: manifestType,
      config,
      layers,
    };
    roots.push(root);
    objects.push(indexObject, manifestObject);
    responses[root.repository] = [
      ...new Set([
        ...(responses[root.repository] ?? []),
        root.index.digest,
        root.manifest.digest,
        config.digest,
        ...layers.map((layer) => layer.digest),
      ]),
    ];
  }
  const expected: ClosureExpectation = {
    run: "run-1",
    target: "synthetic-closure",
    currentOwnerIncarnation: "owner-a:1",
    snapshotId: "snapshot-1",
    snapshotRun: "run-1",
    snapshotOwnerIncarnation: "owner-a:1",
    roots: structuredClone(roots),
    expandedReferences: roots.map((root) => `${root.repository}:${root.tag}`),
    queries: roots.flatMap((root) => [
      { repository: root.repository, reference: root.tag, accept: [root.indexHttpType] },
      {
        repository: root.repository,
        reference: root.manifest.digest,
        accept: [root.manifestHttpType],
      },
    ]),
  };
  return { expected, observed: { roots, objects, responses } };
}

/** Builds a small pinned source with a nonzero generated tail. */
export function syntheticVirtualClosure() {
  return syntheticClosure(new Uint8Array([3, 5, 7]), undefined, 4);
}

/** Builds a pinned JSON index with a controlled extension nesting depth. */
export function syntheticNestedClosure(depth: number) {
  const fixture = syntheticClosure();
  const root = fixture.observed.roots[0];
  if (!root) throw new Error("synthetic root invariant");
  const oldDigest = root.index.digest;
  const object = fixture.observed.objects.find((item) => item.digest === oldDigest);
  if (!object) throw new Error("synthetic index invariant");
  const original: unknown = JSON.parse(new TextDecoder().decode(object.bytes));
  if (typeof original !== "object" || original === null || Array.isArray(original))
    throw new Error("synthetic index shape invariant");
  let nested: unknown = "value";
  for (let level = 1; level < depth; level += 1) nested = [nested];
  const bytes = encoder.encode(JSON.stringify({ ...original, "x-synthetic": nested }));
  const digest = syntheticDigest(bytes);
  object.bytes = bytes;
  object.digest = digest;
  root.index.digest = digest;
  root.index.size = bytes.length;
  const expectedRoot = fixture.expected.roots[0];
  if (!expectedRoot) throw new Error("synthetic expected root invariant");
  expectedRoot.index = structuredClone(root.index);
  const responses = fixture.observed.responses[root.repository];
  if (!responses) throw new Error("synthetic repository invariant");
  const index = responses.indexOf(oldDigest);
  if (index < 0) throw new Error("synthetic response invariant");
  responses[index] = digest;
  return fixture;
}

/** Builds a pinned valid JSON index at an exact synthetic document byte size. */
export function syntheticIndexSize(size: number) {
  const fixture = syntheticClosure();
  const root = fixture.observed.roots[0];
  if (!root) throw new Error("synthetic root invariant");
  const oldDigest = root.index.digest;
  const object = fixture.observed.objects.find((item) => item.digest === oldDigest);
  if (!object) throw new Error("synthetic index invariant");
  const original: unknown = JSON.parse(new TextDecoder().decode(object.bytes));
  if (typeof original !== "object" || original === null || Array.isArray(original))
    throw new Error("synthetic index shape invariant");
  const empty = encoder.encode(JSON.stringify({ ...original, "x-synthetic": "" })).length;
  const bytes = encoder.encode(
    JSON.stringify({ ...original, "x-synthetic": "x".repeat(size - empty) }),
  );
  if (bytes.length !== size) throw new Error("synthetic document size invariant");
  const digest = syntheticDigest(bytes);
  object.bytes = bytes;
  object.digest = digest;
  root.index.digest = digest;
  root.index.size = bytes.length;
  const expectedRoot = fixture.expected.roots[0];
  if (!expectedRoot) throw new Error("synthetic expected root invariant");
  expectedRoot.index = structuredClone(root.index);
  const responses = fixture.observed.responses[root.repository];
  if (!responses) throw new Error("synthetic repository invariant");
  const index = responses.indexOf(oldDigest);
  if (index < 0) throw new Error("synthetic response invariant");
  responses[index] = digest;
  return fixture;
}

/** Builds independently pinned declared-size metadata and instruments invented blob reads. */
export function syntheticLogicalStore(extraBytes: number) {
  const half = 512 * 1024 * 1024;
  const sample = syntheticClosure(undefined, { 0: half, 1: half });
  const overhead = sample.observed.objects
    .slice(2)
    .reduce((sum, item) => sum + item.bytes.length, 0);
  const secondSize = half - overhead + extraBytes;
  const fixture = syntheticClosure(undefined, { 0: half, 1: secondSize });
  let reads = 0;
  for (const blob of fixture.observed.objects.slice(0, 76)) {
    const bytes = blob.bytes;
    Object.defineProperty(blob, "bytes", {
      enumerable: true,
      get() {
        reads += 1;
        return bytes;
      },
    });
  }
  return { ...fixture, blobReads: () => reads };
}

/** Builds independently pinned declared blob metadata and counts actual blob reads. */
export function syntheticDeclaredBlob(size: number) {
  const fixture = syntheticClosure(undefined, { 0: size });
  let reads = 0;
  for (const blob of fixture.observed.objects.slice(0, 76)) {
    const bytes = blob.bytes;
    Object.defineProperty(blob, "bytes", {
      enumerable: true,
      get() {
        reads += 1;
        return bytes;
      },
    });
  }
  return { ...fixture, blobReads: () => reads };
}

/** Builds an exactly 8 MiB materialized closure using invented blob bytes. */
export function syntheticInputCap() {
  const sampleLength = 1024 * 1024;
  const sample = syntheticClosure(new Uint8Array(sampleLength));
  const overhead =
    sample.observed.objects.reduce((sum, item) => sum + item.bytes.length, 0) - sampleLength;
  const blob = sample.observed.objects[0];
  if (!blob) throw new Error("synthetic blob invariant");
  blob.bytes = new Uint8Array();
  const targetLength = 8 * 1024 * 1024 - overhead;
  const fixture = syntheticClosure(new Uint8Array(targetLength));
  return fixture;
}

const prefixes = [
  "/usr/share/ovmf",
  "/usr/share/OVMF",
  "/usr/share/qemu",
  "/usr/share/ovmf/x64",
  "/opt/homebrew/share/qemu",
  "/run/libvirt/nix-ovmf",
];
const secure = [
  "OVMF_CODE_4M.secboot.fd",
  "OVMF_CODE.secboot.4m.fd",
  "OVMF_CODE.secboot.fd",
  "OVMF.secboot.fd",
  "edk2-x86_64-secure-code.fd",
  "ovmf-x86_64-ms-4m-code.bin",
];
const ordinary = [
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

function probes(names: string[]): FirmwareProbe[] {
  return prefixes.flatMap((prefix) =>
    names.map((name) => ({ path: `${prefix}/${name}`, member: null })),
  );
}

/** Builds invented firmware metadata with complete probe tables and two owned stores. */
export function syntheticLaunch() {
  const expected: LaunchExpectation = {
    run: "run-1",
    currentOwnerIncarnation: "owner-a:1",
    handoffRun: "run-1",
    handoffOwnerIncarnation: "owner-a:1",
    handoffPhase: "initial",
    executable: "/synthetic/qemu-system-x86_64",
    executablePin: { size: 1024, sha256: "a".repeat(64) },
    libraries: [{ path: "/synthetic/lib/qemu.so", sha256: "e".repeat(64), size: 128 }],
    priorVarsObject: "vars-1",
    freshResetAuthorized: false,
    dataDirectory: "/synthetic/share",
    biosSha256: "b".repeat(64),
    codeSha256: "c".repeat(64),
    varsSha256: "d".repeat(64),
    firmwareInventory: {
      approvedCodePath: "/usr/share/ovmf/OVMF_CODE_4M.secboot.fd",
      approvedVarsPath: "/usr/share/ovmf/OVMF_VARS_4M.fd",
      code: [
        {
          path: "/usr/share/ovmf/OVMF_CODE_4M.secboot.fd",
          member: {
            canonicalPath: "/usr/share/ovmf/OVMF_CODE_4M.secboot.fd",
            package: "ovmf=2024.02-2ubuntu0.10",
            mode: 0o444,
            size: 4194304,
            sha256: "c".repeat(64),
            readable: true,
            immutable: true,
            aliasConfined: true,
          },
        },
      ],
      vars: [
        {
          path: "/usr/share/ovmf/OVMF_VARS_4M.fd",
          member: {
            canonicalPath: "/usr/share/ovmf/OVMF_VARS_4M.fd",
            package: "ovmf=2024.02-2ubuntu0.10",
            mode: 0o444,
            size: 4194304,
            sha256: "d".repeat(64),
            readable: true,
            immutable: true,
            aliasConfined: true,
          },
        },
      ],
    },
    node: "cp1",
    root: "/synthetic/cp1",
  };
  const code = [...probes(secure), ...probes(ordinary)];
  const variables = probes(vars);
  const member = (path: string, digest: string) => ({
    canonicalPath: path,
    package: "ovmf=2024.02-2ubuntu0.10",
    mode: 0o444,
    size: 4194304,
    sha256: digest,
    readable: true,
    immutable: true,
    aliasConfined: true,
  });
  const firstCode = code[0];
  const firstVars = variables[0];
  if (!firstCode || !firstVars) throw new Error("synthetic probe invariant");
  firstCode.member = member(firstCode.path, expected.codeSha256);
  firstVars.member = member(firstVars.path, expected.varsSha256);
  const observed = {
    executable: expected.executable,
    executableContent: structuredClone(expected.executablePin),
    librariesVerified: true,
    libraries: structuredClone(expected.libraries),
    dataDirectory: expected.dataDirectory,
    bios: { size: 262144, sha256: expected.biosSha256 },
    machine: "q35-10.0",
    qemuVersion: "10.0.16",
    kvm: true,
    nic: false,
    share: false,
    code,
    vars: variables,
    gateCount: 1,
    alternateExecutable: false,
    predecessorQuiesced: true,
    stores: [
      {
        kind: "code",
        node: expected.node,
        root: expected.root,
        object: "code-1",
        size: 4194304,
        sha256: expected.codeSha256,
        link: false,
        writers: ["provisioner"],
        verifiedCopy: true,
      },
      {
        kind: "vars",
        node: expected.node,
        root: expected.root,
        object: "vars-1",
        size: 4194304,
        sha256: expected.varsSha256,
        link: false,
        writers: ["provisioner"],
        verifiedCopy: true,
      },
    ],
    successor: false,
    previousVarsObject: "vars-1",
    previousVarsVerified: true,
    previousWriter: "predecessor",
    resetAuthorized: false,
  };
  return { expected, observed };
}

/** Creates a complete invented hold, release and new-incarnation trace. */
export function syntheticNode() {
  const expected = {
    run: "run-1",
    node: "cp1",
    role: "control-plane" as "control-plane" | "worker",
    address: "10.79.0.2",
    boot: "boot-1",
    launcher: "launcher-1",
    disk: "disk-1",
    media: "media-1",
    mac: "02:00:00:00:00:02",
    namespace: "net-1",
    bridge: 8,
    peer: 9,
    utcAnchorMs: 1_800_000_000_000,
    monotonicAnchorMs: 1000,
    certificateNotBeforeMs: 1_799_999_700_000,
    certificateNotAfterMs: 1_800_007_200_000,
  };
  const common = {
    mirror: "https://10.79.0.1:5000",
    hosts: ["factory.talos.dev", "ghcr.io", "registry.k8s.io"],
    mirrorPaths: { "factory.talos.dev": "/factory", "ghcr.io": "/ghcr", "registry.k8s.io": "/k8s" },
    role: "control-plane",
    timeTimeoutFallback: false,
    skipFallback: true,
    ca: "synthetic-ca",
    root: "synthetic-ca",
    san: "10.79.0.1",
    timeServer: "10.79.0.1",
    installer: "sha256:dd83f0d347dc1112cc396cd1307fed051422eb98cb0571fe7b52d9a4c607dbe1",
    legacyOverride: false,
    prefetch: false,
    externalDiscovery: false,
  };
  const trace = {
    identity: { ...expected, route: "10.79.0.0/24", lease: expected.address },
    held: { ...structuredClone(common), selector: "false" },
    released: { ...structuredClone(common), selector: 'disk.dev_path == "/dev/vda"' },
    stored: { ...structuredClone(common), selector: "false" },
    events: [
      { type: "blank-disk", boot: "boot-1", disk: "disk-1", count: 1 },
      { type: "apply-hold", boot: "boot-1" },
      { type: "pending", boot: "boot-1" },
      {
        type: "clock",
        boot: "boot-1",
        monotonicMs: 2000,
        utcMs: expected.utcAnchorMs + 1000,
        l1Ms: expected.utcAnchorMs + 1000,
        rtcMs: expected.utcAnchorMs + 1000,
        exchange: true,
      },
      { type: "trust", boot: "boot-1", resolver: true, talosIdentity: "cp1", contentBytes: 0 },
      { type: "durable-proof", boot: "boot-1" },
      { type: "installer-only", boot: "boot-1" },
      {
        type: "authenticated-release",
        boot: "boot-1",
        selector: 'disk.dev_path == "/dev/vda"',
        outcome: "applied",
      },
      { type: "reboot", boot: "boot-2", previousBoot: "boot-1" },
      {
        type: "rebind",
        boot: "boot-2",
        launcher: "launcher-1",
        disk: "disk-1",
        media: "media-1",
        mac: expected.mac,
        namespace: expected.namespace,
        bridge: expected.bridge,
        peer: expected.peer,
        lease: expected.address,
        firmware: true,
      },
      {
        type: "clock",
        boot: "boot-2",
        monotonicMs: 3000,
        utcMs: expected.utcAnchorMs + 2000,
        l1Ms: expected.utcAnchorMs + 2000,
        rtcMs: expected.utcAnchorMs + 2000,
        exchange: true,
      },
      { type: "trust", boot: "boot-2", resolver: true, talosIdentity: "cp1", contentBytes: 0 },
      { type: "normal-content", boot: "boot-2" },
    ],
  };
  return { expected, trace };
}

/** Builds a fabricated identity-bound socket sequence without accessing sockets. */
export function syntheticSocket() {
  const expected = {
    run: "run-1",
    invocation: "invocation-1",
    caller: "caller-1",
    harness: "harness-1",
    namespace: "net-1",
    bridge: 8,
  };
  const inspectArgs = [
    "-n",
    "ss",
    "-H",
    "-nt",
    "state",
    "established",
    "dst",
    "10.79.0.1",
    "dport",
    "=",
    ":6443",
  ];
  const resetArgs = [
    "-n",
    "ss",
    "-K",
    "state",
    "established",
    "dst",
    "10.79.0.1",
    "dport",
    "=",
    ":6443",
  ];
  const socket = {
    owner: expected.harness,
    process: "process-1",
    fd: "fd-3",
    inode: "18446744073709551600",
    local: "10.79.0.2:40000",
    remote: "10.79.0.1:6443",
    interface: 8,
    namespace: expected.namespace,
    state: "established",
    family: "ipv4",
    protocol: "tcp",
    cookie: [123, 456],
  };
  const trace = {
    phase: "watch",
    caller: expected.caller,
    harness: expected.harness,
    namespace: expected.namespace,
    bridge: expected.bridge,
    inspectArgs,
    resetArgs,
    inspected: [socket],
    sanitizedLines: 1,
    receipt: {
      run: expected.run,
      invocation: expected.invocation,
      issuedMs: 1000,
      consumedMs: 2000,
      uses: 1,
      identities: [structuredClone(socket)],
    },
    rechecked: [structuredClone(socket)],
    acknowledged: ["18446744073709551600"],
    acknowledgementDetails: [structuredClone(socket)],
    afterRecheckTransition: false,
    acknowledgementMs: 3000,
  };
  return { expected, trace };
}

/** Builds distinct fabricated socket identities and consistent receipts without socket access. */
export function syntheticSocketSet(count: number) {
  const fixture = syntheticSocket();
  const base = fixture.trace.inspected[0];
  if (!base) throw new Error("synthetic socket invariant");
  const sockets = Array.from({ length: count }, (_, index) => ({
    ...structuredClone(base),
    fd: `fd-${index + 3}`,
    inode: `${100000 + index}`,
    local: `10.79.0.2:${40000 + index}`,
    cookie: [123, index + 1],
  }));
  fixture.trace.inspected = structuredClone(sockets);
  fixture.trace.rechecked = structuredClone(sockets);
  fixture.trace.sanitizedLines = count;
  fixture.trace.acknowledged = sockets.map((socket) => socket.inode);
  fixture.trace.acknowledgementDetails = structuredClone(sockets);
  fixture.trace.receipt.identities = structuredClone(sockets);
  return { ...fixture, receiptIdentities: structuredClone(sockets) };
}

/** Invents one admitted attempt and orderly containment, with integer times. */
export function syntheticSupervisor() {
  const expected = {
    run: "run-1",
    boot: "boot-1",
    parent: "parent-1",
    process: "process-1",
    handle: "handle-1",
  };
  const trace = {
    loggingAvailable: true,
    phases: [
      ...["boot", "create", "bridge", "authenticated-readiness"].map((phase) => ({
        phase,
        node: "",
        action: "",
      })),
      ...["cp1", "cp2", "cp3", "worker"].flatMap((node) =>
        ["hold", "release"].map((action) => ({ phase: "apply", node, action })),
      ),
      ...["bootstrap", "export", "membership", "build", "harnesses"].map((phase) => ({
        phase,
        node: "",
        action: "",
      })),
    ].map((item, index) => ({ ...item, start: 10 + index * 2, end: 11 + index * 2 })),
    admission: {
      hostCpus: 16,
      allocatedCpus: 12,
      guestGiB: 20,
      reservedGiB: 24,
      headroomGiB: 8,
      nodes: 4,
      nodeCpus: 2,
      nodeGiB: 2,
      baseGiB: 96,
      copyGiB: 96,
      inputGiB: 24,
      scratchFreeGiB: 128,
    },
    events: [
      { type: "intent", at: 0, durable: true },
      { type: "create", at: 1 },
      { type: "parent-guard", at: 2, parent: "parent-1" },
      { type: "register", at: 3, process: "process-1", boot: "boot-1", handle: "handle-1" },
      { type: "armed", at: 4, durable: true },
      { type: "start", at: 5 },
      { type: "inspect", at: 6, executable: true, channels: 2, paused: true, inputs: true },
      { type: "continue", at: 7 },
      { type: "ready", at: 300 },
      { type: "stop-dispatch", at: 1000 },
      {
        type: "reprove",
        at: 1001,
        process: "process-1",
        boot: "boot-1",
        handle: "handle-1",
        writers: 1,
      },
      { type: "inner-destroy", at: 1002, doneAt: 1102 },
      { type: "terminate", at: 1103, doneAt: 1104 },
      { type: "survivor-observation", at: 1105, doneAt: 1106, survivors: 0 },
      { type: "powerdown", at: 1107, doneAt: 1108 },
      { type: "exit", at: 1109 },
      { type: "reap", at: 1110 },
      { type: "cleanup", at: 1111, doneAt: 1112, exact: true },
    ],
  };
  return { expected, trace };
}

interface SyntheticJournalRecord {
  sequence: number;
  type: string;
  path: string;
  run: string;
  durable: boolean;
  binding: ReceiptExpectation;
  nodeProofs: string[];
  previousHash: string;
  hash: string;
}

/** Re-hashes invented records after a deliberate non-hash fault mutation. */
export function hashSyntheticJournal(records: SyntheticJournalRecord[]): void {
  let previousHash = "genesis";
  for (const record of records) {
    record.previousHash = previousHash;
    record.hash = syntheticDigest(
      encoder.encode(
        JSON.stringify({
          sequence: record.sequence,
          type: record.type,
          path: record.path,
          run: record.run,
          durable: record.durable,
          binding: record.binding,
          nodeProofs: record.nodeProofs,
          previousHash,
        }),
      ),
    );
    previousHash = record.hash;
  }
}

/** Invents an ordered, privately committed CA and first operator request. */
export function syntheticReceipts() {
  const manifestBefore = {
    fixture: "synthetic",
    kubernetes: {
      server: "https://10.79.0.1:6443",
      certificateAuthoritySha256: "a".repeat(64),
      context: "admin",
    },
  };
  const expected = {
    run: "run-1",
    source: "a".repeat(40),
    base: "b".repeat(40),
    lockHash: "c".repeat(64),
    manifestHash: syntheticDigest(encoder.encode(JSON.stringify(manifestBefore))).slice(7),
    server: "https://10.79.0.1:6443",
    nodeProofs: ["cp1:boot-2-cp1", "cp2:boot-2-cp2", "cp3:boot-2-cp3", "worker:boot-2-worker"],
  };
  const trace = {
    binding: structuredClone(expected),
    nodeProofs: [...expected.nodeProofs],
    bootstrapCount: 1,
    bootstrapAuthenticated: true,
    export: {
      source: "talos",
      destinationAbsent: true,
      private: true,
      context: "admin",
      server: expected.server,
      talosCa: Buffer.from("synthetic-talos-ca").toString("base64"),
      kubernetesCa: Buffer.from("synthetic-kubernetes-ca").toString("base64"),
    },
    records: [
      { sequence: 1, type: "intent", run: expected.run, durable: true, previousHash: "", hash: "" },
      {
        sequence: 2,
        type: "temp-exclusive",
        run: expected.run,
        durable: true,
        previousHash: "",
        hash: "",
      },
      {
        sequence: 3,
        type: "temp-sync",
        run: expected.run,
        durable: true,
        previousHash: "",
        hash: "",
      },
      {
        sequence: 4,
        type: "original-recheck",
        run: expected.run,
        durable: true,
        previousHash: "",
        hash: "",
      },
      { sequence: 5, type: "rename", run: expected.run, durable: true, previousHash: "", hash: "" },
      {
        sequence: 6,
        type: "directory-sync",
        run: expected.run,
        durable: true,
        previousHash: "",
        hash: "",
      },
      { sequence: 7, type: "reread", run: expected.run, durable: true, previousHash: "", hash: "" },
      {
        sequence: 8,
        type: "receipt",
        run: expected.run,
        durable: true,
        previousHash: "",
        hash: "",
      },
      {
        sequence: 9,
        type: "version",
        run: expected.run,
        durable: true,
        previousHash: "",
        hash: "",
      },
    ].map((record) => ({
      ...record,
      path: record.type === "version" ? "/version" : "",
      binding: structuredClone(expected),
      nodeProofs: [...expected.nodeProofs],
    })),
    originalIdentity: { object: "manifest-1", hash: expected.manifestHash },
    recheckedIdentity: { object: "manifest-1", hash: expected.manifestHash },
    manifestBefore: structuredClone(manifestBefore),
    manifestAfter: {
      fixture: "synthetic",
      kubernetes: {
        server: expected.server,
        certificateAuthoritySha256: syntheticDigest(
          encoder.encode("synthetic-kubernetes-ca"),
        ).slice(7),
        context: "admin",
      },
    },
    seedBefore: "synthetic-seed",
    seedAfter: "synthetic-seed",
    link: false,
  };
  hashSyntheticJournal(trace.records);
  return { expected, trace };
}

/** Builds independently identified invented nodes for the integrated trace. */
export function syntheticNodes() {
  return [
    ["cp1", "10.79.0.2"],
    ["cp2", "10.79.0.3"],
    ["cp3", "10.79.0.4"],
    ["worker", "10.79.0.5"],
  ].map(([node, address], index) => {
    if (!node || !address) throw new Error("synthetic node invariant");
    const fixture = syntheticNode();
    const mac = `02:00:00:00:00:0${index + 2}`;
    const boot = `boot-1-${node}`;
    const launcher = `launcher-${node}`;
    const disk = `disk-${node}`;
    const media = `media-${node}`;
    const namespace = `net-${node}`;
    const peer = 10 + index;
    const role = node === "worker" ? "worker" : "control-plane";
    fixture.expected.role = role;
    fixture.trace.identity.role = role;
    fixture.trace.held.role = role;
    fixture.trace.released.role = role;
    fixture.trace.stored.role = role;
    Object.assign(fixture.expected, {
      node,
      address,
      mac,
      boot,
      launcher,
      disk,
      media,
      namespace,
      peer,
    });
    Object.assign(fixture.trace.identity, {
      node,
      address,
      lease: address,
      mac,
      boot,
      launcher,
      disk,
      media,
      namespace,
      peer,
    });
    for (const event of fixture.trace.events) {
      event.boot = event.boot === "boot-2" ? `boot-2-${node}` : boot;
      if (event.previousBoot !== undefined) event.previousBoot = boot;
      if (event.launcher !== undefined) event.launcher = launcher;
      if (event.disk !== undefined) event.disk = disk;
      if (event.media !== undefined) event.media = media;
      if (event.namespace !== undefined) event.namespace = namespace;
      if (event.peer !== undefined) event.peer = peer;
      if (event.talosIdentity !== undefined) event.talosIdentity = node;
      if (event.lease !== undefined) event.lease = address;
      if (event.mac !== undefined) event.mac = mac;
    }
    return fixture;
  });
}

/** Builds a bounded invented integrated outcome and publication sequence. */
export function syntheticScenario() {
  const { expected: receiptExpected, trace: receipt } = syntheticReceipts();
  const closure = syntheticClosure();
  const launch = syntheticLaunch();
  const nodes = syntheticNodes();
  const socket = syntheticSocket();
  const supervisor = syntheticSupervisor();
  const expected = {
    ...receiptExpected,
    closure: structuredClone(closure.expected),
    launch: structuredClone(launch.expected),
    nodes: nodes.map((item) => structuredClone(item.expected)),
    socket: structuredClone(socket.expected),
    supervisor: structuredClone(supervisor.expected),
    expectedUid: "uid-watch",
    evidencePhases: [
      "prepare",
      "boot",
      "create",
      "bridge",
      "ready",
      "hold",
      "clock",
      "trust",
      "release",
      "reboot",
      "bootstrap",
      "export",
      "manifest",
      "talos",
      "kubernetes",
      "inner-cleanup",
      "outer-cleanup",
    ],
  };
  const records = expected.evidencePhases.map((phase) => ({
    phase,
    run: expected.run,
    sanitized: true,
    source: expected.source,
    base: expected.base,
    lockHash: expected.lockHash,
    manifestHash: expected.manifestHash,
    message: `synthetic ${phase}`,
  }));
  const recordBytes = records.map((record) => encoder.encode(JSON.stringify(record)).length);
  const publication = [
    "exclusive",
    "write",
    "sync",
    "reread",
    "non-overwriting-rename",
    "directory-sync",
    "final-readback",
    "receipt",
  ];
  const receiptRecord = receipt.records.find((record) => record.type === "receipt");
  if (!receiptRecord) throw new Error("synthetic receipt invariant");
  const committed = {
    run: expected.run,
    target: expected.server,
    caFingerprint: receipt.manifestAfter.kubernetes.certificateAuthoritySha256,
    manifestDigest: syntheticDigest(encoder.encode(JSON.stringify(receipt.manifestAfter))),
    receiptHash: receiptRecord.hash,
    publicationDigest: syntheticDigest(encoder.encode(JSON.stringify(publication))),
  };
  const journal = encoder.encode(JSON.stringify({ records: receipt.records, committed }));
  const bindings: ScenarioBindings = {
    recoveryEvidence: {
      expectedProvider: "provider-1",
      providerState: "present",
      expectedInterface: "bridge:8:inc-1",
      observedInterface: "bridge:8:inc-1",
      innerDestroy: "completed",
    },
    writeEvidence: {
      targetDirectory: "directory-1",
      tempDirectory: "directory-1",
      writeResult: "ok",
    },
    closureReceipt: {
      run: closure.expected.run,
      target: closure.expected.target,
      ownerIncarnation: closure.expected.currentOwnerIncarnation,
      phase: "consume",
      snapshotId: closure.expected.snapshotId,
      snapshotRun: closure.expected.snapshotRun,
      snapshotOwnerIncarnation: closure.expected.snapshotOwnerIncarnation,
    },
    launchReceipt: {
      run: launch.expected.run,
      target: launch.expected.node,
      ownerIncarnation: launch.expected.currentOwnerIncarnation,
      phase: launch.expected.handoffPhase,
      handoffRun: launch.expected.handoffRun,
      handoffOwnerIncarnation: launch.expected.handoffOwnerIncarnation,
    },
    durableCommit: { ...committed, journalDigest: syntheticDigest(journal) },
  };
  const trace = {
    receipt,
    closure,
    launch,
    nodes,
    socket,
    supervisor,
    run: expected.run,
    lockHash: expected.lockHash,
    eventCount: 100,
    events: Array.from({ length: 100 }, (_, index) => `event-${index}`),
    recordBytes,
    totalEvidenceBytes: recordBytes.reduce((sum, size) => sum + size, 0),
    streamBytes: [1000, 1000],
    supervisorStreams: [new Uint8Array(1000), new Uint8Array(1000)],
    journalBytes: journal.length,
    journal,
    records,
    talosVersion: "v1.14.9",
    talos: [
      "reads_and_streams_the_allowlisted_fixture",
      "reads_with_a_reader_identity_and_denies_a_credential_without_the_probe_roles",
      "fails_closed_on_targets_and_authority_that_do_not_match",
      "fails_over_to_a_reachable_allowlisted_endpoint",
    ],
    kubernetesVersion: "v1.36.8",
    pods: Array.from({ length: 201 }, (_, n) => ({
      name: `synthetic-pod-${n}`,
      uid: `uid-${n}`,
      complete: true,
    })),
    watchRecovered: true,
    resumedUid: "uid-watch",
    expectedUid: "uid-watch",
    uidGuardedAbsence: true,
    innerCleanup: "orderly",
    outerContained: true,
    outerExited: true,
    outerReaped: true,
    outerCleanup: "complete",
    forcedDisposal: false,
    publication,
  };
  return { expected, trace, bindings };
}
