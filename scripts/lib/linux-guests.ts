/** Identifiers of the only desktop fixtures permitted by TP05. */
export type GuestId = "bronzepilot-tp05-ubuntu-2204" | "bronzepilot-tp05-fedora";

/** A pinned image record; URLs and digests are public metadata, never credentials. */
export interface GuestImage {
  id: GuestId;
  distribution: "ubuntu" | "fedora";
  version: string;
  architecture: "x86_64";
  imageUrl: string;
  checksumUrl: string;
  retrievedAt: string;
  bytes: number;
  format: "qcow2";
  sha256: string;
}

/** Manifest whose source and image identity must be validated before any side effect. */
export interface GuestManifest {
  schemaVersion: 1;
  images: GuestImage[];
}

/** Complete private guest proof bound to a single invocation; no marker contents are retained. */
export interface GuestReport {
  nonce: string;
  id: GuestId;
  distribution: "ubuntu" | "fedora";
  architecture: string;
  uid: number;
  local: boolean;
  graphical: boolean;
  display: boolean;
  bus: boolean;
  vaultStore: boolean;
  vaultCompare: boolean;
  vaultDelete: boolean;
  vaultAbsent: boolean;
  devToolsAbsent: boolean;
  productAbsent: boolean;
}

/** Observations supplied by the adapter and validated before the runner advances. */
export interface GuestObservations {
  manifest: unknown;
  reservationAvailable: boolean;
  safeRunDirectory: boolean;
  imageBytes: number;
  imageSha256: string;
  redirectUrl: string;
  backingFiles: string[];
  report: unknown;
  childStatus: number;
  overflow: boolean;
  failure: string | null;
  cleanupFailure: boolean;
  signal: "INT" | "TERM" | null;
}

/** Operations on resources owned by one run; an adapter performs each operation at most once. */
export type GuestOperation =
  | "acquisition"
  | "overlay"
  | "launch"
  | "boot"
  | "probe"
  | "shutdown"
  | "reap"
  | "remove-assets"
  | "verify-restoration"
  | "release-ownership";

/**
 * Owns fixture resources and records observations before each operation returns.
 * Acquisition verifies a standalone base. Overlay creation must be exclusive,
 * verify its backing link, and refresh the base observations before launch.
 * Boot and probe may read from the owned child but cannot acquire or mutate host assets.
 * Check base integrity before removal. Release preparation cannot publish a final release.
 * If an operation misses its deadline, retain ownership of unresolved effects.
 */
export interface GuestPorts {
  observations: GuestObservations;
  nonce: string;
  perform(operation: GuestOperation, signal: AbortSignal): Promise<void>;
}

/** Result exposes safe stage, status and restoration outcome without guest secrets. */
export interface GuestResult {
  status: number;
  stage: string;
  cleanupOk: boolean;
  diagnostic: string;
  ownership: "no-claim" | "retain" | "release-authorized";
}

/** Validate a manifest before any effects. */
export function parseGuestManifest(_value: unknown): GuestManifest {
  throw new Error("Contract stub: manifest validation");
}

/** Parse exactly one allowlisted target. */
export function parseGuestArgs(_argv: string[]): GuestId {
  throw new Error("Contract stub: argument validation");
}

/** Validate invocation-bound guest proof. */
export function validateGuestReport(
  _value: unknown,
  _nonce: string,
  _id: GuestId,
): asserts _value is GuestReport {
  throw new Error("Contract stub: report validation");
}

/** Run one owned lifecycle and return its terminal ownership disposition. */
export async function runGuest(
  _id: GuestId,
  _ports: GuestPorts,
  _signal: AbortSignal,
): Promise<GuestResult> {
  throw new Error("Contract stub: guest lifecycle");
}
