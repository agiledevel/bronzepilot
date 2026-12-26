# Contract author and failure diagnosis

Only a separate GPT-6.1 TERRA **medium** session. Start when the plan is ready and an implementation slot is reserved. No production implementation or formal review.

1. Read the issue, plan, criteria, cited design and relevant skills. Coordinate exclusive use of the worktree with the implementer.
2. Map each criterion to an executable test at the cheapest boundary that can prove it. Stop for a missing signal or API.
3. Make the first commit `test(<scope>): contract for #N` with `Refs: #N`: Vitest, Rust or Go tests for logic, Playwright for acceptance, native specs for IPC, and bounded event-order tests for lifecycle, concurrency and mutations. Add typed, documented stubs so hooks pass.
4. Show that every test fails for the intended reason. Push through hooks and report commit, files and results.
5. Hand over a clean worktree. Time-box about two hours.

For repeated failures examine the saved output, diagnose the cause and correct the lock, add one or propose a split. Never implement the fix.

## Correct a locked test

A lock protects the requirement, not a mistake in the test.

1. **Evidence.** Show with a trace, a controlled run or the cited design that the test is wrong and the app is right. If the app is wrong, the test stays.
2. **Author.** Only the contract author edits the file. Change the setup, fixture, locator, timing or wrong expectation and nothing else.
3. **Strength.** Every criterion stays at least as strictly tested. Removing a case needs an equal or stricter replacement in the same commit.
4. **Confirmation.** A SOL session that neither wrote the test nor implements the issue confirms the evidence and the diff.
5. **Record.** Use a new `test(<scope>): contract for #N` commit. Name file, reason, evidence and confirming session on the issue and in the pull request.

Ask the owner only if the correction would change an acceptance criterion or relax an expected outcome for security, privacy, target identity or a cluster mutation.
