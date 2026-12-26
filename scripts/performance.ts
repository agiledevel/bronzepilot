import { pathToFileURL } from "node:url";
import type { Readable, Writable } from "node:stream";

/** Owned streams and cancellation for a single bounded performance command. */
export interface CliPorts {
  input: Readable;
  output: Writable;
  errors: Writable;
  signal: AbortSignal;
}

/** Write a complete result only if its encoded JSON is within the output limit. */
export function writeResult(_output: Writable, _value: unknown): boolean {
  throw new Error("output contract not implemented");
}

/** Consume one document, disposing readers and timers on completion or cancellation. */
export async function runCli(_command: string, _ports: CliPorts): Promise<number> {
  return 2;
}

if (process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.stderr.write("performance contract not implemented\n");
  process.exitCode = 2;
}
