import { createHash } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import { isRecord } from "../validation.ts";
import { exactFields } from "./trace-values.ts";

/** A descriptor edge retains media type even when its bytes are shared. */
export interface Descriptor {
  digest: string;
  size: number;
  mediaType: string;
  platform?: { os: string; architecture: string; variant?: string; features?: string[] };
  annotations?: Record<string, string>;
  urls?: string[];
}

/** A separately trusted root and the ordered relationships it authorizes. */
export interface RootLock {
  repository: string;
  tag: string;
  index: Descriptor;
  indexHttpType: string;
  indexDocumentType: string;
  children: Descriptor[];
  selectedOrdinal: number;
  manifest: Descriptor;
  manifestHttpType: string;
  manifestDocumentType: string;
  config: Descriptor;
  layers: Descriptor[];
}

/** Byte identity and content, never a reconstructed representation. */
export interface StoredObject {
  digest: string;
  bytes: Uint8Array;
  /** Optional synthetic byte stream emits extra zero bytes without allocating them. */
  virtual?: { advertisedBytes: number; generatedTailBytes: number };
}

/** A simulated repository query; this is data, not a server request. */
export interface RepositoryQuery {
  repository: string;
  reference: string;
  accept: string[];
}

/** Trusted expectations are supplied separately from observed untrusted data. */
export interface ClosureExpectation {
  run: string;
  target: string;
  currentOwnerIncarnation: string;
  snapshotId: string;
  /** Run independently recorded when this snapshot was verified. */
  snapshotRun: string;
  snapshotOwnerIncarnation: string;
  roots: RootLock[];
  expandedReferences: string[];
  queries: RepositoryQuery[];
}

/** Synthetic decision; pending means that the contract stub is unimplemented. */
export type ClosureDecision =
  | { kind: "pending" }
  | {
      kind: "verified";
      synthetic: true;
      run: string;
      target: string;
      phase: "closure";
      served: string[];
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      reason: string;
      phase: string;
      served: [];
    };

/** Logical accounting entry; declared lengths never allocate corresponding bytes. */
export interface ClosureSizeEntry {
  digest: string;
  declaredBytes: number;
}

/** The parser and accounting preflight has no serving authority. */
export type ClosureBoundsDecision =
  | { kind: "pending" }
  | {
      kind: "within-bounds";
      synthetic: true;
      run: string;
      target: string;
      phase: "metadata";
      distinctBytes: number;
    }
  | {
      kind: "refused";
      synthetic: true;
      run: string;
      target: string;
      phase: "metadata";
      reason: "depth" | "blob-size" | "store-size" | "invalid-size";
    };

/**
 * Check a fabricated document's nesting and declared deduplicated content budget.
 * Depth counts JSON containers, including the root. No declared size allocates data.
 */
export function checkClosureBounds(
  document: unknown,
  entries: unknown,
  context: { run: string; target: string },
): ClosureBoundsDecision {
  const result = withinDepth(document, 0) ? declaredSize(entries) : "depth";
  const scope = { ...context, synthetic: true, phase: "metadata" } as const;
  return typeof result === "number"
    ? { ...scope, kind: "within-bounds", distinctBytes: result }
    : { ...scope, kind: "refused", reason: result };
}

const MiB = 1024 * 1024;
const documentLimit = 256 * 1024;
const digestPattern = /^sha256:[a-f0-9]{64}$/u;
const decoder = new TextDecoder("utf-8", { fatal: true });

function isList(value: unknown): value is unknown[] {
  return Array.isArray(value);
}

function withinDepth(value: unknown, depth: number): boolean {
  if (isList(value)) return depth < 32 && value.every((item) => withinDepth(item, depth + 1));
  if (isRecord(value)) {
    return depth < 32 && Object.values(value).every((item) => withinDepth(item, depth + 1));
  }
  return true;
}

