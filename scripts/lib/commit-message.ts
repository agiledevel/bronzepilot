const TYPES = ["build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "test"];
const HEADER = new RegExp(`^(?:${TYPES.join("|")})(?:\\([a-z0-9-]+\\))?!?: \\S`, "u");
const MAX_HEADER = 100;

/** Reviews the first line of a commit message; an empty list accepts it. */
export function reviewCommitMessage(message: string): readonly string[] {
  const header = message.split("\n", 1)[0] ?? "";
  // Git writes these headers itself.
  if (/^(?:Merge |Revert "|fixup! |squash! )/u.test(header)) {
    return [];
  }
  const failures: string[] = [];
  if (!HEADER.test(header)) {
    failures.push(`Expected "type(scope): summary" with one of: ${TYPES.join(", ")}.`);
  }
  if (header.length > MAX_HEADER) {
    failures.push(
      `The first line has ${String(header.length)} of ${String(MAX_HEADER)} characters.`,
    );
  }
  return failures;
}
