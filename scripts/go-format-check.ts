import { execFileSync } from "node:child_process";
import { join } from "node:path";
import process from "node:process";

/** `gofmt -l` lists unformatted files but exits zero, so the list is the result. */
const unformatted = execFileSync("gofmt", ["-l", "."], {
  cwd: join(import.meta.dirname, "..", "helper"),
  encoding: "utf8",
}).trim();
if (unformatted !== "") {
  process.stderr.write(`error: run gofmt -w on:\n${unformatted}\n`);
  process.exitCode = 1;
}