function isSize(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function declaredSize(entries: unknown): number | "invalid-size" | "blob-size" | "store-size" {
  if (!isList(entries)) return "invalid-size";
  const distinct = new Map<string, number>();
  let total = 0;
  for (const entry of entries) {
    if (
      !isRecord(entry) ||
      typeof entry.digest !== "string" ||
      !digestPattern.test(entry.digest) ||
      !isSize(entry.declaredBytes)
    )
      return "invalid-size";
    if (entry.declaredBytes > 512 * MiB) return "blob-size";
    const previous = distinct.get(entry.digest);
    if (previous !== undefined) {
      if (previous !== entry.declaredBytes) return "invalid-size";
      continue;
    }
    distinct.set(entry.digest, entry.declaredBytes);
    total += entry.declaredBytes;
    if (total > 1024 * MiB) return "store-size";
  }
  return total;
}

function rootMismatch(expected: RootLock, observed: unknown): string | undefined {
  if (
    !isRecord(observed) ||
    observed.repository !== expected.repository ||
    observed.tag !== expected.tag
  )
    return "root-set";
  if (!isDeepStrictEqual(observed.index, expected.index)) return "root-pin-changed";
  if (
    observed.indexDocumentType !== expected.indexDocumentType ||
    observed.manifestDocumentType !== expected.manifestDocumentType
  )
    return "document-media-conversion";
  if (
    observed.indexHttpType !== expected.indexHttpType ||
    observed.manifestHttpType !== expected.manifestHttpType
  )
    return "media-type-conversion";
  if (observed.selectedOrdinal !== expected.selectedOrdinal) return "selected-ordinal";
  if (!isList(observed.children) || observed.children.length !== expected.children.length)
    return "index-edges";
  for (const [ordinal, child] of expected.children.entries()) {
    const actual = observed.children[ordinal];
    if (!isRecord(actual) || actual.digest !== child.digest) return "reordered-index";
    if (!isDeepStrictEqual(actual.platform, child.platform)) return "platform-variant-changed";
    if (!isDeepStrictEqual(actual.annotations, child.annotations)) return "annotation-changed";
  }
  if (!isDeepStrictEqual(observed.children, expected.children)) return "index-edges";
  if (!isList(observed.layers) || observed.layers.length !== expected.layers.length)
    return "layer-edges";
  for (const [ordinal, layer] of expected.layers.entries()) {
    const actual = observed.layers[ordinal];
    if (!isRecord(actual) || actual.digest !== layer.digest) return "reordered-layers";
    if (actual.urls !== undefined) return "foreign-urls";
  }
  if (!isDeepStrictEqual(observed.config, expected.config)) {
    return isRecord(observed.config) && observed.config.size !== expected.config.size
      ? "changed-descriptor-size"
      : "config-edge";
  }
  if (!isDeepStrictEqual(observed.layers, expected.layers)) return "layer-edges";
  if (!isDeepStrictEqual(observed.manifest, expected.manifest)) return "manifest-edge";
  if (!isDeepStrictEqual(observed, expected)) return "root-fields";
  return undefined;
}

function validSelection(root: RootLock): boolean {
  const selected = root.children[root.selectedOrdinal];
  return (
    selected?.platform?.os === "linux" &&
    selected.platform.architecture === "amd64" &&
    root.children.filter(
      (edge) => edge.platform?.os === "linux" && edge.platform.architecture === "amd64",
    ).length === 1 &&
    selected.digest === root.manifest.digest &&
    selected.size === root.manifest.size &&
    selected.mediaType === root.manifest.mediaType
  );
}

function equalSet(actual: unknown, expected: ReadonlySet<string>): boolean {
  return (
    isList(actual) &&
    actual.length === expected.size &&
    new Set(actual).size === actual.length &&
    actual.every((value) => typeof value === "string" && expected.has(value))
  );
}

function materialized(root: RootLock): Descriptor[] {
  return [root.index, root.manifest, root.config, ...root.layers];
}

function verifyDocuments(
  roots: RootLock[],
  objects: ReadonlyMap<string, Record<string, unknown>>,
): string | undefined {
  const parse = (edge: Descriptor): unknown => {
    const object = objects.get(edge.digest);
    if (object === undefined || object.virtual !== undefined) return undefined;
    const bytes = object.bytes;
    if (!(bytes instanceof Uint8Array) || bytes.byteLength > documentLimit) return undefined;
    try {
      const document: unknown = JSON.parse(decoder.decode(bytes));
      return document;
    } catch {
      return undefined;
    }
  };
  for (const root of roots) {
    const index = parse(root.index);
    const manifest = parse(root.manifest);
    if (!withinDepth(index, 0) || !withinDepth(manifest, 0)) return "depth";
    if (
      !isRecord(index) ||
      index.schemaVersion !== 2 ||
      index.mediaType !== root.indexDocumentType ||
      !isDeepStrictEqual(index.manifests, root.children)
    )
      return "index-document";
    if (
      !isRecord(manifest) ||
      manifest.schemaVersion !== 2 ||
      manifest.mediaType !== root.manifestDocumentType ||
      !isDeepStrictEqual(manifest.config, root.config) ||
      !isDeepStrictEqual(manifest.layers, root.layers)
    )
      return "manifest-document";
  }
  return undefined;
}

function verifyContent(
  objects: ReadonlyMap<string, Record<string, unknown>>,
  sizes: ReadonlyMap<string, number>,
): { phase: "input" | "content"; reason: string } | undefined {
  let total = 0;
  const sources: { digest: string; bytes: Uint8Array; tail: number; advertised: unknown }[] = [];
  for (const [digest, object] of objects) {
    const bytes = object.bytes;
    const virtual = object.virtual;
    if (!(bytes instanceof Uint8Array)) return { phase: "content", reason: "content-size" };
    let tail = 0;
    if (virtual !== undefined) {
      if (
        !isRecord(virtual) ||
        Object.keys(virtual).length !== 2 ||
        !isSize(virtual.advertisedBytes) ||
        !isSize(virtual.generatedTailBytes)
      )
        return { phase: "content", reason: "content-size" };
      tail = virtual.generatedTailBytes;
    }
    total += bytes.byteLength + tail;
    if (total > 8 * MiB) return { phase: "input", reason: "input-limit" };
    sources.push({
      digest,
      bytes,
      tail,
      advertised: isRecord(virtual) ? virtual.advertisedBytes : undefined,
    });
  }
  const zeros = new Uint8Array(64 * 1024);
  for (const { digest, bytes, tail, advertised } of sources) {
    const size = bytes.byteLength + tail;
    if (sizes.get(digest) !== size || (advertised !== undefined && advertised !== size))
      return { phase: "content", reason: "content-size" };
    const hash = createHash("sha256").update(bytes);
    for (let remaining = tail; remaining > 0; remaining -= zeros.length)
      hash.update(zeros.subarray(0, Math.min(remaining, zeros.length)));
    if (digest !== `sha256:${hash.digest("hex")}`)
      return { phase: "content", reason: "changed-bytes" };
  }
  return undefined;
}

function queryClosure(
  expected: ClosureExpectation,
  responses: unknown,
): { served: string[] } | { reason: string } {
  const reachability = new Map<string, Set<string>>();
  const unselected = new Set<string>();
  for (const root of expected.roots) {
    const repository = reachability.get(root.repository) ?? new Set<string>();
    for (const object of materialized(root)) repository.add(object.digest);
    for (const [ordinal, child] of root.children.entries())
      if (ordinal !== root.selectedOrdinal) unselected.add(child.digest);
    reachability.set(root.repository, repository);
  }
  if (!isRecord(responses)) return { reason: "missing-reachable-response" };
  for (const [repository, allowed] of reachability) {
    if (!Object.hasOwn(responses, repository)) return { reason: "missing-reachable-response" };
    const actual = responses[repository];
    if (equalSet(actual, allowed)) continue;
    if (isList(actual)) {
      const extra = actual.find((value) => typeof value !== "string" || !allowed.has(value));
      if (extra !== undefined)
        return {
          reason:
            typeof extra === "string" && unselected.has(extra)
              ? "nonselected-content-served"
              : "cross-repository-reachability",
        };
    }
    return { reason: "missing-reachable-response" };
  }
  if (Object.keys(responses).length !== reachability.size)
    return { reason: "cross-repository-reachability" };
  const served: string[] = [];
  for (const query of expected.queries) {
    const candidates = expected.roots.filter((root) => root.repository === query.repository);
    if (candidates.length === 0) return { reason: "unknown-repository-query" };
    const tag = candidates.find((root) => root.tag === query.reference);
    const index = tag ?? candidates.find((root) => root.index.digest === query.reference);
    const manifest = candidates.find((root) => root.manifest.digest === query.reference);
    const mediaType = index?.indexHttpType ?? manifest?.manifestHttpType;
    const digest = index?.index.digest ?? manifest?.manifest.digest;
    if (digest === undefined) return { reason: "unknown-reference-query" };
    if (mediaType === undefined || !query.accept.includes(mediaType))
      return { reason: "unacceptable-representation" };
    served.push(digest);
  }
  return { served };
}

function ownershipFailure(expected: ClosureExpectation, receipt: unknown): string | undefined {
  if (!isRecord(receipt)) return "ownership-missing";
  if (
    !exactFields(receipt, [
      "run",
      "target",
      "ownerIncarnation",
      "phase",
      "snapshotId",
      "snapshotRun",
      "snapshotOwnerIncarnation",
    ])
  )
    return "ownership-fields";
  if (receipt.run !== expected.run) return "ownership-run";
  if (receipt.target !== expected.target) return "ownership-target";
  if (receipt.ownerIncarnation !== expected.currentOwnerIncarnation) return "ownership-owner";
  if (receipt.phase !== "consume") return "ownership-phase";
  if (receipt.snapshotId !== expected.snapshotId) return "snapshot-id";
  if (receipt.snapshotRun !== expected.snapshotRun || expected.snapshotRun !== expected.run)
    return "snapshot-run";
  if (
    receipt.snapshotOwnerIncarnation !== expected.snapshotOwnerIncarnation ||
    expected.snapshotOwnerIncarnation !== expected.currentOwnerIncarnation
  )
    return "snapshot-owner";
  return undefined;
}

/**
 * Validate original in-memory documents, content and simulated query reachability.
 * Declared budgets are checked before reading any blob byte source. A refusal
 * carries the first failing phase and never retains a partial serving decision.
 * The receipt must name the current owner and the independently pinned snapshot.
 */
export function verifyClosure(
  expected: ClosureExpectation,
  observed: unknown,
  consumptionReceipt: unknown,
): ClosureDecision {
  const scope = { synthetic: true, run: expected.run, target: expected.target } as const;
  const refuse = (phase: string, reason: string): ClosureDecision => ({
    ...scope,
    kind: "refused",
    phase,
    reason,
    served: [],
  });
  const ownership = ownershipFailure(expected, consumptionReceipt);
  if (ownership !== undefined) return refuse("content", ownership);
  if (
    !isRecord(observed) ||
    Object.keys(observed).length !== 3 ||
    !["roots", "objects", "responses"].every((key) => Object.hasOwn(observed, key))
  )
    return refuse("metadata", "extra-envelope-field");
  if (!isList(observed.roots) || observed.roots.length !== expected.roots.length)
    return refuse("metadata", "root-set");
  const references = new Set<string>();
  for (const [ordinal, root] of expected.roots.entries()) {
    const reason = rootMismatch(root, observed.roots[ordinal]);
    if (reason !== undefined) return refuse("metadata", reason);
    if (!validSelection(root)) return refuse("metadata", "selected-ordinal");
    const reference = `${root.repository}:${root.tag}`;
    if (references.has(reference)) return refuse("metadata", "root-set");
    references.add(reference);
    if ([...materialized(root), ...root.children].some((edge) => edge.urls !== undefined))
      return refuse("metadata", "foreign-urls");
    if (root.index.size > documentLimit || root.manifest.size > documentLimit)
      return refuse("metadata", "document-size");
  }
  if (!equalSet(expected.expandedReferences, references))
    return refuse(
      "metadata",
      expected.expandedReferences.some((ref) => !references.has(ref))
        ? "extra-ref"
        : "missing-expanded-ref",
    );
  const entries = expected.roots
    .flatMap(materialized)
    .map(({ digest, size }) => ({ digest, declaredBytes: size }));
  const budget = declaredSize(entries);
  if (typeof budget !== "number") return refuse("metadata", budget);
  const sizes = new Map(entries.map(({ digest, declaredBytes }) => [digest, declaredBytes]));
  if (!isList(observed.objects)) return refuse("content", "missing-object");
  if (observed.objects.length > sizes.size) return refuse("content", "extra-object");
  const objects = new Map<string, Record<string, unknown>>();
  for (const object of observed.objects) {
    if (
      !isRecord(object) ||
      !Object.hasOwn(object, "bytes") ||
      Object.keys(object).some((key) => key !== "digest" && key !== "bytes" && key !== "virtual") ||
      typeof object.digest !== "string" ||
      !sizes.has(object.digest) ||
      objects.has(object.digest)
    )
      return refuse("content", "extra-object");
    objects.set(object.digest, object);
  }
  if (objects.size !== sizes.size) return refuse("content", "missing-object");
  try {
    const documentFailure = verifyDocuments(expected.roots, objects);
    if (documentFailure !== undefined) return refuse("metadata", documentFailure);
    const failure = verifyContent(objects, sizes);
    if (failure !== undefined) return refuse(failure.phase, failure.reason);
  } catch {
    return refuse("content", "unreadable-object");
  }
  try {
    const query = queryClosure(expected, observed.responses);
    if ("reason" in query) return refuse("query", query.reason);
    // Reading the observed responses can invalidate the bytes checked earlier.
    const changed = verifyContent(objects, sizes);
    if (changed !== undefined) return refuse("content", "snapshot-changed");
    const owner = ownershipFailure(expected, consumptionReceipt);
    if (owner !== undefined) return refuse("content", owner);
    return { ...scope, kind: "verified", phase: "closure", served: query.served };
  } catch {
    return refuse("content", "snapshot-changed");
  }
}
