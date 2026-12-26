/**
 * Pinned toolchain record and pure helpers for the developer bootstrap.
 *
 * The bootstrap script and the repository pins (`.node-version`,
 * `package.json#packageManager`, `rust-toolchain.toml`, `helper/go.mod`, the
 * protoc action, and the fixture manifests) must move together. This module is
 * the single place that knows the exact versions and published digests, so the
 * script and its tests cannot drift from each other.
 */

/** Toolchain versions the bootstrap provisions or verifies. */
export interface ToolchainPins {
  readonly node: string;
  readonly pnpm: string;
  readonly rust: string;
  readonly go: string;
  readonly protoc: string;
  readonly talosctl: string;
}

/** The recorded pins. Refresh them together with the files that `docs/dependencies.md` names. */
export const TOOLCHAIN_PINS = {
  node: "26.13.1",
  pnpm: "12.15.0",
  rust: "1.100.1",
  go: "1.27.5",
  protoc: "37.1",
  talosctl: "v1.14.9",
} as const satisfies ToolchainPins;

/** A host the bootstrap can provision without a platform-specific installer. */
export interface ToolPlatform {
  /** Node archive suffix, for example `linux-x64`. */
  readonly node: string;
  /** protoc archive suffix, for example `linux-x86_64`. */
  readonly protoc: string;
  /** talosctl asset suffix, for example `linux-amd64`. */
  readonly talosctl: string;
}

/** protoc archive digests published for the pinned release. Mirrors the CI action. */
export const PROTOC_SHA256: Readonly<Record<string, string>> = {
  "linux-x86_64": "46f17ec11a31c78aee697c1e588924b8a3c85d72ffbd10690f6b617a331e4bd8",
  "osx-aarch_64": "54960dc0dd71d714d653ec2050bd3f3b0e8393f4c3f174dffc89445e5cee601f",
  "osx-x86_64": "47eb86a5ea0eed207916b81534774ab046036a66c2678cc3c2310c41cda9c2ed",
  win64: "45c8ba4bd45cee831504da9a1bd410e5c50e3a48bf658553de5586071e7640c0",
};

/**
 * talosctl digests already verified against the pinned release's published
 * `sha256sum.txt`. Platforms without an entry are verified against that file at
 * download time instead of trusting a remembered value.
 */
export const TALOSCTL_SHA256: Readonly<Record<string, string>> = {
  "linux-amd64": "08a909d44f01b9e808734cef4d06c8968b98c4518af2a26f98bcbd21c7e112f8",
};

/** Exact talosctl asset lengths in bytes from the pinned release metadata. */
export const TALOSCTL_ASSET_BYTES: Readonly<Record<string, number>> = {
  "linux-amd64": 119_439_522,
  "darwin-amd64": 121_312_928,
  "darwin-arm64": 114_581_874,
};

/** Bound on one tool download, so a stalled server cannot hang a session. */
export const DOWNLOAD_TIMEOUT_MS = 600_000;

/** Per-tool download ceiling, in bytes. */
export const DOWNLOAD_LIMITS: Readonly<Record<string, number>> = {
  node: 300 * 1024 * 1024,
  protoc: 100 * 1024 * 1024,
  shasums: 2 * 1024 * 1024,
};

/** Maps the running host to the archive names upstream publishes, if supported. */
export function resolveToolPlatform(
  platform: NodeJS.Platform,
  arch: string,
): ToolPlatform | undefined {
  if (platform === "linux" && arch === "x64") {
    return { node: "linux-x64", protoc: "linux-x86_64", talosctl: "linux-amd64" };
  }
  if (platform === "darwin" && arch === "arm64") {
    return { node: "darwin-arm64", protoc: "osx-aarch_64", talosctl: "darwin-arm64" };
  }
  if (platform === "darwin" && arch === "x64") {
    return { node: "darwin-x64", protoc: "osx-x86_64", talosctl: "darwin-amd64" };
  }
  return undefined;
}

