---
name: quality-gates
description: Use before commits, local verification or pull request preparation and when any check fails.
---

# Quality gates

[docs/quality.md](../../../docs/quality.md) defines the required evidence. This guide covers how to produce it quickly.

## 1. Commands

| Stage | Command |
| --- | --- |
| Commit | Hooks format staged files and check the message. Stage explicit paths and read `git diff --staged`. |
| Push | The hook runs `pnpm verify --only quick,docs`. |
| Before review | `pnpm verify` runs every check that the branch's changes can affect. |
| Milestone or release candidate | `pnpm verify --all` |
| One area | `pnpm verify --only rust,go` |

`pnpm verify` compares the branch with `origin/main`, including uncommitted files. It runs independent lanes in parallel and prints one line per check, the first failure and the path of each full log under `~/.cache/talos-pilot-scratch/verify/`. Heavy runs from other worktrees wait for each other. An unknown path selects every check.

| Group | Checks |
| --- | --- |
| `quick` | Format, lint with types, Svelte diagnostics, unit tests |
| `docs` | Relative links and anchors |
| `browser` | Playwright flows on the mock transport |
| `rust` | Format, Clippy and tests for both feature sets, doctests, rustdoc, generated contracts |
| `go` | Format, vet, tests, race tests, module checksums |
| `supply` | npm, Rust and Go advisories, advisory records, inventory, notices |
| `native` | WebDriver suite in the real Tauri application |
| `package` | Production build and test-surface exclusion |

Live fixtures, installed packages, other operating systems, Trivy and CodeQL are not part of it. Name them as unexecuted when they apply. After a dependency change delete `node_modules`, run `pnpm install --frozen-lockfile`, then `pnpm inventory:generate` and `pnpm notices:generate` before the checks. A used `node_modules` can hide a failure that CI sees.

## 2. Never bypass a check

- No hook bypass, suppression, `any`, double cast, skipped or focused test, sleep, lowered threshold or wider advisory exception.
- Never hand-edit generated contracts, notices, manifests or the inventory.
- Preserve the first failure. Read the saved log before running anything again. Never rerun unchanged work to get a pass.
- When two checks contradict each other, stop and report it.

## 3. Reuse

Search before writing a helper. Extract on the second use into the module that owns the concept.

## 4. Commits

`type(scope): summary` with `build`, `chore`, `ci`, `docs`, `feat`, `fix`, `perf`, `refactor`, `revert` or `test`. Use a lowercase imperative summary without a final period, an explanatory body when the reason is not obvious, and `Refs: #N`. Never amend published commits.
