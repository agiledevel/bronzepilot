import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import { checkedKindConfig, renderKindConfig, type KindProfileName } from "./kind-fixture";

const repository = resolve(import.meta.dirname, "..", "..");

/** Independent copy of the pins in the approved plan; never derived from the module. */
const PROFILES = [
  {
    name: "bronzepilot-k135",
    version: "v1.35.8",
    digest: "07b2536e30b803ed61d1677a79df6115f798ce64c80f9e22f6ed45afd09323c0",
    port: 16435,
  },
  {
    name: "bronzepilot-k136",
    version: "v1.36.4",
    digest: "099e049362a1526b2db71494e1947aae99bd16290d7c895f2b7ea312e3cbfaed",
    port: 16436,
  },
  {
    name: "bronzepilot-k137",
    version: "v1.37.0",
    digest: "a1ed56cfb0e7b93589bdf97c8cd566405a265939e3620fc4f5de89adff580ae5",
    port: 16437,
  },
] as const;

type Profile = (typeof PROFILES)[number];

function expected(profile: Profile): string {
  return [
    "kind: Cluster",
    "apiVersion: kind.x-k8s.io/v1alpha4",
    `name: ${profile.name}`,
    "networking:",
    '  apiServerAddress: "127.0.0.1"',
    `  apiServerPort: ${String(profile.port)}`,
    "nodes:",
    "  - role: control-plane",
    `    image: kindest/node:${profile.version}@sha256:${profile.digest}`,
    "",
  ].join("\n");
}

function relativePath(name: KindProfileName): string {
  return join("tests", "fixtures", "kind", `${name}.yaml`);
}

const scratch: string[] = [];

afterEach(() => {
  for (const directory of scratch.splice(0)) {
    rmSync(directory, { recursive: true, force: true });
  }
});

/** A private repository root that holds one profile file with the given text. */
function rootWith(name: KindProfileName, text: string): { root: string; path: string } {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "bronzepilot-kind-test-")));
  scratch.push(root);
  const path = join(root, relativePath(name));
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
  return { root, path };
}

/** Proves that the check accepts the untouched text, so a refusal below means something. */
function accepts(profile: Profile): void {
  const { root, path } = rootWith(profile.name, expected(profile));
  expect(checkedKindConfig(path, root)).toBe(profile.name);
}

function refuses(profile: Profile, text: string): void {
  const { root, path } = rootWith(profile.name, text);
  expect(() => checkedKindConfig(path, root)).toThrow(/kind configuration/u);
}

describe.each(PROFILES)("kind configuration $name", (profile) => {
  it("renders the reviewed text", () => {
    expect(renderKindConfig(profile.name)).toBe(expected(profile));
  });

  it("is checked in byte for byte and accepted at its canonical path", () => {
    const path = join(repository, relativePath(profile.name));
    expect(readFileSync(path, "utf8")).toBe(expected(profile));
    expect(checkedKindConfig(relativePath(profile.name), repository)).toBe(profile.name);
  });

  it("refuses every single changed byte", () => {
    accepts(profile);
    const text = expected(profile);
    const { root, path } = rootWith(profile.name, text);
    for (let index = 0; index < text.length; index += 1) {
      const replacement = text[index] === "x" ? "y" : "x";
      writeFileSync(path, `${text.slice(0, index)}${replacement}${text.slice(index + 1)}`);
      expect(() => checkedKindConfig(path, root), `byte ${String(index)}`).toThrow(
        /kind configuration/u,
      );
    }
  });

  it.each([
    ["a missing digest", (text: string) => text.replace(/@sha256:[0-9a-f]+/u, "")],
    ["another digest", (text: string) => text.replace(/[0-9a-f]{64}/u, "0".repeat(64))],
    ["a public address", (text: string) => text.replace("127.0.0.1", "0.0.0.0")],
    ["another port", (text: string) => text.replace(String(profile.port), "6443")],
    ["another name", (text: string) => text.replace(`name: ${profile.name}`, "name: kind")],
    ["an extra node", (text: string) => `${text}  - role: worker\n`],
    [
      "a mount",
      (text: string) => `${text}    extraMounts:\n      - hostPath: /\n        containerPath: /h\n`,
    ],
    ["a patch", (text: string) => `${text}kubeadmConfigPatches:\n  - "kind: InitConfiguration"\n`],
    ["more than 4 KiB", (text: string) => `${text}#${" ".repeat(4096)}\n`],
    ["a shorter file", (text: string) => text.slice(0, -1)],
    ["CRLF line ends", (text: string) => text.replaceAll("\n", "\r\n")],
  ])("refuses %s", (_name, change) => {
    accepts(profile);
    const changed = change(expected(profile));
    expect(changed).not.toBe(expected(profile));
    refuses(profile, changed);
  });

  it("refuses another path with the same bytes", () => {
    accepts(profile);
    const { root } = rootWith(profile.name, expected(profile));
    const elsewhere = join(root, `${profile.name}.yaml`);
    writeFileSync(elsewhere, expected(profile));
    expect(() => checkedKindConfig(elsewhere, root)).toThrow(/kind configuration/u);
  });

  it.skipIf(process.platform === "win32")("refuses symbolic links", () => {
    accepts(profile);
    const { root, path } = rootWith(profile.name, expected(profile));
    const alias = join(root, "alias.yaml");
    symlinkSync(path, alias);
    expect(() => checkedKindConfig(alias, root)).toThrow(/kind configuration/u);

    const target = join(root, "copy.yaml");
    writeFileSync(target, expected(profile));
    rmSync(path);
    symlinkSync(target, path);
    expect(() => checkedKindConfig(path, root)).toThrow(/kind configuration/u);
  });
});