/** Node archive name for the pinned release and host. */
export function nodeArchiveName(nodeVersion: string, platform: ToolPlatform): string {
  const extension = platform.node.startsWith("linux") ? "tar.xz" : "tar.gz";
  return `node-v${nodeVersion}-${platform.node}.${extension}`;
}

/** protoc archive name for the pinned release and host. */
export function protocArchiveName(protocVersion: string, platform: ToolPlatform): string {
  return `protoc-${protocVersion}-${platform.protoc}.zip`;
}

/** Node release checksum index URL for the pinned release. */
export function nodeShasumsUrl(nodeVersion: string): string {
  return `https://nodejs.org/dist/v${nodeVersion}/SHASUMS256.txt`;
}

/** Node release archive URL for one archive name. */
export function nodeArchiveUrl(nodeVersion: string, archive: string): string {
  return `https://nodejs.org/dist/v${nodeVersion}/${archive}`;
}

/** protoc release archive URL for one archive name. */
export function protocArchiveUrl(protocVersion: string, archive: string): string {
  return `https://github.com/protocolbuffers/protobuf/releases/download/v${protocVersion}/${archive}`;
}

/** talosctl release asset URL for the pinned tag and host asset. */
export function talosctlUrl(talosctlVersion: string, asset: string): string {
  return `https://github.com/siderolabs/talos/releases/download/${talosctlVersion}/${asset}`;
}

/** Published checksum index for the pinned talosctl release. */
export function talosctlChecksumsUrl(talosctlVersion: string): string {
  return `https://github.com/siderolabs/talos/releases/download/${talosctlVersion}/sha256sum.txt`;
}

/** Parses the `go version` output, for example `go version go1.27.5 linux/amd64`. */
export function parseGoVersion(output: string): string | undefined {
  return /^go version go(\d+\.\d+\.\d+) /mu.exec(output)?.[1];
}

/** Parses the `rustc --version` output, for example `rustc 1.100.1 (20ddd0171 2026-11-25)`. */
export function parseRustcVersion(output: string): string | undefined {
  return /^rustc (\d+\.\d+\.\d+) /mu.exec(output)?.[1];
}

/** Parses a Node `--version` output, for example `v26.13.1`. */
export function parseNodeVersion(output: string): string | undefined {
  return /^v(\d+\.\d+\.\d+)\s*$/mu.exec(output)?.[1];
}

/** Parses a `pnpm --version` output. */
export function parsePnpmVersion(output: string): string | undefined {
  return /^(\d+\.\d+\.\d+)\s*$/mu.exec(output)?.[1];
}

/** Parses a `protoc --version` output, for example `libprotoc 37.1`. */
export function parseProtocVersion(output: string): string | undefined {
  return /^libprotoc (\d+(?:\.\d+)+)\s*$/mu.exec(output)?.[1];
}

/** Parses the `Tag:` line of `talosctl version --client`. */
export function parseTalosctlVersion(output: string): string | undefined {
  return /^\s*Tag:\s+(v\d+\.\d+\.\d+)\s*$/mu.exec(output)?.[1];
}

/** Parses a `sha256sum`-format file into a filename-to-digest map. */
export function parseSha256Sums(text: string): ReadonlyMap<string, string> {
  const entries = new Map<string, string>();
  for (const line of text.split(/\r?\n/u)) {
    const match = /^([0-9a-f]{64}) {2}(.+)$/u.exec(line.trim());
    if (match !== null) {
      const digest = match[1];
      const filename = match[2];
      if (digest !== undefined && filename !== undefined) {
        entries.set(filename, digest);
      }
    }
  }
  return entries;
}

/** Compares an archive against a published digest, failing closed on any difference. */
export function verifyDigest(
  expected: string,
  actual: string,
  archive: string,
): string | undefined {
  if (actual === expected) {
    return undefined;
  }
  return `${archive} has SHA-256 ${actual}, expected ${expected}.`;
}

/** Verifies an observed tool version against the recorded pin. */
export function verifyVersion(
  tool: string,
  expected: string,
  actual: string | undefined,
): string | undefined {
  if (actual === expected) {
    return undefined;
  }
  return `${tool} is ${actual ?? "not installed or unrecognized"}, expected ${expected}.`;
}
