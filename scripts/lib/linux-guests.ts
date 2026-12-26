import { isRecord } from "./validation.ts";

/** Identifiers of the only desktop fixtures permitted by TP05. */
export type GuestId = "bronzepilot-tp05-ubuntu-2204" | "bronzepilot-tp05-fedora";

const ubuntuId = "bronzepilot-tp05-ubuntu-2204";
const fedoraId = "bronzepilot-tp05-fedora";
const imageLimit = 8 * 1024 ** 3;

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

function exactFields(value: Record<string, unknown>, fields: readonly string[]): boolean {
  return (
    Object.keys(value).length === fields.length && fields.every((key) => Object.hasOwn(value, key))
  );
}

function parseImage(value: unknown): GuestImage {
  if (
    !isRecord(value) ||
    !exactFields(value, [
      "id",
      "distribution",
      "version",
      "architecture",
      "imageUrl",
      "checksumUrl",
      "retrievedAt",
      "bytes",
      "format",
      "sha256",
    ])
  ) {
    throw new Error("Invalid image record");
  }

  const {
    id,
    distribution,
    version,
    architecture,
    imageUrl,
    checksumUrl,
    retrievedAt,
    bytes,
    format,
    sha256,
  } = value;
  if (
    (id !== ubuntuId && id !== fedoraId) ||
    (distribution !== "ubuntu" && distribution !== "fedora") ||
    architecture !== "x86_64" ||
    format !== "qcow2" ||
    typeof version !== "string" ||
    typeof imageUrl !== "string" ||
    typeof checksumUrl !== "string" ||
    typeof bytes !== "number" ||
    !Number.isSafeInteger(bytes) ||
    bytes < 1 ||
    bytes > imageLimit ||
    typeof sha256 !== "string" ||
    !/^[0-9a-f]{64}$/u.test(sha256) ||
    typeof retrievedAt !== "string" ||
    !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/u.test(retrievedAt)
  ) {
    throw new Error("Invalid image pin");
  }

  const timestamp = new Date(retrievedAt);
  if (
    !Number.isFinite(timestamp.getTime()) ||
    timestamp.toISOString() !== retrievedAt.replace(/Z$/u, ".000Z")
  ) {
    throw new Error("Invalid image retrieval date");
  }

  const ubuntu = id === ubuntuId;
  if (
    (ubuntu && (distribution !== "ubuntu" || version !== "22.04")) ||
    (!ubuntu && (distribution !== "fedora" || !/^[1-9][0-9]$/u.test(version)))
  ) {
    throw new Error("Invalid image distribution or release");
  }
  const source = ubuntu
    ? /^https:\/\/cloud-images\.ubuntu\.com\/releases\/(?:22\.04|jammy)\/release-\d{8}(?:\.\d+)?\//u
    : new RegExp(
        `^https://(?:dl|download)\\.fedoraproject\\.org/pub/fedora/linux/releases/${version}/Cloud/x86_64/images/`,
        "u",
      );
  const directory = source.exec(imageUrl)?.[0];
  if (
    !directory ||
    !checksumUrl.startsWith(directory) ||
    !(ubuntu ? /^[\w.-]+\.img$/u : /^[\w.-]+\.qcow2$/u).test(imageUrl.slice(directory.length)) ||
    !(ubuntu ? /^SHA256SUMS$/u : /^(?:[\w.-]+-)?CHECKSUM$/u).test(
      checksumUrl.slice(directory.length),
    )
  ) {
    throw new Error("Invalid official image or checksum location");
  }
  return {
    id,
    distribution,
    version,
    architecture,
    imageUrl,
    checksumUrl,
    retrievedAt,
    bytes,
    format,
    sha256,
  };
}

/** Parse both pinned images and reject malformed input before any fixture operation. */
export function parseGuestManifest(value: unknown): GuestManifest {
  if (
    !isRecord(value) ||
    !exactFields(value, ["schemaVersion", "images"]) ||
    value.schemaVersion !== 1 ||
    !Array.isArray(value.images) ||
    value.images.length !== 2
  ) {
    throw new Error("Expected a version 1 manifest with two images");
  }
  const first = parseImage(value.images[0]);
  const second = parseImage(value.images[1]);
  if (first.id === second.id) throw new Error("Expected one image for each fixture");
  return { schemaVersion: 1, images: [first, second] };
}

