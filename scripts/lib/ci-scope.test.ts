import { describe, expect, it } from "vitest";
import { desktopJobsPassed, isCommitSha, isDocumentationPath, parseWorkflowRuns } from "./ci-scope";

const verified = "b49ca11000000000000000000000000000000000";

describe("desktop scope path classification", () => {
  it("treats Markdown under docs, root Markdown, and agent guidance as documentation", () => {
    for (const path of [
      "docs/ci-release.md",
      "docs/verification/automation.md",
      "README.md",
      "CHANGELOG.md",
      ".agents/skills/bronzepilot-rust/SKILL.md",
      ".agents/skills/svelte/agents/openai.yaml",
    ]) {
      expect([path, isDocumentationPath(path)]).toEqual([path, true]);
    }
  });

  it("treats checked inputs, workflows, and nested Markdown outside docs as code", () => {
    for (const path of [
      "docs/verification/dependency-inventory.json",
      // Legal artifacts are build inputs: `pnpm notices:check` runs before the
      // Tauri build and compares these exact bytes, so a documentation-only
      // classification would let stale analysis reuse a changed input.
      "legal/THIRD-PARTY-NOTICES.txt",
      "legal/third-party-manifest.json",
      "legal/sources/registry.json",
      "legal/sources/README.md",
      "legal/sources/upstream/kube-LICENSE.txt",
      ".github/workflows/check.yml",
      "src-tauri/src/lib.rs",
      "helper/README.md",
      "assets/README.md",
      "docs/protocol/schema.proto",
      "package.json",
    ]) {
      expect([path, isDocumentationPath(path)]).toEqual([path, false]);
    }
  });
});

describe("GitHub API payload validation", () => {
  it("accepts only full lowercase commit SHAs", () => {
    expect(isCommitSha(verified)).toBe(true);
    for (const value of ["b49ca11", "--upload-pack=x", verified.toUpperCase(), 7, undefined]) {
      expect(isCommitSha(value)).toBe(false);
    }
  });

  it("keeps the API order of workflow runs and rejects malformed entries", () => {
    expect(
      parseWorkflowRuns({
        workflow_runs: [
          { id: 2, head_sha: verified, status: "completed" },
          { id: 1, head_sha: verified.replace("b", "c") },
        ],
      }),
    ).toEqual([
      { id: 2, headSha: verified },
      { id: 1, headSha: verified.replace("b", "c") },
    ]);
    expect(() => parseWorkflowRuns({ message: "Not Found" })).toThrow("workflow_runs");
    expect(() => parseWorkflowRuns({ workflow_runs: [{ id: 1, head_sha: "main" }] })).toThrow(
      "head commit SHA",
    );
    expect(() => parseWorkflowRuns({ workflow_runs: [{ id: "1", head_sha: verified }] })).toThrow(
      "numeric id",
    );
  });

  it("counts a run as desktop evidence only when every lane ran on every runner and passed", () => {
    const job = (name: string, conclusion: string | null) => ({ name, conclusion });
    const complete = [
      job("renderer", "success"),
      job("shared", "success"),
      ...["helper", "rust", "package"].flatMap((lane) =>
        ["ubuntu-22.04", "macos-15", "windows-2022"].map((runner) =>
          job(`${lane} (${runner})`, "success"),
        ),
      ),
    ];
    expect(desktopJobsPassed({ jobs: complete })).toBe(true);

    for (const missing of complete.slice(1)) {
      const jobs = complete.filter((entry) => entry !== missing);
      expect([missing.name, desktopJobsPassed({ jobs })]).toEqual([missing.name, false]);
      for (const conclusion of ["failure", "skipped", null]) {
        const changed = [...jobs, job(missing.name, conclusion)];
        expect([missing.name, desktopJobsPassed({ jobs: changed })]).toEqual([missing.name, false]);
      }
    }
    // The Intel runner is optional, but its failure still disqualifies the run.
    expect(
      desktopJobsPassed({ jobs: [...complete, job("rust (macos-15-intel)", "failure")] }),
    ).toBe(false);
    // A skipped matrix is reported as one unexpanded job per lane.
    expect(
      desktopJobsPassed({
        jobs: ["shared", "helper", "rust", "package"].map((name) => job(name, "skipped")),
      }),
    ).toBe(false);
    expect(() => desktopJobsPassed({ message: "Not Found" })).toThrow("jobs list");
  });
});
