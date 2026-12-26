import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { describe, expect, it } from "vitest";

import {
  PROTOC_SHA256,
  TALOSCTL_SHA256,
  TOOLCHAIN_PINS,
  nodeArchiveName,
  nodeArchiveUrl,
  nodeShasumsUrl,
  parseGoVersion,
  parseNodeVersion,
  parsePnpmVersion,
  parseProtocVersion,
  parseRustcVersion,
  parseSha256Sums,
  parseTalosctlVersion,
  protocArchiveName,
  protocArchiveUrl,
  resolveToolPlatform,
  talosctlChecksumsUrl,
  talosctlUrl,
  verifyDigest,
  verifyVersion,
} from "./dev-toolchain";

// The subprocess has an isolated copy of the bootstrap and fake process and HTTP boundaries.
// A zero-filled body cannot match the published digest, so a complete response must reach
// digest verification while an incomplete or oversized response must stop earlier.
function simulatedTalosDownload(
  mode: "declared" | "short" | "over" | "exact",
  host: "linux-amd64" | "darwin-amd64" | "darwin-arm64" = "linux-amd64",
): string {
  const expectedSize = {
    "linux-amd64": 119439522,
    "darwin-amd64": 121312928,
    "darwin-arm64": 114581874,
  }[host];
  const root = mkdtempSync(join(tmpdir(), "bronzepilot-bootstrap-contract-"));
  try {
    mkdirSync(join(root, "scripts"), { recursive: true });
    cpSync(resolve("scripts/dev-toolchain.ts"), join(root, "scripts", "dev-toolchain.ts"));
    cpSync(resolve("scripts/lib"), join(root, "scripts", "lib"), { recursive: true });
    const preload = join(root, "mock.mjs");
    writeFileSync(
      preload,
      `
      import child from "node:child_process";
      import { syncBuiltinESMExports } from "node:module";
      child.execFileSync = (binary, args) => {
        if (String(binary).endsWith("talosctl")) throw new Error("absent");
        if (args[0] === "--version") {
          if (String(binary).endsWith("node")) return "v26.13.1";
          if (String(binary).endsWith("pnpm")) return "12.15.0";
          if (String(binary).endsWith("protoc")) return "libprotoc 37.1";
        }
        throw new Error("unexpected command");
      };
      syncBuiltinESMExports();
      const host = ${JSON.stringify(host)};
      Object.defineProperty(process, "platform", { value: host.startsWith("linux") ? "linux" : "darwin" });
      Object.defineProperty(process, "arch", { value: host.endsWith("arm64") ? "arm64" : "x64" });
      globalThis.fetch = async (url) => {
        if (String(url).endsWith("/sha256sum.txt")) return new Response("${"f".repeat(64)}  talosctl-" + host + "\\n");
        if (!String(url).endsWith("/v1.14.2/" + host) && !String(url).endsWith("/v1.14.9/talosctl-" + host)) throw new Error("unexpected URL");
        const mode = ${JSON.stringify(mode)};
        const expectedSize = ${expectedSize};
        let remaining = mode === "short" ? 16 : mode === "over" ? expectedSize + 1 : expectedSize;
        const body = new ReadableStream({ pull(controller) {
          if (mode === "declared") throw new Error("declared oversize body was read");
          if (remaining === 0) { controller.close(); return; }
          const count = Math.min(remaining, 1048576); remaining -= count;
          controller.enqueue(new Uint8Array(count));
        }});
        return new Response(body, { status: 200, headers: mode === "declared" ? {"content-length":String(expectedSize + 1)} : {} });
      };
    `,
    );
    const result = spawnSync(
      process.execPath,
      [
        "--import",
        preload,
        join(root, "scripts", "dev-toolchain.ts"),
        "--tools-dir",
        join(root, "tools"),
      ],
      { encoding: "utf8", timeout: 60000 },
    );
    expect(result.error).toBeUndefined();
    expect(result.status).toBe(1);
    return result.stderr;
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

describe("developer toolchain bootstrap", () => {
  it("records the reviewed pins and published digests", () => {
    expect(TOOLCHAIN_PINS).toEqual({
      node: "26.13.1",
      pnpm: "12.15.0",
      rust: "1.100.1",
      go: "1.27.5",
      protoc: "37.1",
      talosctl: "v1.14.9",
    });
    expect(Object.keys(PROTOC_SHA256).sort()).toEqual([
      "linux-x86_64",
      "osx-aarch_64",
      "osx-x86_64",
      "win64",
    ]);
    for (const digest of [...Object.values(PROTOC_SHA256), ...Object.values(TALOSCTL_SHA256)]) {
      expect(digest).toMatch(/^[0-9a-f]{64}$/u);
    }
    expect(TALOSCTL_SHA256["linux-amd64"]).toBe(
      "08a909d44f01b9e808734cef4d06c8968b98c4518af2a26f98bcbd21c7e112f8",
    );
  });

  it("pins Go machinery to the reviewed Talos release", () => {
    const goModule = readFileSync(resolve("helper/go.mod"), "utf8");
    expect(goModule).toMatch(/github\.com\/siderolabs\/talos\/pkg\/machinery v1\.14\.9(?:\s|$)/u);
  });

  it("records the reviewed image in the renamed fixture allowlist", () => {
    const allowlist = readFileSync(
      resolve("docs/verification/fixtures/talos-c4-disposable.md"),
      "utf8",
    );
    const renamed =
      allowlist.split("### Renamed fixture")[1]?.split("### Client configuration scope")[0] ?? "";
    expect(renamed).toContain("ghcr.io/siderolabs/talos:v1.14.9");
    expect(renamed).toContain("v1.36.8");
  });

  it("pins both fixture Kubernetes version fields and the Talos version", () => {
    const manifest: unknown = JSON.parse(
      readFileSync(resolve("tests/fixtures/talos-c4.json"), "utf8"),
    );
    expect(manifest).toMatchObject({
      talosVersion: "v1.14.9",
      kubernetesVersion: "v1.36.8",
      kubernetes: { expectedServerVersion: "v1.36.8" },
    });
  });

  it.each(["declared", "short", "over"] as const)(
    "rejects a %s Talos asset before digest verification",
    (mode) => {
      const error = simulatedTalosDownload(mode);
      expect(error).toMatch(/size|length|bytes|limit/iu);
      expect(error).not.toMatch(/SHA-256|declared oversize body was read/iu);
    },
    60000,
  );

  it.each(["linux-amd64", "darwin-amd64", "darwin-arm64"] as const)(
    "accepts the exact %s asset length and checks its digest",
    (host) => {
      expect(simulatedTalosDownload("exact", host)).toMatch(/SHA-256/iu);
    },
    60000,
  );

  it("maps supported hosts to the archive names upstream publishes", () => {
    expect(resolveToolPlatform("linux", "x64")).toEqual({
      node: "linux-x64",
      protoc: "linux-x86_64",
      talosctl: "linux-amd64",
    });
    expect(resolveToolPlatform("darwin", "arm64")).toEqual({
      node: "darwin-arm64",
      protoc: "osx-aarch_64",
      talosctl: "darwin-arm64",
    });
    expect(resolveToolPlatform("darwin", "x64")).toEqual({
      node: "darwin-x64",
      protoc: "osx-x86_64",
      talosctl: "darwin-amd64",
    });
    expect(resolveToolPlatform("linux", "arm64")).toBeUndefined();
    expect(resolveToolPlatform("win32", "x64")).toBeUndefined();
    expect(resolveToolPlatform("freebsd", "x64")).toBeUndefined();
  });

  it("builds the published archive names and URLs", () => {
    const linux = resolveToolPlatform("linux", "x64");
    const mac = resolveToolPlatform("darwin", "arm64");
    if (linux === undefined || mac === undefined) {
      throw new Error("the test expects the recorded Linux and macOS mappings");
    }
    expect(nodeArchiveName("26.13.1", linux)).toBe("node-v26.13.1-linux-x64.tar.xz");
    expect(nodeArchiveName("26.13.1", mac)).toBe("node-v26.13.1-darwin-arm64.tar.gz");
    expect(protocArchiveName("37.1", linux)).toBe("protoc-37.1-linux-x86_64.zip");
    expect(protocArchiveName("37.1", mac)).toBe("protoc-37.1-osx-aarch_64.zip");
    expect(nodeShasumsUrl("26.13.1")).toBe("https://nodejs.org/dist/v26.13.1/SHASUMS256.txt");
    expect(nodeArchiveUrl("26.13.1", "node-v26.13.1-linux-x64.tar.xz")).toBe(
      "https://nodejs.org/dist/v26.13.1/node-v26.13.1-linux-x64.tar.xz",
    );
    expect(protocArchiveUrl("37.1", "protoc-37.1-linux-x86_64.zip")).toBe(
      "https://github.com/protocolbuffers/protobuf/releases/download/v37.1/protoc-37.1-linux-x86_64.zip",
    );
    expect(talosctlUrl("v1.14.2", "talosctl-linux-amd64")).toBe(
      "https://github.com/siderolabs/talos/releases/download/v1.14.2/talosctl-linux-amd64",
    );
    expect(talosctlChecksumsUrl("v1.14.2")).toBe(
      "https://github.com/siderolabs/talos/releases/download/v1.14.2/sha256sum.txt",
    );
  });

  it("parses the recorded tool version output", () => {
    expect(parseGoVersion("go version go1.27.5 linux/amd64")).toBe("1.27.5");
    expect(parseRustcVersion("rustc 1.100.1 (20ddd0171 2026-11-25)")).toBe("1.100.1");
    expect(parseNodeVersion("v26.13.1\n")).toBe("26.13.1");
    expect(parsePnpmVersion("12.15.0\n")).toBe("12.15.0");
    expect(parseProtocVersion("libprotoc 37.1\n")).toBe("37.1");
    expect(parseTalosctlVersion("Client:\n\tTag:         v1.14.2\n\tSHA: f513c735\n")).toBe(
      "v1.14.2",
    );
  });

  it("rejects output that does not carry a pinned version", () => {
    expect(parseGoVersion("go version devel go1.28-abc linux/amd64")).toBeUndefined();
    expect(parseGoVersion("")).toBeUndefined();
    expect(parseRustcVersion("cargo 1.100.1")).toBeUndefined();
    expect(parseNodeVersion("26.13.1")).toBeUndefined();
    expect(parsePnpmVersion("v12.15.0")).toBeUndefined();
    expect(parseProtocVersion("protoc 37.1")).toBeUndefined();
  });

  it("parses checksum files and fails closed on any mismatch", () => {
    const digest = "a".repeat(64);
    const other = "b".repeat(64);
    const text = `${digest}  node-v26.13.1-linux-x64.tar.xz\r\n${other}  protoc-37.1-linux-x86_64.zip\n`;
    const sums = parseSha256Sums(text);
    expect(sums.get("node-v26.13.1-linux-x64.tar.xz")).toBe(digest);
    expect(sums.get("protoc-37.1-linux-x86_64.zip")).toBe(other);
    expect(sums.get("missing")).toBeUndefined();
    expect(parseSha256Sums("not a checksum file")).toEqual(new Map());
    expect(verifyDigest(digest, digest, "archive.zip")).toBeUndefined();
    expect(verifyDigest(digest, other, "archive.zip")).toBe(
      `archive.zip has SHA-256 ${other}, expected ${digest}.`,
    );
    expect(verifyVersion("Go", "1.27.5", "1.27.5")).toBeUndefined();
    expect(verifyVersion("Go", "1.27.5", "1.27.2")).toBe("Go is 1.27.2, expected 1.27.5.");
    expect(verifyVersion("Go", "1.27.5", undefined)).toBe(
      "Go is not installed or unrecognized, expected 1.27.5.",
    );
  });
});
