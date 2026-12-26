---
name: issue-runner
description: Use when assigned to implement a Bronzepilot issue. Covers setup, locked contracts, checks, pull request, fixes and cleanup.
---

# Run one assignment

Read [AGENTS.md](../../../AGENTS.md). You implement the assigned outcome, run your own checks and own the branch until handoff. Read locked tests freely but never edit them. Never choose new work, change models or start a review.

## 1. Start

1. Read the issue with `gh issue view N --comments` and its plan. Stop for a closed assignment, a missing plan, an open decision or an unmet dependency; check the actual merge.
2. Fetch `origin/main`. Continue in the worktree and branch that the contract author or an earlier session handed over. If there is none, create `../bronzepilot-worktrees/N-slug` with branch `feat/N-slug`, `fix/N-slug` or `docs/N-slug`. Stop if another session still writes there or it holds changes that nobody handed over.
3. Run `node scripts/dev-toolchain.ts` and `pnpm install --frozen-lockfile` in the worktree. The install also restores the Git hooks. Save output in `~/.cache/bronzepilot-scratch/N/`.
4. Read the skills for the affected files and [quality-gates](../quality-gates/SKILL.md).

## 2. Contract

Verify that the contract commit is the one recorded on the issue and that the locked tests match the current criteria. If a test asserts the wrong outcome, misses a criterion or cannot fail for the right reason, send the evidence to the contract author through whoever started that session, hand over the clean worktree and wait. Documentation-only work needs no contract.

## 3. Implement

Fill the stubs and stay within the plan. Split large changes into serial testable slices. Run focused checks after each change:

| Change | Focused check |
| --- | --- |
| Renderer logic | `pnpm exec vitest run <files>` |
| Rendered state | `pnpm exec playwright test <file> -g <name>` |
| Rust | `cargo test --manifest-path src-tauri/Cargo.toml --locked <filter>` |
| Go | `go test ./<package>` in `helper/` |
| Native spec only | `pnpm test:native --no-build` reuses the last build; it is not evidence |
| Contract or schema | `pnpm contracts:generate`, then review the diff |

## 4. Verify and hand over

1. Run `pnpm verify` on the committed head. Fix what it reports. Three failures with one cause go to the contract author.
2. For rendered changes inspect the affected states as in [e2e-testing](../e2e-testing/SKILL.md#rendered-evidence).
3. Push and open the pull request with the [template](../../../.github/pull_request_template.md). List evidence by class, checks that did not run and why, decisions and follow-up issues. Write `Refs #N` instead of `Closes #N` when the outcome still needs an owner action or a later result. Attach no secrets.
4. Give the orchestrator the pull request number and the exact source and target commits.
5. After a BLOCK pause while the contract author adds locks in your worktree. Then fix all findings together, repeat the affected checks and ask for a recheck. If `main` moved, rebase and push with `--force-with-lease`.

## 5. Finish

After the merge confirm that `main` is green, and that the issue closed if the pull request said `Closes #N`. Return the merge commit, evidence totals, diff size, follow-ups and owner questions in about 120 words. Stop your processes. Remove only your own scratch files and clean worktree. Never discard local edits.
