# 0022: Run CI in parallel lanes and verify locally with one command

Date: 2026-12-26. Status: implemented under the owner's request to optimize the pipelines and local testing; measured on the first pull request. Amends [0014](0014-ci-scope-and-caching.md), [0016](0016-ci-test-tiering.md), [0018](0018-ci-feedback-and-cache-budgets.md) and [0020](0020-dependency-notice-generation.md).

## Context

One `desktop` job per operating system ran every Go, Rust, supply-chain and packaging step in sequence. The last warm-cache run on `main` ([40691741419](https://github.com/agiledevel/talos-pilot/actions/runs/40691741419)) took:

| Job                      | Seconds | Largest steps                                                      |
| ------------------------ | ------- | ------------------------------------------------------------------ |
| renderer                 | 158     | —                                                                  |
| desktop (ubuntu-22.04)   | 322     | Production build 67, cache restore 56, system packages 52          |
| desktop (macos-15)       | 365     | Production build 90, Rust tests 75                                 |
| desktop (windows-2022)   | 450     | Production build 88, Go checks 85, Rust tests 65, notices 49       |
| desktop (macos-15-intel) | 899     | Production build 286, Rust tests 157, cache restore 92, notices 59 |

Notices, contracts, the inventory and most advisory scans do not depend on the system that runs them, yet several ran on every one. Notices also ran twice per system, because Tauri's build hook repeats them. Locally there was no single command: a contributor ran about 20 commands by hand and read all their output.

## Decision

- **Four lanes.** `shared` runs platform-independent checks once on Linux. `helper`, `rust` and `package` run on every desktop runner, side by side. No check or feature set was removed; `cargo test --doc` was added. `contracts:check` ran on every system and now runs only in the Linux `rust` lane: it compares generated text with committed files, and its generator is an example of the crate. `audit:go` moved to Linux too, but scans each shipped target, because every target links different packages.
- **Same required check.** `Foundation checks result` still fails unless every wanted lane passed on every runner. Evidence reuse requires `shared` and all nine lane jobs of the three pull request runners. Runs from before this change are not accepted as evidence.
- **Two cache families.** `rust-v3` holds debug and `package-v3` holds release dependencies. The native workflow reads `package-v3` and saves nothing, which removes a third family with nearly the same content. Maintenance keeps two entries per family, runner and ref and drops older key versions.
- **No release build for advisories.** With the GTK advisories gone ([0006](0006-gtk3-advisory-applicability.md)), every record is a crate outside the resolved graph. The executable symbol scan had no remaining subject and was removed.
- **Pinned scanner binary.** `cargo-audit` is downloaded with a recorded SHA-256 instead of relying on the runner image or compiling it.
- **One local command.** `pnpm verify` selects checks from the changed paths, runs independent lanes in parallel and prints one line per check, the first failure and the log path. Unknown paths select everything. Heavy runs from other checkouts wait on a loopback port, which the system frees when a run ends for any reason. Git hooks run only the fast part.
- **Smaller debug builds.** Development builds keep line tables for first-party code and no debug information for dependencies. CI used environment variables for part of this before.
- **Faster test runners.** Vitest runs scripts in Node and only renderer tests in jsdom. Playwright runs tests within a file in parallel.

## Measured effect

Local, on the development host (24 threads), 2026-12-26: `pnpm verify --all` ran 28 checks in 127 seconds, including a cold debug build, both Rust feature sets, the native suite and the production build. The same steps add up to 338 seconds. Unit tests went from 7 to about 4 seconds and browser tests from 31 to 16 seconds when run alone.

Hosted, in seconds per job, on the first pull request:

| Lane     | System       | No cache ([51868599821](https://github.com/agiledevel/talos-pilot/actions/runs/51868599821)) | Warm cache ([51869832966](https://github.com/agiledevel/talos-pilot/actions/runs/51869832966)) |
| -------- | ------------ | -------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| shared   | ubuntu-22.04 | 85                                                                                           | 73                                                                                             |
| renderer | ubuntu-22.04 | failed                                                                                       | 135                                                                                            |
| helper   | ubuntu-22.04 | 82                                                                                           | 13                                                                                             |
| helper   | macos-15     | 120                                                                                          | not run                                                                                        |
| helper   | windows-2022 | 119                                                                                          | 91                                                                                             |
| rust     | ubuntu-22.04 | 471                                                                                          | 264                                                                                            |
| rust     | macos-15     | 449                                                                                          | 179                                                                                            |
| rust     | windows-2022 | 523                                                                                          | 280                                                                                            |
| package  | ubuntu-22.04 | 353                                                                                          | 151                                                                                            |
| package  | macos-15     | 483                                                                                          | not run                                                                                        |
| package  | windows-2022 | 599                                                                                          | 266                                                                                            |

The renderer job of the first run failed at an early step, and that was fixed before the second run. With a warm cache the slowest desktop lane took 280 seconds instead of 450. Two macOS jobs were cancelled in the warm run, because GitHub had no free macOS runner within 15 minutes; both had passed in the run before. `main`, with its Intel macOS runner, is not measured yet. **CodeQL for Rust is now the longest required check**, at 528 and 545 seconds in these runs. It runs whenever Rust inputs changed. Extraction takes about 200 seconds and queries about 240, and neither has a setting that keeps the analysis complete.

## Alternatives

- **Drop Rust CodeQL on pull requests and keep it on `main`.** It would halve the feedback time for Rust changes but weakens a required security check. Rejected by the owner on 2026-12-26: the application handles cluster credentials.
- **Skip Rust lanes for renderer-only changes.** The package lane still runs and sets the feedback time, so the extra evidence rules would save runner minutes only.
- **Larger or self-hosted runners.** Rejected: cost, and untrusted pull requests on a persistent host.

## Consequences and verification

A pull request starts ten desktop jobs (`shared` and nine lane jobs) instead of three, and three of them use macOS runners. A push to `main` starts six macOS jobs, one above the limit of five concurrent macOS jobs on the free plan, so one of them waits. The first run after this change is cold on every lane.

Unit tests cover the lane evidence, cache retention and check selection. Workflows pass the pinned actionlint and ShellCheck. The lanes, the required result and the Windows archive fix ran on GitHub as described above. Six macOS jobs on `main`, the cache sizes after several merges and the reuse of pull request evidence are unverified until the first merges.

macOS capacity is the remaining risk. A job that waits longer than 15 minutes for a runner is cancelled and fails the required result. Run the failed jobs again; it is not a code failure.
