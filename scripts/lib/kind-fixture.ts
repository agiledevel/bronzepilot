/**
 * Dormant, reviewed data for the three kind clusters of TP04a. Nothing here runs
 * kind, Docker or a cluster request, and only tests import this module.
 */

import {
  closeSync,
  constants,
  fstatSync,
  lstatSync,
  openSync,
  readSync,
  realpathSync,
} from "node:fs";
import { isAbsolute, join, resolve } from "node:path";

const PROFILES = [
  {
    name: "bronzepilot-k135",
    port: 16435,
    version: "v1.35.8",
    digest: "07b2536e30b803ed61d1677a79df6115f798ce64c80f9e22f6ed45afd09323c0",
  },
  {
    name: "bronzepilot-k136",
    port: 16436,
    version: "v1.36.4",
    digest: "099e049362a1526b2db71494e1947aae99bd16290d7c895f2b7ea312e3cbfaed",
  },
  {
    name: "bronzepilot-k137",
    port: 16437,
    version: "v1.37.0",
    digest: "a1ed56cfb0e7b93589bdf97c8cd566405a265939e3620fc4f5de89adff580ae5",
  },
] as const;

const MAX_CONFIG_BYTES = 4096;

/** Name of one reviewed kind profile; context, cluster and user are `kind-<name>`. */
export type KindProfileName = (typeof PROFILES)[number]["name"];

/**
 * Renders the exact expected configuration text of one profile.
 *
 * @param profile Reviewed profile name.
 * @throws {Error} If the profile name has no reviewed configuration.
 */
export function renderKindConfig(profile: KindProfileName): string {
  const pinned = PROFILES.find(({ name }) => name === profile);
  if (pinned === undefined) throw new Error("Unknown kind configuration profile.");
  return [
    "kind: Cluster",
    "apiVersion: kind.x-k8s.io/v1alpha4",
    `name: ${profile}`,
    "networking:",
    '  apiServerAddress: "127.0.0.1"',
    `  apiServerPort: ${String(pinned.port)}`,
    "nodes:",
    "  - role: control-plane",
    `    image: kindest/node:${pinned.version}@sha256:${pinned.digest}`,
    "",
  ].join("\n");
}

/**
 * Accepts only the canonical, symlink-free file
 * `tests/fixtures/kind/<profile>.yaml` below the repository root, of at most
 * 4096 bytes and byte-identical to {@link renderKindConfig}.
 *
 * @param value Untrusted file reference, absolute or relative to the root.
 * @param repositoryRoot Absolute repository root.
 * @returns The profile that the file belongs to.
 * @throws {Error} For anything else, with a message that contains
 * "kind configuration" and no file content.
 */
export function checkedKindConfig(value: string, repositoryRoot: string): KindProfileName {
  const refusal = new Error("Expected an unmodified, canonical kind configuration.");
  try {
    if (!isAbsolute(repositoryRoot)) throw refusal;
    const root = resolve(repositoryRoot);
    const profile = PROFILES.find(({ name }) => {
      const relative = join("tests", "fixtures", "kind", `${name}.yaml`);
      return value === relative || value === join(root, relative);
    });
    if (profile === undefined) throw refusal;

    const path = resolve(root, value);
    if (realpathSync(path) !== path || !lstatSync(path).isFile()) throw refusal;
    const file = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    try {
      if (!fstatSync(file).isFile()) throw refusal;
      const bytes = Buffer.alloc(MAX_CONFIG_BYTES + 1);
      let size = 0;
      while (size < bytes.length) {
        const read = readSync(file, bytes, size, bytes.length - size, null);
        if (read === 0) break;
        size += read;
      }
      if (
        size > MAX_CONFIG_BYTES ||
        !bytes.subarray(0, size).equals(Buffer.from(renderKindConfig(profile.name)))
      ) {
        throw refusal;
      }
      return profile.name;
    } finally {
      closeSync(file);
    }
  } catch {
    throw refusal;
  }
}
