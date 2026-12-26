import { describe, expect, it, vi } from "vitest";
import { parseGuestArgs, parseGuestManifest, runGuest } from "./linux-guests";
import type {
  GuestId,
  GuestManifest,
  GuestOperation,
  GuestPorts,
  GuestReport,
} from "./linux-guests";

const ubuntu: GuestId = "bronzepilot-tp05-ubuntu-2204";
const fedora: GuestId = "bronzepilot-tp05-fedora";
const digest = "a".repeat(64);
function manifest(): GuestManifest {
  return {
    schemaVersion: 1,
    images: [
      {
        id: ubuntu,
        distribution: "ubuntu",
        version: "22.04",
        architecture: "x86_64",
        imageUrl: "https://cloud-images.ubuntu.com/releases/22.04/release-20260101/ubuntu.img",
        checksumUrl: "https://cloud-images.ubuntu.com/releases/22.04/release-20260101/SHA256SUMS",
        retrievedAt: "2026-01-02T00:00:00Z",
        bytes: 100,
        format: "qcow2",
        sha256: digest,
      },
      {
        id: fedora,
        distribution: "fedora",
        version: "43",
        architecture: "x86_64",
        imageUrl:
          "https://download.fedoraproject.org/pub/fedora/linux/releases/43/Cloud/x86_64/images/fedora.qcow2",
        checksumUrl:
          "https://download.fedoraproject.org/pub/fedora/linux/releases/43/Cloud/x86_64/images/CHECKSUM",
        retrievedAt: "2026-01-02T00:00:00Z",
        bytes: 100,
        format: "qcow2",
        sha256: digest,
      },
    ],
  };
}
function report(): GuestReport {
  return {
    nonce: "synthetic-nonce",
    id: ubuntu,
    distribution: "ubuntu",
    architecture: "x86_64",
    uid: 1000,
    local: true,
    graphical: true,
    display: true,
    bus: true,
    vaultStore: true,
    vaultCompare: true,
    vaultDelete: true,
    vaultAbsent: true,
    devToolsAbsent: true,
    productAbsent: true,
  };
}
interface FakePorts extends GuestPorts {
  events: GuestOperation[];
  owned: Set<string>;
  sentinel: { unchanged: boolean };
}
function ports(): FakePorts {
  const events: GuestOperation[] = [];
  const owned = new Set<string>();
  const p: FakePorts = {
    nonce: "synthetic-nonce",
    events,
    owned,
    sentinel: { unchanged: true },
    async perform(operation) {
      events.push(operation);
      if (operation === "acquisition") owned.add("partial-image");
      if (operation === "overlay") owned.add("overlay");
      if (operation === "launch") owned.add("child");
      if (operation === "reap") owned.delete("child");
      if (operation === "remove-assets") {
        owned.delete("partial-image");
        owned.delete("overlay");
      }
      if (p.observations.failure === operation) throw new Error("synthetic failure");
    },
    observations: {
      manifest: manifest(),
      reservationAvailable: true,
      safeRunDirectory: true,
      imageBytes: 100,
      imageSha256: digest,
      redirectUrl: "https://cloud-images.ubuntu.com/releases/22.04/release-20260101/ubuntu.img",
      backingFiles: [],
      report: report(),
      childStatus: 0,
      overflow: false,
      failure: null,
      cleanupFailure: false,
      signal: null,
    },
  };
  return p;
}
const run = (p: GuestPorts) => runGuest(ubuntu, p, new AbortController().signal);

