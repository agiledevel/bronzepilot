import { createServer } from "node:net";
import { describe, expect, it, vi } from "vitest";
import { acquireRunQueue } from "./run-queue";

async function freePort(): Promise<number> {
  const server = createServer();
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  await new Promise<void>((resolve) => server.close(() => resolve()));
  if (address === null || typeof address === "string") {
    throw new Error("expected a TCP address");
  }
  return address.port;
}

describe("local run queue", () => {
  it("admits a second run only after the first one releases", async () => {
    const port = await freePort();
    const order: string[] = [];
    const onWait = vi.fn<() => void>();
    const first = await acquireRunQueue({ port, timeoutMs: 1000, retryMs: 5 });
    const second = acquireRunQueue({ port, timeoutMs: 5000, retryMs: 5, onWait }).then(
      (release) => {
        order.push("second admitted");
        return release;
      },
    );
    await vi.waitFor(() => expect(onWait).toHaveBeenCalledOnce());
    order.push("first released");
    await first();
    await (
      await second
    )();
    expect(order).toEqual(["first released", "second admitted"]);
  });

  it("fails after the wait limit instead of running beside the holder", async () => {
    const port = await freePort();
    const release = await acquireRunQueue({ port, timeoutMs: 1000 });
    await expect(acquireRunQueue({ port, timeoutMs: 20, retryMs: 5 })).rejects.toThrow(
      `127.0.0.1:${String(port)}`,
    );
    await release();
  });
});
