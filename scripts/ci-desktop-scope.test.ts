import { describe, expect, it } from "vitest";
import { scope } from "./lib/ci-desktop-scope-fixture";

describe("CI scope CLI evidence boundary", () => {
  it("reuses documentation changes only from genuinely executed ancestor analysis", async () => {
    const result = await scope();
    expect(result.output).toContain("rust=false");
    expect(result.log).toContain("REUSE (not a fresh execution)");
    expect((await scope({ missingEvidence: true })).output).toContain("rust=true");
  });

  it("does not hide an unverified Rust change behind a later documentation edit", async () => {
    const result = await scope({ paths: ["src-tauri/src/lib.rs", "docs/ledger.md"] });
    expect(result.output).toContain("rust=true");
    expect(result.output).toContain("javascript-typescript=false");
  });

  it("fails closed on an unreadable API, malformed evidence, or changed base", async () => {
    for (const scenario of [{ apiFailure: true }, { malformed: true }, { newBase: true }]) {
      const result = await scope(scenario);
      expect(result.output).toContain("rust=true");
      expect(result.output).not.toContain("=false");
    }
  });

  it("never skips or queries previous evidence on main, release, manual or scheduled runs", async () => {
    for (const event of ["push", "workflow_call", "workflow_dispatch", "schedule"]) {
      const result = await scope({ event });
      expect(result.requests).toBe(0);
      expect(result.output).not.toContain("=false");
    }
  });
});
