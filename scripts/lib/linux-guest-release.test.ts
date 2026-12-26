import { describe, expect, it, vi } from "vitest";
import { runGuest } from "./linux-guests";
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
    let reservation = true;
    let releases = 0;
    p.perform = async (operation, signal) => {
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
      await Promise.race([
        entry,
        pending.then(() => {
          throw new Error("Preparation was not entered");
        }),
      ]);
      await vi.advanceTimersByTimeAsync(120_000);
      const outcome = await pending;
      expect(outcome.status).not.toBe(0);
      expect(outcome.cleanupOk).toBe(false);
      expect(outcome.ownership).toBe("retain");
      if (outcome.ownership === "release-authorized") {
        reservation = false;
        releases += 1;
      }
      expect(reservation).toBe(true);
      expect(releases).toBe(0);
      const captured = { ...outcome };
      if (late === "resolve") resolveGate();
      else rejectGate(new Error("synthetic late rejection"));
      await vi.advanceTimersByTimeAsync(0);
      expect(outcome).toEqual(captured);
      expect(reservation).toBe(true);
      expect(releases).toBe(0);
    } finally {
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
    p.perform = async (operation, signal) => {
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
      await Promise.race([
        entry,
        pending.then(() => {
          throw new Error("Preparation was not entered");
        }),
      ]);
      elapsed = 120_001;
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
    const outcome = await run(p);
    const releases = outcome.ownership === "release-authorized" ? 1 : 0;
    expect(outcome.status).toBe(0);
    expect(outcome.cleanupOk).toBe(true);
    expect(p.events.filter((event) => event === "release-ownership")).toHaveLength(1);
    expect(releases).toBe(1);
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

  it("uses fresh proof and overlay on a synthetic repeated invocation", async () => {
    const first = ports();
    const firstOutcome = await run(first);
    expect(firstOutcome.status).toBe(0);
    const second = ports();
    second.nonce = "second-synthetic-nonce";
    const stale = await run(second);
    expect(stale.status).not.toBe(0);
    expect(second.events).toContain("overlay");
    expect(second.sentinel.unchanged).toBe(true);
    const fresh = ports();
    fresh.nonce = "third-synthetic-nonce";
    fresh.observations.report = { ...report(), nonce: fresh.nonce };
    const outcome = await run(fresh);
    expect(outcome.status).toBe(0);
    expect(fresh.events.filter((event) => event === "overlay")).toHaveLength(1);
    expect(first.owned).not.toBe(fresh.owned);
    expect(fresh.sentinel.unchanged).toBe(true);
  });
});
