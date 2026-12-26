import { createServer } from "node:net";

/** Loopback port that a heavy local run holds for its whole duration. */
export const RUN_QUEUE_PORT = 14204;

/** Options for {@link acquireRunQueue}. */
export interface RunQueueOptions {
  /** Loopback port to hold; every checkout on the host must use the same one. */
  readonly port?: number;
  /** How long to wait for the current holder, in milliseconds. */
  readonly timeoutMs: number;
  /** Delay between attempts, in milliseconds. */
  readonly retryMs?: number;
  /** Called once when another run holds the queue. */
  readonly onWait?: () => void;
}

function hold(port: number): Promise<(() => Promise<void>) | undefined> {
  return new Promise((resolve, reject) => {
    const server = createServer((socket) => {
      socket.destroy();
    });
    server.once("error", (error: NodeJS.ErrnoException) => {
      if (error.code === "EADDRINUSE") {
        resolve(undefined);
      } else {
        reject(error);
      }
    });
    server.listen({ host: "127.0.0.1", port, exclusive: true }, () => {
      resolve(
        () =>
          new Promise((closed) => {
            server.close(() => {
              closed();
            });
          }),
      );
    });
  });
}

/**
 * Waits until no other heavy run is active on this host and returns the release.
 *
 * A listening port is the lock, because the operating system frees it when the
 * process ends for any reason. A lock file would need stale-owner recovery.
 *
 * @throws When the port stays occupied past the timeout or cannot be opened.
 */
export async function acquireRunQueue(options: RunQueueOptions): Promise<() => Promise<void>> {
  const { port = RUN_QUEUE_PORT, timeoutMs, retryMs = 500, onWait } = options;
  const deadline = Date.now() + timeoutMs;
  let waiting = false;
  for (;;) {
    const release = await hold(port);
    if (release !== undefined) {
      return release;
    }
    if (Date.now() >= deadline) {
      throw new Error(
        `Another run, or another program, still holds 127.0.0.1:${String(port)} after the wait limit.`,
      );
    }
    if (!waiting) {
      waiting = true;
      onWait?.();
    }
    await new Promise<void>((resolve) => setTimeout(resolve, retryMs));
  }
}