describe("D1: closed target and manifest policy", () => {
  it.each([ubuntu, fedora])("accepts exactly %s", (id) => expect(parseGuestArgs([id])).toBe(id));
  it.each([[[]], [["other"]], [[ubuntu, "--help"]], [["--", ubuntu]], [["../ubuntu"]]])(
    "rejects arguments %j",
    (argv) => expect(() => parseGuestArgs(argv)).toThrow(/.+/),
  );
  it("accepts the complete two-image manifest", () =>
    expect(parseGuestManifest(manifest())).toEqual(manifest()));
  it.each([
    ["schema", (m: GuestManifest) => ({ ...m, schemaVersion: 2 })],
    ["missing image", (m: GuestManifest) => ({ ...m, images: m.images.slice(0, 1) })],
    ["duplicate", (m: GuestManifest) => ({ ...m, images: [m.images[0], m.images[0]] })],
    ["extra field", (m: GuestManifest) => ({ ...m, override: true })],
    [
      "wrong release",
      (m: GuestManifest) => ({ ...m, images: [{ ...m.images[0], version: "24.04" }, m.images[1]] }),
    ],
    [
      "wrong architecture",
      (m: GuestManifest) => ({
        ...m,
        images: [{ ...m.images[0], architecture: "aarch64" }, m.images[1]],
      }),
    ],
    [
      "wrong source",
      (m: GuestManifest) => ({
        ...m,
        images: [{ ...m.images[0], imageUrl: "https://example.invalid/image" }, m.images[1]],
      }),
    ],
    [
      "invalid date",
      (m: GuestManifest) => ({
        ...m,
        images: [{ ...m.images[0], retrievedAt: "2026-02-31" }, m.images[1]],
      }),
    ],
    [
      "bad digest",
      (m: GuestManifest) => ({ ...m, images: [{ ...m.images[0], sha256: "bad" }, m.images[1]] }),
    ],
  ])("rejects %s", (_name, mutate) =>
    expect(() => parseGuestManifest(mutate(manifest()))).toThrow(/.+/),
  );
  it.each(["reservationAvailable", "safeRunDirectory"] as const)(
    "rejects %s before effects",
    async (key) => {
      const p = ports();
      p.observations[key] = false;
      expect((await run(p)).status).not.toBe(0);
      expect(p.events).toEqual([]);
    },
  );
});

describe("D2: verified immutable input", () => {
  it.each([
    [
      "short image",
      (p: GuestPorts) => {
        p.observations.imageBytes = 99;
      },
    ],
    [
      "oversized image",
      (p: GuestPorts) => {
        p.observations.imageBytes = 101;
      },
    ],
    [
      "corrupt image",
      (p: GuestPorts) => {
        p.observations.imageSha256 = "b".repeat(64);
      },
    ],
    [
      "unapproved redirect",
      (p: GuestPorts) => {
        p.observations.redirectUrl = "https://example.invalid/image";
      },
    ],
    [
      "backing chain",
      (p: GuestPorts) => {
        p.observations.backingFiles = ["foreign.qcow2"];
      },
    ],
  ])("rejects %s before launch", async (_name, mutate) => {
    const p = ports();
    mutate(p);
    expect((await run(p)).status).not.toBe(0);
    expect(p.events).not.toContain("launch");
  });
});

describe("D3: session proof", () => {
  it("accepts complete proof only after restoration", async () => {
    const p = ports();
    const result = await run(p);
    expect(result.status).toBe(0);
    expect(result.cleanupOk).toBe(true);
    expect(p.events).toContain("verify-restoration");
  });
  it.each([
    ["root", { uid: 0 }],
    ["wrong distro", { distribution: "fedora" }],
    ["wrong architecture", { architecture: "aarch64" }],
    ["remote session", { local: false }],
    ["non-graphical session", { graphical: false }],
    ["display", { display: false }],
    ["bus", { bus: false }],
    ["vault store", { vaultStore: false }],
    ["vault compare", { vaultCompare: false }],
    ["vault delete", { vaultDelete: false }],
    ["vault absence", { vaultAbsent: false }],
    ["development tools", { devToolsAbsent: false }],
    ["preinstalled product", { productAbsent: false }],
    ["stale nonce", { nonce: "stale" }],
    ["wrong guest", { id: fedora }],
  ])("rejects %s", async (_name, patch) => {
    const p = ports();
    p.observations.report = { ...report(), ...patch };
    expect((await run(p)).status).not.toBe(0);
  });
  it("rejects a clean child exit without a report", async () => {
    const p = ports();
    p.observations.report = null;
    expect((await run(p)).status).not.toBe(0);
  });
  it("does not expose sensitive diagnostics", async () => {
    const p = ports();
    p.observations.failure = "synthetic-secret-marker";
    const result = await run(p);
    expect(result.status).not.toBe(0);
    expect(JSON.stringify(result)).not.toContain("synthetic-secret-marker");
  });
});

