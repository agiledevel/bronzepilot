import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import process from "node:process";

import { headingAnchors, relativeLinks } from "./lib/docs-links.ts";

/** Checks that every relative link in tracked or new Markdown has a target. */
const root = resolve(import.meta.dirname, "..");
const files = execFileSync(
  "git",
  ["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "*.md"],
  { cwd: root, encoding: "utf8" },
)
  .split("\0")
  .filter((file) => file !== "" && existsSync(join(root, file)));

const failures: string[] = [];
let checked = 0;
for (const file of files) {
  const source = join(root, file);
  const markdown = readFileSync(source, "utf8");
  for (const link of relativeLinks(markdown)) {
    checked += 1;
    const target = link.path === "" ? source : resolve(dirname(source), link.path);
    const label = `${file}:${String(link.line)} -> ${link.path}${link.anchor === "" ? "" : `#${link.anchor}`}`;
    if (relative(root, target).startsWith("..") || !existsSync(target)) {
      failures.push(`error: ${label}: no such file`);
    } else if (
      link.anchor !== "" &&
      target.endsWith(".md") &&
      !headingAnchors(readFileSync(target, "utf8")).has(link.anchor)
    ) {
      failures.push(`error: ${label}: no such heading`);
    }
  }
}
if (failures.length > 0) {
  process.stderr.write(`${failures.join("\n")}\n`);
  process.exitCode = 1;
}
console.log(
  `Checked ${String(checked)} relative links in ${String(files.length)} Markdown files; ${String(failures.length)} broken.`,
);
