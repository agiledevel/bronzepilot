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

/** The caller owns the streams and supplies a signal for the foreground reader. */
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

// Count nesting before parsing and ignore delimiters in JSON strings.
function excessiveDepth(document: string): boolean {
  let depth = 0;
  let quoted = false;
  let escaped = false;
  for (const char of document) {
    if (escaped) escaped = false;
    else if (quoted && char === "\\") escaped = true;
    else if (char === '"') quoted = !quoted;
    else if (!quoted && (char === "[" || char === "{")) {
      depth += 1;
      if (depth > 16) return true;
    } else if (!quoted && (char === "]" || char === "}")) {
      depth -= 1;
    }
  }
  return false;
}

function sendResult(output: Writable, result: unknown): Promise<boolean> {
  return new Promise((resolve) => {
    if (!output.writable) {
      resolve(false);
      return;
    }
    let fallback: NodeJS.Immediate | undefined;
    const finish = (ok: boolean) => {
      if (fallback !== undefined) clearImmediate(fallback);
      output.off("error", failed).off("close", failed);
      resolve(ok);
    };
    const failed = () => finish(false);
    output.once("error", failed).once("close", failed);
    try {
      if (
        !writeResult(output, result, (error) => {
          if (error) fallback = setImmediate(failed);
          else finish(true);
        })
      )
        finish(false);
    } catch {
      finish(false);
    }
  });
}

/** Read one document and return its command status, releasing reader ownership on every exit. */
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
    if (excessiveDepth(document)) return fail("depth");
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
  if (!(await sendResult(output, result))) return fail("output");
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
  try {
    process.exitCode = await runCli(process.argv.length === 3 ? (process.argv[2] ?? "") : "", {
      input: process.stdin,
      output: process.stdout,
      errors: process.stderr,
      signal: controller.signal,
    });
  } finally {
    process.off("SIGINT", interrupt).off("SIGTERM", terminate);
  }
}