describe("D4: failure and cancellation ownership", () => {
  it.each(["acquisition", "overlay", "launch", "probe", "teardown", "hung-child", "overflow"])(
    "cleans up after %s",
    async (failure) => {
      const p = ports();
      p.observations.failure = failure;
      const result = await run(p);
      expect(result.status).not.toBe(0);
      expect(p.events).toContain("verify-restoration");
      expect(p.events).toContain("release-ownership");
      expect(p.events.indexOf("verify-restoration")).toBeLessThan(
        p.events.indexOf("release-ownership"),
      );
      expect(p.owned.size).toBe(0);
      expect(p.sentinel.unchanged).toBe(true);
    },
  );
  it.each([
    ["INT", 130],
    ["TERM", 143],
  ] as const)("returns %s status and restores", async (signal, status) => {
    const p = ports();
    p.observations.signal = signal;
    const result = await run(p);
    expect(result.status).toBe(status);
    expect(p.events).toContain("verify-restoration");
  });
  it("does not turn a cleanup-only failure into success", async () => {
    const p = ports();
    p.observations.cleanupFailure = true;
    const result = await run(p);
    expect(result.status).toBe(1);
    expect(result.cleanupOk).toBe(false);
  });
  it("preserves child failure while reporting cleanup failure", async () => {
    const p = ports();
    p.observations.childStatus = 42;
    p.observations.cleanupFailure = true;
    const result = await run(p);
    expect(result.status).toBe(42);
    expect(result.cleanupOk).toBe(false);
  });
});

describe("review regressions: ownership and deadlines", () => {
  it("rejects a backing image changed during overlay creation before launch", async () => {
    const p = ports();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      await perform(operation, signal);
      if (operation === "overlay") p.observations.imageSha256 = "b".repeat(64);
    };
    const result = await run(p);
    expect(result.status).not.toBe(0);
    expect(p.events).not.toContain("launch");
  });

  it("preserves a recorded child status when reaping throws", async () => {
    const p = ports();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      if (operation === "reap") {
        p.observations.childStatus = 42;
        throw new Error("synthetic reap failure");
      }
      await perform(operation, signal);
    };
    const result = await run(p);
    expect(result.status).toBe(42);
    expect(result.cleanupOk).toBe(false);
    expect(p.events).not.toContain("release-ownership");
  });

  it("bounds a nonsettling port after timeout and cleans up the owned child", async () => {
    const p = ports();
    const perform = p.perform.bind(p);
    const deadline = AbortSignal.timeout(20);
    p.perform = async (operation, signal) => {
      if (operation === "probe") return new Promise<void>(() => {});
      await perform(operation, signal);
    };
    const result = await Promise.race([
      runGuest(ubuntu, p, deadline),
      new Promise<null>((resolve) => setTimeout(() => resolve(null), 300)),
    ]);
    expect(result).not.toBeNull();
    expect(result?.status).toBe(124);
    expect(p.events).toContain("reap");
    expect(p.owned.has("child")).toBe(false);
  }, 2000);
});

