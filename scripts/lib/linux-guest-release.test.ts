import { readFileSync } from "node:fs";

import { describe, expect, it, vi } from "vitest";
import { parseGuestManifest, runGuest } from "./linux-guests";
import type {
  GuestId,
  GuestManifest,
  GuestOperation,
  GuestPorts,
  GuestReport,
  GuestResult,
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

function reservationConsumer() {
  const state = { held: true, requests: 0, releases: 0, authorizations: 0 };
  return {
    state,
    requestPreparation() {
      state.requests += 1;
    },
    consume(outcome: GuestResult) {
      if (outcome.ownership === "release-authorized") {
        state.authorizations += 1;
        if (state.held) {
          state.held = false;
          state.releases += 1;
        }
      }
    },
  };
}

describe("real immutable input", () => {
  function realManifest(): GuestManifest {
    const content = readFileSync(
      new URL("../../tests/fixtures/linux-guests.json", import.meta.url),
      "utf8",
    );
    const value: unknown = JSON.parse(content);
    return parseGuestManifest(value);
  }

  it("validates the two pinned official image records offline", () => {
    const actual = realManifest();
    expect(actual.schemaVersion).toBe(1);
    expect(actual.images).toEqual([
      {
        id: ubuntu,
        distribution: "ubuntu",
        version: "22.04",
        architecture: "x86_64",
        imageUrl:
          "https://cloud-images.ubuntu.com/releases/jammy/release-20261213/ubuntu-22.04-server-cloudimg-amd64.img",
        checksumUrl: "https://cloud-images.ubuntu.com/releases/jammy/release-20261213/SHA256SUMS",
        retrievedAt: "2026-12-26T10:34:57Z",
        bytes: 704048128,
        format: "qcow2",
        sha256: "3b788f8261b332ecda073aae2d3eed458b54a824479c045a4902bc4861932143",
      },
      {
        id: fedora,
        distribution: "fedora",
        version: "45",
        architecture: "x86_64",
        imageUrl:
          "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Cloud/x86_64/images/Fedora-Cloud-Base-Generic-45-1.4.x86_64.qcow2",
        checksumUrl:
          "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Cloud/x86_64/images/Fedora-Cloud-45-1.4-x86_64-CHECKSUM",
        retrievedAt: "2026-12-26T10:34:57Z",
        bytes: 606732288,
        format: "qcow2",
        sha256: "50bdc5e70f6a24f540932d15411c1c6ae9fcfa40fb990d876d83c5cc823b2ad0",
      },
    ]);
  });

  it("rejects malformed or duplicate records derived from the real manifest", () => {
    const actual = realManifest();
    const first = actual.images[0];
    const second = actual.images[1];
    if (!first || !second) throw new Error("Expected two validated image records");
    const variants: unknown[] = [
      { ...actual, images: [first, first] },
      { ...actual, images: [first, second, first] },
      { ...actual, images: [{ ...first, bytes: 8 * 1024 ** 3 + 1 }, second] },
      { ...actual, images: [{ ...first, sha256: "invalid" }, second] },
      { ...actual, images: [{ ...first, bytes: 0 }, second] },
      { ...actual, images: [{ ...first, checksumUrl: second.checksumUrl }, second] },
      { ...actual, images: [{ ...first, extra: true }, second] },
    ];
    expect(
      parseGuestManifest({ ...actual, images: [{ ...first, bytes: 8 * 1024 ** 3 }, second] })
        .images[0]?.bytes,
    ).toBe(8 * 1024 ** 3);
    for (const variant of variants) expect(() => parseGuestManifest(variant)).toThrow(/.+/u);
  });
});

describe("terminal release authority", () => {
  it.each(["resolve", "reject"] as const)("retains after delayed preparation %s", async (late) => {
    vi.useFakeTimers();
    const timeout = vi.spyOn(AbortSignal, "timeout").mockImplementation((ms) => {
      const controller = new AbortController();
      setTimeout(() => controller.abort(new DOMException("deadline", "TimeoutError")), ms);
      return controller.signal;
    });
    let resolveGate: () => void = () => {};
    let rejectGate: (error: Error) => void = () => {};
    let entered: () => void = () => {};
    const entry = new Promise<void>((resolve) => {
      entered = resolve;
    });
    const gate = new Promise<void>((resolve, reject) => {
      resolveGate = resolve;
      rejectGate = reject;
    });
    const p = ports();
    const perform = p.perform.bind(p);
    const consumer = reservationConsumer();
    p.perform = async (operation, signal) => {
      if (operation === "release-ownership") {
        consumer.requestPreparation();
        p.events.push(operation);
        entered();
        await gate;
        return;
      }
      await perform(operation, signal);
    };
    try {
      const pending = run(p);
      await Promise.race([
        entry,
        pending.then(() => {
          throw new Error("Preparation was not entered");
        }),
      ]);
      await vi.advanceTimersByTimeAsync(120_000);
      const outcome = await pending;
      // Consume the terminal disposition before any assertion can stop the caller.
      consumer.consume(outcome);
      const atReturn = { ...consumer.state };
      const captured = { ...outcome };
      if (late === "resolve") resolveGate();
      else rejectGate(new Error("synthetic late rejection"));
      await vi.advanceTimersByTimeAsync(0);
      expect(atReturn.requests).toBe(1);
      expect(consumer.state.requests).toBe(1);
      expect(atReturn.held).toBe(true);
      expect(atReturn.authorizations).toBe(0);
      expect(atReturn.releases).toBe(0);
      expect(consumer.state.held).toBe(true);
      expect(consumer.state.authorizations).toBe(0);
      expect(consumer.state.releases).toBe(0);
      expect(captured.status).not.toBe(0);
      expect(captured.cleanupOk).toBe(false);
      expect(captured.ownership).toBe("retain");
      expect(outcome).toEqual(captured);
    } finally {
      timeout.mockRestore();
      vi.useRealTimers();
    }
  });

  it("shares one cleanup deadline across shutdown and preparation", async () => {
    vi.useFakeTimers();
    const timeout = vi.spyOn(AbortSignal, "timeout").mockImplementation((ms) => {
      const controller = new AbortController();
      setTimeout(() => controller.abort(new DOMException("deadline", "TimeoutError")), ms);
      return controller.signal;
    });
    let entered: () => void = () => {};
    let open: () => void = () => {};
    const entry = new Promise<void>((resolve) => {
      entered = resolve;
    });
    const gate = new Promise<void>((resolve) => {
      open = resolve;
    });
    const p = ports();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      if (operation === "shutdown")
        await new Promise<void>((resolve) => setTimeout(resolve, 70_000));
      if (operation === "release-ownership") {
        p.events.push(operation);
        entered();
        await gate;
        return;
      }
      await perform(operation, signal);
    };
    try {
      const pending = run(p);
      // Observe an early failure while the synthetic shutdown clock advances.
      void pending.catch(() => {});
      await vi.advanceTimersByTimeAsync(70_000);
      await Promise.race([
        entry,
        pending.then(() => {
          throw new Error("Preparation was not entered");
        }),
      ]);
      const bounded = Promise.race([
        pending,
        new Promise<null>((resolve) => setTimeout(() => resolve(null), 50_001)),
      ]);
      await vi.advanceTimersByTimeAsync(50_001);
      const outcome = await bounded;
      open();
      await vi.advanceTimersByTimeAsync(0);
      expect(outcome).not.toBeNull();
      expect(outcome?.status).not.toBe(0);
      expect(outcome?.cleanupOk).toBe(false);
      expect(outcome?.ownership).toBe("retain");
    } finally {
      open();
      timeout.mockRestore();
      vi.useRealTimers();
    }
  });

  it("retains when preparation finishes after the monotonic deadline before timer dispatch", async () => {
    vi.useFakeTimers();
    let elapsed = 0;
    const clock = vi.spyOn(performance, "now").mockImplementation(() => elapsed);
    const timeout = vi.spyOn(AbortSignal, "timeout").mockImplementation((ms) => {
      const controller = new AbortController();
      setTimeout(() => controller.abort(new DOMException("deadline", "TimeoutError")), ms);
      return controller.signal;
    });
    let open: () => void = () => {};
    let entered: () => void = () => {};
    const entry = new Promise<void>((resolve) => {
      entered = resolve;
    });
    const gate = new Promise<void>((resolve) => {
      open = resolve;
    });
    const p = ports();
    const perform = p.perform.bind(p);
    let preparationSignal: AbortSignal | undefined;
    p.perform = async (operation, signal) => {
      if (operation === "shutdown") elapsed = 70_000;
      if (operation === "release-ownership") {
        preparationSignal = signal;
        p.events.push(operation);
        entered();
        await gate;
        return;
      }
      await perform(operation, signal);
    };
    try {
      const pending = run(p);
      await Promise.race([
        entry,
        pending.then(() => {
          throw new Error("Preparation was not entered");
        }),
      ]);
      expect(elapsed).toBe(70_000);
      expect(p.events).toContain("shutdown");
      expect(preparationSignal?.aborted).toBe(false);
      // 120001 ms since cleanup began, but only 50001 ms since preparation began.
      elapsed = 120_001;
      expect(preparationSignal?.aborted).toBe(false);
      open();
      const outcome = await pending;
      expect(outcome.status).not.toBe(0);
      expect(outcome.cleanupOk).toBe(false);
      expect(outcome.ownership).toBe("retain");
    } finally {
      clock.mockRestore();
      timeout.mockRestore();
      vi.useRealTimers();
    }
  });

  it("authorizes exactly one simulated release after timely preparation", async () => {
    const p = ports();
    const consumer = reservationConsumer();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      if (operation === "release-ownership") consumer.requestPreparation();
      await perform(operation, signal);
    };
    const outcome = await run(p);
    consumer.consume(outcome);
    expect(consumer.state.requests).toBe(1);
    expect(consumer.state.authorizations).toBe(1);
    expect(consumer.state.releases).toBe(1);
    expect(consumer.state.held).toBe(false);
    expect(outcome.status).toBe(0);
    expect(outcome.cleanupOk).toBe(true);
    expect(outcome.ownership).toBe("release-authorized");
    expect(p.events.filter((event) => event === "release-ownership")).toHaveLength(1);
  });

  it.each([
    "shutdown",
    "reap",
    "remove-assets",
    "verify-restoration",
    "release-ownership",
  ] as const)("retains ownership when %s fails", async (failure) => {
    const p = ports();
    p.observations.failure = failure;
    const outcome = await run(p);
    expect(outcome.status).not.toBe(0);
    expect(outcome.cleanupOk).toBe(false);
    expect(outcome.ownership).toBe("retain");
  });

  it("retains and preserves the child status when cleanup fails", async () => {
    const p = ports();
    p.observations.childStatus = 42;
    p.observations.failure = "reap";
    const outcome = await run(p);
    expect(outcome.status).toBe(42);
    expect(outcome.cleanupOk).toBe(false);
    expect(outcome.ownership).toBe("retain");
  });

  it("does not authorize when a late cleanup failure is observed", async () => {
    const p = ports();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      await perform(operation, signal);
      if (operation === "release-ownership") p.observations.cleanupFailure = true;
    };
    const outcome = await run(p);
    expect(outcome.status).not.toBe(0);
    expect(outcome.cleanupOk).toBe(false);
    expect(outcome.ownership).toBe("retain");
  });

  it("retains when timely preparation replaces observations with a cleanup failure", async () => {
    const p = ports();
    const consumer = reservationConsumer();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      if (operation === "release-ownership") consumer.requestPreparation();
      await perform(operation, signal);
      if (operation === "release-ownership") {
        p.observations = { ...p.observations, cleanupFailure: true };
      }
    };
    const outcome = await run(p);
    consumer.consume(outcome);
    expect(consumer.state.requests).toBe(1);
    expect(consumer.state.releases).toBe(0);
    expect(consumer.state.authorizations).toBe(0);
    expect(consumer.state.held).toBe(true);
    expect(outcome.status).not.toBe(0);
    expect(outcome.cleanupOk).toBe(false);
    expect(outcome.ownership).toBe("retain");
  });

  it("does not remove assets when fulfilled reap reports failure and the child remains owned", async () => {
    const p = ports();
    const consumer = reservationConsumer();
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      if (operation === "reap") {
        p.events.push(operation);
        p.observations.cleanupFailure = true;
        return;
      }
      if (operation === "release-ownership") consumer.requestPreparation();
      await perform(operation, signal);
    };
    const outcome = await run(p);
    consumer.consume(outcome);
    expect(p.events).toContain("reap");
    expect(p.owned.has("child")).toBe(true);
    expect(p.events).not.toContain("remove-assets");
    expect(p.events).not.toContain("release-ownership");
    expect(p.owned.has("overlay")).toBe(true);
    expect(consumer.state.requests).toBe(0);
    expect(consumer.state.releases).toBe(0);
    expect(consumer.state.held).toBe(true);
    expect(outcome.status).not.toBe(0);
    expect(outcome.cleanupOk).toBe(false);
    expect(outcome.ownership).toBe("retain");
  });

  it.each(["probe", "shutdown", "reap", "release-ownership"] as const)(
    "latches cleanup failure at %s across replacement observations",
    async (failureStage) => {
      const p = ports();
      const consumer = reservationConsumer();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        if (operation === "release-ownership") consumer.requestPreparation();
        await perform(operation, signal);
        p.observations = { ...p.observations, cleanupFailure: operation === failureStage };
      };
      const outcome = await run(p);
      consumer.consume(outcome);
      expect(outcome.status).not.toBe(0);
      expect(outcome.cleanupOk).toBe(false);
      expect(outcome.ownership).toBe("retain");
      expect(consumer.state.held).toBe(true);
      expect(consumer.state.authorizations).toBe(0);
      expect(consumer.state.releases).toBe(0);
    },
  );

  it.each([
    ["INT", 130],
    ["TERM", 143],
  ] as const)(
    "preserves caller %s during shutdown before a later exit",
    async (kind, expectedStatus) => {
      const p = ports();
      const controller = new AbortController();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        await perform(operation, signal);
        if (operation === "shutdown") controller.abort(kind);
        if (operation === "reap") p.observations = { ...p.observations, childStatus: 42 };
      };
      const outcome = await runGuest(ubuntu, p, controller.signal);
      expect(outcome.status).toBe(expectedStatus);
      expect(outcome.cleanupOk).toBe(true);
      expect(p.events).toContain("verify-restoration");
    },
  );

  it.each([
    ["INT", 130],
    ["TERM", 143],
  ] as const)(
    "preserves observed %s during shutdown across a fresh record",
    async (kind, expectedStatus) => {
      const p = ports();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        await perform(operation, signal);
        if (operation === "shutdown") p.observations = { ...p.observations, signal: kind };
        if (operation === "reap") p.observations = { ...p.observations, signal: null };
      };
      const outcome = await run(p);
      expect(outcome.status).toBe(expectedStatus);
      expect(outcome.cleanupOk).toBe(true);
      expect(p.events).toContain("verify-restoration");
    },
  );

  it.each(["INT", "TERM"] as const)(
    "preserves an earlier child failure before caller %s",
    async (kind) => {
      const p = ports();
      const controller = new AbortController();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        await perform(operation, signal);
        if (operation === "probe") p.observations = { ...p.observations, childStatus: 42 };
        if (operation === "shutdown") controller.abort(kind);
      };
      const outcome = await runGuest(ubuntu, p, controller.signal);
      expect(outcome.status).toBe(42);
      expect(outcome.cleanupOk).toBe(true);
      expect(p.events).toContain("verify-restoration");
    },
  );

  it.each(["probe", "reap"] as const)(
    "fails when overflow is first reported at %s",
    async (stage) => {
      const p = ports();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        await perform(operation, signal);
        if (operation === stage) p.observations = { ...p.observations, overflow: true };
      };
      const outcome = await run(p);
      expect(outcome.status).not.toBe(0);
      expect(p.events).toContain(stage);
    },
  );

  it("retains ownership for an unsettled acquisition after interruption", async () => {
    const p = ports();
    const controller = new AbortController();
    let entered: () => void = () => {};
    let open: () => void = () => {};
    const entry = new Promise<void>((resolve) => {
      entered = resolve;
    });
    const gate = new Promise<void>((resolve) => {
      open = resolve;
    });
    const perform = p.perform.bind(p);
    p.perform = async (operation, signal) => {
      if (operation === "acquisition") {
        p.events.push(operation);
        entered();
        await gate;
        return;
      }
      await perform(operation, signal);
    };
    const pending = runGuest(ubuntu, p, controller.signal);
    await Promise.race([
      entry,
      pending.then(() => {
        throw new Error("Acquisition was not entered");
      }),
    ]);
    controller.abort("INT");
    const outcome = await pending;
    expect(outcome.status).toBe(130);
    expect(outcome.cleanupOk).toBe(false);
    expect(outcome.ownership).toBe("retain");
    expect(p.events).not.toContain("release-ownership");
    open();
    await gate;
  });

  it("uses distinct synthetic assets and fresh proof on a repeat without changing the baseline", async () => {
    const baseline = { identity: "baseline-1", entries: [] as string[] };
    const baselineBefore = structuredClone(baseline);
    const sentinel = { identity: "unrelated", content: "unchanged" };
    const sentinelBefore = structuredClone(sentinel);
    const created: { overlay: string; seed: string }[] = [];
    const active = new Set<string>();
    const storage = new Map<string, object>([
      ["baseline", baseline],
      ["sentinel", sentinel],
    ]);

    function isolatedPorts(runId: string): FakePorts {
      const p = ports();
      const perform = p.perform.bind(p);
      p.perform = async (operation, signal) => {
        if (operation === "overlay") {
          const assets = { overlay: `${runId}/overlay`, seed: `${runId}/seed` };
          created.push(assets);
          active.add(assets.overlay);
          active.add(assets.seed);
          storage.set(assets.overlay, { kind: "overlay" });
          storage.set(assets.seed, { kind: "seed" });
        }
        await perform(operation, signal);
        if (operation === "remove-assets") {
          active.delete(`${runId}/overlay`);
          active.delete(`${runId}/seed`);
          storage.delete(`${runId}/overlay`);
          storage.delete(`${runId}/seed`);
        }
      };
      return p;
    }

    const first = isolatedPorts("run-one");
    const firstOutcome = await run(first);
    expect(firstOutcome.status).toBe(0);
    expect(active.size).toBe(0);
    expect(baseline).toEqual(baselineBefore);
    const second = isolatedPorts("run-two");
    second.nonce = "second-synthetic-nonce";
    second.observations.report = report();
    const stale = await run(second);
    expect(stale.status).not.toBe(0);
    expect(second.events.filter((event) => event === "overlay")).toHaveLength(1);
    const fresh = isolatedPorts("run-three");
    fresh.nonce = "third-synthetic-nonce";
    fresh.observations.report = { ...report(), nonce: fresh.nonce };
    const freshOutcome = await run(fresh);
    expect(freshOutcome.status).toBe(0);
    expect(fresh.events.filter((event) => event === "overlay")).toHaveLength(1);
    expect(created).toEqual([
      { overlay: "run-one/overlay", seed: "run-one/seed" },
      { overlay: "run-two/overlay", seed: "run-two/seed" },
      { overlay: "run-three/overlay", seed: "run-three/seed" },
    ]);
    expect(active.size).toBe(0);
    expect(storage.get("baseline")).toBe(baseline);
    expect(storage.get("sentinel")).toBe(sentinel);
    expect(storage.size).toBe(2);
    expect(baseline).toEqual(baselineBefore);
    expect(sentinel).toEqual(sentinelBefore);
  });
});