/** Parse exactly one guest ID or throw a safe usage error. */
export function parseGuestArgs(argv: string[]): GuestId {
  const [id] = argv;
  if (argv.length !== 1 || (id !== ubuntuId && id !== fedoraId)) {
    throw new Error("Expected exactly one allowlisted guest ID");
  }
  return id;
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

const requiredProof = [
  "local",
  "graphical",
  "display",
  "bus",
  "vaultStore",
  "vaultCompare",
  "vaultDelete",
  "vaultAbsent",
  "devToolsAbsent",
  "productAbsent",
] as const;

/** Require complete successful proof for this invocation without retaining diagnostic text. */
export function validateGuestReport(
  value: unknown,
  nonce: string,
  id: GuestId,
): asserts value is GuestReport {
  if (
    !isRecord(value) ||
    !exactFields(value, ["nonce", "id", "distribution", "architecture", "uid", ...requiredProof]) ||
    value.nonce !== nonce ||
    nonce.length === 0 ||
    value.id !== id ||
    value.distribution !== (id === ubuntuId ? "ubuntu" : "fedora") ||
    value.architecture !== "x86_64" ||
    typeof value.uid !== "number" ||
    !Number.isSafeInteger(value.uid) ||
    value.uid < 1 ||
    value.uid >= 0xffffffff ||
    !requiredProof.every((key) => value[key] === true)
  ) {
    throw new Error("Invalid or incomplete guest session proof");
  }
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
 * Reap confirms child exit only when it completes without a cleanup failure.
 * Check base integrity before removal. The release-ownership operation only
 * prepares release. It must not schedule or perform release, even after abort.
 * A missed deadline retains ownership of unresolved effects for recovery.
 */
export interface GuestPorts {
  observations: GuestObservations;
  nonce: string;
  perform(operation: GuestOperation, signal: AbortSignal): Promise<void>;
}

/** Safe status and cleanup outcome. Only release-authorized permits final release. */
export interface GuestResult {
  status: number;
  stage: string;
  cleanupOk: boolean;
  diagnostic: string;
  ownership: "no-claim" | "retain" | "release-authorized";
}

function cancellationStatus(reason: unknown): number {
  switch (reason) {
    case "INT":
    case "SIGINT":
      return 130;
    case "TERM":
    case "SIGTERM":
      return 143;
    default:
      return reason instanceof DOMException && reason.name === "TimeoutError" ? 124 : 0;
  }
}

const workDeadlines = {
  acquisition: 1_200_000,
  overlay: 60_000,
  launch: 60_000,
  boot: 1_800_000,
  probe: 120_000,
};
const cleanupBudgetMs = 120_000;

async function settledBeforeDeadline(
  completion: Promise<void>,
  signal: AbortSignal,
): Promise<boolean> {
  let interrupted: () => void = () => {};
  const deadline = new Promise<false>((resolve) => {
    interrupted = () => resolve(false);
  });
  signal.addEventListener("abort", interrupted, { once: true });
  if (signal.aborted) interrupted();
  try {
    return await Promise.race([deadline, completion.then(() => true as const)]);
  } finally {
    signal.removeEventListener("abort", interrupted);
  }
}

function verifyBase(observed: GuestObservations, image: GuestImage): void {
  if (
    observed.imageBytes !== image.bytes ||
    observed.imageSha256 !== image.sha256 ||
    observed.redirectUrl !== image.imageUrl ||
    observed.backingFiles.length !== 0
  ) {
    throw new Error("Image did not match its pin");
  }
}

/** Run one owned guest with cancellation; success requires valid proof and verified restoration. */
export async function runGuest(
  id: GuestId,
  ports: GuestPorts,
  signal: AbortSignal,
): Promise<GuestResult> {
  const { nonce } = ports;
  let stage = "preflight";
  let status = 0;
  let failureStage = stage;
  let cleanupStage: string | undefined;
  let ownership: GuestResult["ownership"] = "no-claim";
  let launched = false;
  let mutationPending = false;
  let pendingBoot: Promise<void> | undefined;
  const workSignal = AbortSignal.any([signal, AbortSignal.timeout(3_600_000)]);
  const interrupted = (observed: GuestObservations) =>
    signal.aborted ? cancellationStatus(signal.reason) || 1 : cancellationStatus(observed.signal);

  function recordStatus(code: number, at: string): void {
    if (status === 0 && code !== 0) {
      status = code;
      failureStage = at;
    }
  }

  function observe(at: GuestOperation, operationStatus = 0): GuestObservations {
    const observed = ports.observations;
    // The adapter may replace the whole record at the next operation boundary.
    if (observed.cleanupFailure) cleanupStage ??= at;
    const childStatus = launched ? observed.childStatus : 0;
    const overflowStatus = observed.failure === "hung-child" ? 124 : 1;
    const overflow = launched && observed.overflow ? overflowStatus : 0;
    recordStatus(interrupted(observed) || operationStatus || childStatus || overflow, at);
    return observed;
  }

  async function work(operation: keyof typeof workDeadlines): Promise<void> {
    stage = operation;
    const operationSignal = AbortSignal.any([
      workSignal,
      AbortSignal.timeout(workDeadlines[operation]),
    ]);
    try {
      operationSignal.throwIfAborted();
      if (operation === "launch") launched = true;
      const completion = ports.perform(operation, operationSignal);
      if (!(await settledBeforeDeadline(completion, operationSignal))) {
        // Boot may be transferring a verified socket. Stop the child first,
        // then wait for boot to relinquish that ownership before asset cleanup.
        if (operation === "boot")
          pendingBoot = completion.then(
            () => {},
            () => {},
          );
        else mutationPending = operation !== "probe";
      }
      operationSignal.throwIfAborted();
    } catch (error) {
      observe(operation, cancellationStatus(operationSignal.reason));
      recordStatus(1, operation);
      throw error;
    }
    observe(operation);
    if (status !== 0) throw new Error("Guest work failed");
  }
  try {
    workSignal.throwIfAborted();
    const observed = ports.observations;
    const image = parseGuestManifest(observed.manifest).images.find((entry) => entry.id === id);
    if (!image || !observed.reservationAvailable || !observed.safeRunDirectory) {
      throw new Error("Guest preflight failed");
    }

    ownership = "retain";
    if (observed.cleanupFailure) cleanupStage = stage;
    await work("acquisition");
    verifyBase(ports.observations, image);
    await work("overlay");
    verifyBase(ports.observations, image);
    await work("launch");
    await work("boot");
    await work("probe");
    const proof = observe("probe");
    if (status === 0) {
      if (proof.failure !== null) {
        recordStatus(proof.failure === "hung-child" ? 124 : 1, "probe");
      } else {
        validateGuestReport(proof.report, nonce, id);
      }
    }
  } catch {
    recordStatus(interrupted(ports.observations) || 1, stage);
  }

  if (mutationPending) {
    cleanupStage ??= stage;
  } else if (ownership !== "no-claim") {
    const cleanupDeadline = performance.now() + cleanupBudgetMs;
    const cleanupSignal = AbortSignal.timeout(cleanupBudgetMs);
    const withinCleanup = () => !cleanupSignal.aborted && performance.now() < cleanupDeadline;

    async function cleanup(operation: GuestOperation): Promise<boolean> {
      observe(operation);
      let completed = false;
      try {
        completed =
          withinCleanup() &&
          (await settledBeforeDeadline(ports.perform(operation, cleanupSignal), cleanupSignal));
      } catch {
        // Port errors may include private paths or diagnostics.
      }
      const observed = observe(operation);
      if (completed && withinCleanup() && !observed.cleanupFailure) return true;
      cleanupStage ??= operation;
      return false;
    }

    if (launched) await cleanup("shutdown");
    const reaped = !launched || (await cleanup("reap"));
    if (pendingBoot && !(await settledBeforeDeadline(pendingBoot, cleanupSignal))) {
      cleanupStage ??= "boot";
    } else {
      const removed =
        reaped && !observe("remove-assets").cleanupFailure && (await cleanup("remove-assets"));
      const restored = await cleanup("verify-restoration");
      if (removed && restored && !cleanupStage && !ports.observations.cleanupFailure) {
        const prepared = await cleanup("release-ownership");
        // Commit the terminal disposition in this turn, even if the abort timer
        // has not yet fired. The port can only prepare and never commits release.
        const observed = observe("release-ownership");
        if (
          ownership === "retain" &&
          prepared &&
          !cleanupStage &&
          !observed.cleanupFailure &&
          withinCleanup()
        ) {
          ownership = "release-authorized";
        } else {
          cleanupStage ??= "release-ownership";
        }
      }
    }
    if (ownership === "retain") cleanupStage ??= "verify-restoration";
    if (cleanupStage) recordStatus(1, cleanupStage);
  }
  return {
    status,
    stage: status === 0 ? "complete" : failureStage,
    cleanupOk: cleanupStage === undefined,
    diagnostic: cleanupStage
      ? `Guest cleanup incomplete at ${cleanupStage}`
      : status === 0
        ? ""
        : "Guest lifecycle failed",
    ownership,
  };
}