describe("cleanup deadline regression", () => {
  it("fails boundedly and retains the reservation when cleanup never settles", async () => {
    const p = ports();
    const perform = p.perform.bind(p);
    const nativeTimeout = AbortSignal.timeout.bind(AbortSignal);
    const timeout = vi
      .spyOn(AbortSignal, "timeout")
      .mockImplementation((ms) => nativeTimeout(ms === 120_000 ? 20 : ms));
    p.perform = async (operation, signal) => {
      if (operation === "reap") {
        p.events.push(operation);
        return new Promise<void>(() => {});
      }
      await perform(operation, signal);
    };
    try {
      const result = await Promise.race([
        run(p),
        new Promise<null>((resolve) => setTimeout(() => resolve(null), 300)),
      ]);
      expect(result).not.toBeNull();
      expect(result?.status).not.toBe(0);
      expect(result?.cleanupOk).toBe(false);
      expect(p.events).toContain("reap");
      expect(p.events).not.toContain("release-ownership");
      expect(p.owned.has("child")).toBe(true);
    } finally {
      timeout.mockRestore();
    }
  }, 2000);
});

describe("independent work and cleanup deadlines", () => {
  it.each([
    [null, 0],
    ["INT", 130],
    ["TERM", 143],
  ] as const)(
    "completes cleanup across the work deadline with signal %s",
    async (interruption, expectedStatus) => {
      vi.useFakeTimers();
      // Compress only the 60-minute work deadline; the cleanup window remains 120 seconds.
      const timeout = vi.spyOn(AbortSignal, "timeout").mockImplementation((ms) => {
        const controller = new AbortController();
        setTimeout(
          () => controller.abort(new DOMException("deadline", "TimeoutError")),
          ms === 3_600_000 ? 100 : ms,
        );
        return controller.signal;
      });
      const controller = new AbortController();
      const p = ports();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        if (operation === "probe") await new Promise<void>((resolve) => setTimeout(resolve, 99));
        if (operation === "shutdown") {
          if (interruption) controller.abort(interruption);
          await new Promise<void>((resolve) => setTimeout(resolve, 2));
        }
        await perform(operation, signal);
      };
      try {
        const result = runGuest(ubuntu, p, controller.signal);
        await vi.advanceTimersByTimeAsync(99);
        expect(p.events).toContain("probe");
        await vi.advanceTimersByTimeAsync(2);
        const outcome = await result;
        expect(outcome.status).toBe(expectedStatus);
        expect(outcome.cleanupOk).toBe(true);
        expect(p.events).toContain("verify-restoration");
        expect(p.events).toContain("release-ownership");
        expect(p.owned.size).toBe(0);
      } finally {
        timeout.mockRestore();
        vi.useRealTimers();
      }
    },
  );
});

describe("boot interruption ownership", () => {
  it("settles post-connect verification before successful cleanup and never publishes a late socket", async () => {
    const p = ports();
    const perform = p.perform.bind(p);
    const controller = new AbortController();
    let beginVerification = () => {};
    const verifying = new Promise<void>((resolve) => {
      beginVerification = resolve;
    });
    let finishVerification = () => {};
    const verification = new Promise<void>((resolve) => {
      finishVerification = resolve;
    });
    let socketPublished = false;
    let cleanupCompletedBeforeSettlement = false;
    const prematureCleanup: GuestOperation[] = [];
    let verificationSettled = false;
    p.perform = async (operation, signal) => {
      if (operation === "boot") {
        beginVerification();
        await verification;
        if (!signal.aborted) socketPublished = true;
        verificationSettled = true;
        return;
      }
      if (
        !verificationSettled &&
        ["remove-assets", "verify-restoration", "release-ownership"].includes(operation)
      ) {
        prematureCleanup.push(operation);
      }
      if (operation === "release-ownership" && !verificationSettled)
        cleanupCompletedBeforeSettlement = true;
      await perform(operation, signal);
    };
    const pending = runGuest(ubuntu, p, controller.signal);
    await verifying;
    controller.abort("INT");
    await new Promise<void>((resolve) => setImmediate(resolve));
    finishVerification();
    const result = await pending;
    await new Promise<void>((resolve) => setImmediate(resolve));
    expect(result.status).toBe(130);
    expect(socketPublished).toBe(false);
    expect(prematureCleanup).toEqual([]);
    expect(cleanupCompletedBeforeSettlement).toBe(false);
    expect(result.cleanupOk && !verificationSettled).toBe(false);
  });
});
