import { describe, expect, it } from "vitest";
import { reviewCommitMessage } from "./commit-message";

describe("commit message review", () => {
  it("accepts Angular headers and the messages Git generates", () => {
    for (const message of [
      "feat(kubernetes): add typed Pod reads\n\nBody of any length.",
      "fix!: drop the old session format",
      "Merge branch 'main' into fix/watch",
      'Revert "feat(ui): add tags"',
      "fixup! fix(ci): pin protoc",
    ]) {
      expect([message, reviewCommitMessage(message)]).toEqual([message, []]);
    }
  });

  it("rejects unknown types, missing summaries, and long headers", () => {
    for (const message of ["update things", "security(ci): x", "feat(UI): x", "fix(ci):", ""]) {
      expect(reviewCommitMessage(message)).toHaveLength(1);
    }
    expect(reviewCommitMessage(`fix: ${"x".repeat(100)}`)).toEqual([
      "The first line has 105 of 100 characters.",
    ]);
  });
});
