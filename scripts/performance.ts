import { pathToFileURL } from "node:url";
import type { Readable, Writable } from "node:stream";
import { checkBudgets } from "./lib/performance/budgets.ts";
import { measure } from "./lib/performance/measure.ts";

const inputLimit = 8 * 1024 * 1024;
const outputLimit = 1024 * 1024;
const deadlineMs = 30000;

type InputResult =
  | { bytes: Buffer }
  | { failure: "size" | "timeout" | "input" | "interrupted" | "terminated"; code: number };

/** The caller owns the streams and supplies cancellation for the reader and pending write. */
export interface CliPorts {
  input: Readable;
  output: Writable;
  errors: Writable;
  signal: AbortSignal;
}

/** Write a single bounded JSON result, returning false before writing on overflow. */
export function writeResult(
  output: Writable,
  value: unknown,
  callback?: (error?: Error | null) => void,
): boolean {
  const serialized = JSON.stringify(value);
  if (serialized === undefined || Buffer.byteLength(serialized) + 1 > outputLimit) return false;
  output.write(`${serialized}\n`, callback);
  return true;
}

function readInput(input: Readable, signal: AbortSignal): Promise<InputResult> {
  return new Promise((resolve) => {
    const buffer = Buffer.allocUnsafe(inputLimit);
    let size = 0;
    const finish = (result: InputResult) => {
      clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
      input.off("data", data).off("end", end).off("error", failure).off("close", failure).pause();
      resolve(result);
    };
    const cancel = () => {
      finish(
        signal.reason === "SIGTERM"
          ? { failure: "terminated", code: 143 }
          : { failure: "interrupted", code: 130 },
      );
    };
    const failure = () => finish({ failure: "input", code: 2 });
    const data = (chunk: unknown) => {
      if (!Buffer.isBuffer(chunk) && typeof chunk !== "string") {
        failure();
        return;
      }
      const length = typeof chunk === "string" ? Buffer.byteLength(chunk) : chunk.length;
      if (length > inputLimit - size) {
        finish({ failure: "size", code: 2 });
        return;
      }
      if (typeof chunk === "string") buffer.write(chunk, size, length, "utf8");
      else chunk.copy(buffer, size);
      size += length;
    };
    const end = () => finish({ bytes: buffer.subarray(0, size) });
    const timer = setTimeout(() => finish({ failure: "timeout", code: 2 }), deadlineMs);
    if (signal.aborted) {
      cancel();
    } else if (input.readableEnded) {
      end();
    } else if (input.destroyed) {
      failure();
    } else {
      signal.addEventListener("abort", cancel, { once: true });
      input.on("end", end).on("error", failure).on("close", failure).on("data", data);
    }
  });
}

// Scan before JSON.parse can erase duplicate keys. Arrays have no keys.
function inputProblem(document: string): "depth" | "duplicate keys" | undefined {
  const scopes: Array<Set<string> | null> = [];
  let quotedFrom = -1;
  let escaped = false;
  for (let index = 0; index < document.length; index += 1) {
    const char = document[index];
    if (quotedFrom < 0) {
      if (char === '"') quotedFrom = index;
      else if (char === "{" || char === "[") {
        scopes.push(char === "{" ? new Set() : null);
        if (scopes.length > 16) return "depth";
      } else if (char === "}" || char === "]") scopes.pop();
      continue;
    }

    if (escaped) escaped = false;
    else if (char === "\\") escaped = true;
    else if (char === '"') {
      const keys = scopes.at(-1);
      if (keys) {
        let next = index + 1;
        while (next < document.length && " \t\r\n".includes(document.charAt(next))) next += 1;
        if (document[next] === ":") {
          const key: unknown = JSON.parse(document.slice(quotedFrom, index + 1));
          if (typeof key === "string") {
            if (keys.has(key)) return "duplicate keys";
            keys.add(key);
          }
        }
      }
      quotedFrom = -1;
    }
  }
  return undefined;
}

type WriteOutcome = "written" | "failed" | "cancelled";

function sendResult(output: Writable, result: unknown, signal: AbortSignal): Promise<WriteOutcome> {
  return new Promise((resolve) => {
    if (signal.aborted) {
      resolve("cancelled");
      return;
    }
    if (!output.writable) {
      resolve("failed");
      return;
    }
    let fallback: NodeJS.Immediate | undefined;
    let finished = false;
    const finish = (outcome: WriteOutcome) => {
      if (finished) return;
      finished = true;
      if (fallback !== undefined) clearImmediate(fallback);
      output.off("error", failed).off("close", failed);
      signal.removeEventListener("abort", cancel);
      resolve(outcome);
    };
    const failed = () => finish("failed");
    const cancel = () => finish("cancelled");
    signal.addEventListener("abort", cancel, { once: true });
    output.once("error", failed).once("close", failed);
    try {
      if (
        !writeResult(output, result, (error) => {
          if (finished) return;
          if (error) fallback = setImmediate(failed);
          else finish("written");
        })
      )
        failed();
    } catch {
      failed();
    }
  });
}

/** Read one document and write one result, releasing owned listeners on every exit. */
export async function runCli(
  command: string,
  { input, output, errors, signal }: CliPorts,
): Promise<number> {
  const fail = (reason: string, code = 2) => {
    errors.write(`performance: ${reason}\n`);
    return code;
  };
  if (command !== "measure" && command !== "check") return fail("invalid command");
  const read = await readInput(input, signal);
  if ("failure" in read) return fail(read.failure, read.code);
  if (signal.aborted) return signal.reason === "SIGTERM" ? 143 : 130;

  let value: unknown;
  try {
    const document = new TextDecoder("utf-8", { fatal: true }).decode(read.bytes);
    const problem = inputProblem(document);
    if (problem) return fail(problem);
    value = JSON.parse(document);
  } catch {
    return fail("malformed input");
  }
  let result: ReturnType<typeof checkBudgets> | ReturnType<typeof measure>;
  try {
    result = command === "measure" ? measure(value) : checkBudgets(value);
  } catch {
    return fail(
      command === "measure" ? "invalid observations or trace" : "invalid comparison or trace",
    );
  }
  const outcome = await sendResult(output, result, signal);
  if (outcome === "cancelled" || signal.aborted) return signal.reason === "SIGTERM" ? 143 : 130;
  if (outcome === "failed") return fail("output");
  return result.status === "overrun" ? 1 : 0;
}

if (process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const controller = new AbortController();
  const interrupt = () => controller.abort("SIGINT");
  const terminate = () => controller.abort("SIGTERM");
  process.on("SIGINT", interrupt).on("SIGTERM", terminate);
  process.stderr.on("error", () => {
    process.exitCode = 2;
  });
  let code: number;
  try {
    code = await runCli(process.argv.length === 3 ? (process.argv[2] ?? "") : "", {
      input: process.stdin,
      output: process.stdout,
      errors: process.stderr,
      signal: controller.signal,
    });
  } finally {
    process.off("SIGINT", interrupt).off("SIGTERM", terminate);
  }
  // A blocked pipe can keep Node alive after setting exitCode.
  if (code === 130 || code === 143) process.exit(code);
  process.exitCode = code;
}
