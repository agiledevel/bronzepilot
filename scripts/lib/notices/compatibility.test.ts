import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

import { MANIFEST_PATH } from "./render";

/**
 * Licence identifiers that were reviewed as compatible with GPL-3.0-only
 * (docs/decisions/0026-gpl-3-licence.md). Add one only after the same review.
 */
const COMPATIBLE: ReadonlySet<string> = new Set([
  "0BSD",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "CC0-1.0",
  "ISC",
  "MIT",
  "MPL-2.0",
  "Unicode-3.0",
  "Unlicense",
  "Zlib",
]);

/** Splits an expression into the licences that may apply, ignoring grouping. */
function identifiers(expression: string): string[] {
  return expression
    .replace(/[()]/gu, "")
    .split(/\s+(?:AND|OR)\s+/u)
    .map((part) => part.trim());
}

describe("licences of redistributed components", () => {
  it("are all reviewed as compatible with the application licence", () => {
    const manifest = JSON.parse(readFileSync(resolve(MANIFEST_PATH), "utf8")) as {
      components: { name: string; selectedLicense: string; version: string }[];
    };
    expect(manifest.components.length).toBeGreaterThan(0);
    const unreviewed = manifest.components
      .filter((component) =>
        identifiers(component.selectedLicense).some((id) => !COMPATIBLE.has(id)),
      )
      .map((component) => `${component.name}@${component.version}: ${component.selectedLicense}`);
    expect(unreviewed).toEqual([]);
  });
});
