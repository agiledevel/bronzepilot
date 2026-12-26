import { readFileSync } from "node:fs";
import process from "node:process";

import { reviewCommitMessage } from "./lib/commit-message.ts";

/** Commit-message hook: Git passes the path of the message file. */
const path = process.argv[2];
if (path === undefined) {
  throw new Error("Pass the path of the commit message file.");
}
const failures = reviewCommitMessage(readFileSync(path, "utf8"));
if (failures.length > 0) {
  process.stderr.write(`${failures.join("\n")}\n`);
  process.exitCode = 1;
}
