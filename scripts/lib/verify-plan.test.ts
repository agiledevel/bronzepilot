import { describe, expect, it } from "vitest";
import {
  VERIFY_GROUPS,
  VERIFY_LANES,
  firstFailure,
  groupsForPaths,
  lanesForGroups,
  stripAnsi,
  testTotals,
} from "./verify-plan";

const groups = (...paths: string[]): string[] => [...groupsForPaths(paths)].sort();
const every = [...VERIFY_GROUPS].sort();

describe("local check selection", () => {
  it("runs only text checks for documentation and nothing for no change", () => {
    expect(groups("docs/design.md", ".agents/roles/review.md")).toEqual(["docs", "quick"]);
    expect(groups()).toEqual([]);
  });

  it("selects the checks whose inputs a source change can affect", () => {
    expect(groups("src/features/charts/chartData.ts")).toEqual([
      "browser",
      "docs",
      "native",
      "package",
      "quick",
    ]);
    expect(groups("tests/e2e/shell.spec.ts")).toEqual(["browser", "docs", "quick"]);
    for (const path of ["scripts/test-native.ts", "scripts/build-helper.ts"]) {
      expect(groups(path)).toContain("native");
    }
    expect(groups("scripts/go-format-check.ts")).toContain("go");
    expect(groups("src/lib/ipc/client.ts")).toContain("native");
    expect(groups("src-tauri/src/lib.rs")).toEqual(["docs", "native", "package", "quick", "rust"]);
    expect(groups("helper/internal/talos/probe.go")).toContain("supply");
    expect(groups("docs/design.md", "src-tauri/tests/ipc.rs")).toContain("rust");
  });

  it("runs everything for manifests, workflows, schemas and unknown paths", () => {
    for (const path of [
      "package.json",
      "src-tauri/Cargo.lock",
      "src-tauri/tauri.conf.json",
      "helper/go.mod",
      "proto/helper/v1/envelope.proto",
      ".github/workflows/check.yml",
      "docs/verification/dependency-inventory.json",
      "unknown.bin",
    ]) {
      expect([path, groups(path)]).toEqual([path, every]);
    }
  });

  it("keeps the builds that write one executable in a single ordered lane", () => {
    const lanes = lanesForGroups(new Set(VERIFY_GROUPS));
    const names = lanes.map((lane) => lane.steps.map((step) => step.name));
    expect(names).toContainEqual(["test:native", "desktop:build", "production:check"]);
    expect(names.flat().sort()).toEqual(
      VERIFY_LANES.flatMap((lane) => lane.steps.map((step) => step.name)).sort(),
    );
    expect(new Set(names.flat()).size).toBe(names.flat().length);
    expect(lanesForGroups(new Set(["package"]))).toEqual(
      VERIFY_LANES.filter((lane) => lane.group === "package"),
    );
  });
});

describe("compact output", () => {
  it("shows the first failure with bounded context", () => {
    const log = ["one", "", "two", "three", "error[E0308]: mismatched types", "detail"];
    expect(firstFailure(log.join("\n"))).toEqual(["two", "three", log[4], "detail"]);
    expect(firstFailure(`FAIL ${"x".repeat(400)}`)[0]).toHaveLength(201);
    const plain = Array.from({ length: 40 }, (_, index) => `line ${String(index)}`);
    expect(firstFailure(plain.join("\n"))).toEqual(plain.slice(-18));
  });

  it("counts executed tests from each runner and stays silent otherwise", () => {
    expect(
      testTotals("test result: ok. 12 passed; 0 failed\ntest result: ok. 3 passed; 0 failed"),
    ).toBe("15 passed");
    expect(testTotals(" Test Files  2 passed (2)\n      Tests  469 passed (469)")).toBe(
      "469 passed",
    );
    expect(testTotals("  31 passed (16.2s)")).toBe("31 passed");
    expect(testTotals("[linux #0-0] 4 passing (1s)\n[linux #0-1] 5 passing (5s)")).toBe("9 passed");
    expect(testTotals("Finished in 562ms")).toBe("");
  });

  it("removes colour sequences", () => {
    expect(stripAnsi("\u001b[31mFAIL\u001b[0m one")).toBe("FAIL one");
  });
});
