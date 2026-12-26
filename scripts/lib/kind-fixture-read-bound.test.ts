import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { afterEach, describe, expect, it, vi } from "vitest";

import { checkedKindConfig } from "./kind-fixture";

/** Bytes that any synchronous `node:fs` read handed out. */
const observed = vi.hoisted(() => ({ bytes: 0 }));

vi.mock("node:fs", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:fs")>();
  const counted = {
    readFileSync: ((...args: Parameters<typeof actual.readFileSync>) => {
      const content = actual.readFileSync(...args);
      observed.bytes += Buffer.byteLength(content);
      return content;
    }) as typeof actual.readFileSync,
    readSync: ((...args: Parameters<typeof actual.readSync>) => {
      const count = actual.readSync(...args);
      observed.bytes += count;
      return count;
    }) as typeof actual.readSync,
    readvSync: ((...args: Parameters<typeof actual.readvSync>) => {
      const count = actual.readvSync(...args);
      observed.bytes += count;
      return count;
    }) as typeof actual.readvSync,
  };
  return { ...actual, ...counted, default: { ...actual, ...counted } };
});

/** Independent copy of one reviewed profile. */
const TEXT = [
  "kind: Cluster",
  "apiVersion: kind.x-k8s.io/v1alpha4",
  "name: bronzepilot-k135",
  "networking:",
  '  apiServerAddress: "127.0.0.1"',
  "  apiServerPort: 16435",
  "nodes:",
  "  - role: control-plane",
  "    image: kindest/node:v1.35.8@sha256:07b2536e30b803ed61d1677a79df6115f798ce64c80f9e22f6ed45afd09323c0",
  "",
].join("\n");

const scratch: string[] = [];

afterEach(() => {
  for (const directory of scratch.splice(0)) {
    rmSync(directory, { recursive: true, force: true });
  }
});

function rootWith(text: string): { root: string; path: string } {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "bronzepilot-kind-bound-")));
  scratch.push(root);
  const path = join(root, "tests", "fixtures", "kind", "bronzepilot-k135.yaml");
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
  return { root, path };
}

describe("kind configuration read bound", () => {
  it("reads at most one byte past 4 KiB of an oversized file", () => {
    const valid = rootWith(TEXT);
    observed.bytes = 0;
    expect(checkedKindConfig(valid.path, valid.root)).toBe("bronzepilot-k135");
    // Control: the check's own read is observed.
    expect(observed.bytes).toBeGreaterThanOrEqual(TEXT.length);

    const oversized = rootWith(`${TEXT}#${" ".repeat(64 * 1024)}\n`);
    observed.bytes = 0;
    expect(() => checkedKindConfig(oversized.path, oversized.root)).toThrow(/kind configuration/u);
    expect(observed.bytes).toBeLessThanOrEqual(4097);
  });
});
