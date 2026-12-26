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
  roots: RootLock[];
  expandedReferences: string[];
  queries: RepositoryQuery[];
}

/** Synthetic decision; pending means that the contract stub is unimplemented. */
export type ClosureDecision =
  | { kind: "pending" }
  | { kind: "verified"; synthetic: true; served: string[] }
  | { kind: "refused"; synthetic: true; run: string; target: string; reason: string; served: [] };

/**
 * Validate original in-memory documents, content and simulated query reachability.
 * Inputs are untrusted; this stub never reads files, serves bytes or accesses a network.
 */
export function verifyClosure(_expected: ClosureExpectation, _observed: unknown): ClosureDecision {
  return { kind: "pending" };
}

/** Logical accounting entry; declared lengths never allocate corresponding bytes. */
export interface ClosureSizeEntry {
  digest: string;
  declaredBytes: number;
}

/** The parser and accounting preflight has no serving authority. */
export type ClosureBoundsDecision =
  | { kind: "pending" }
  | { kind: "within-bounds"; synthetic: true; distinctBytes: number }
  | {
      kind: "refused";
      synthetic: true;
      reason: "depth" | "blob-size" | "store-size" | "invalid-size";
    };

/**
 * Check a fabricated document's nesting and declared deduplicated content budget.
 * Depth counts JSON containers, including the root. No declared size allocates data.
 */
export function checkClosureBounds(_document: unknown, _entries: unknown): ClosureBoundsDecision {
  return { kind: "pending" };
}
