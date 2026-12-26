# Bronzepilot

Bronzepilot is a local desktop cockpit for Talos Linux and Kubernetes: Tauri 2 and Rust, a bundled Go helper for Talos and Helm, and a Svelte 5 renderer. The versions in `.node-version`, `rust-toolchain.toml`, `helper/go.mod` and `package.json` are the pins of record. Use English.

## Goal and scope

Start with the [implementation plan](docs/implementation-plan.md) for an owner-launched delivery run; it is the work queue, and [milestones 3 to 9](docs/later-milestones.md) are outlined separately. Otherwise work only on the assigned task. The [design](docs/design.md) is the locked baseline; read the sections for your work before architecture or feature work. Check current `origin/main` first. GitHub issues and pull requests hold live plans, state and evidence; no ledger, status log or launch prompt is kept in the repository. Never start from a notification, an old plan in Git history or an unassigned pull request.

A material change to the stack, release scope, security boundaries or platform targets needs an owner decision, recorded in the design or a linked decision under `docs/decisions/`. Routine implementation, fixes, documentation and verification inside the assigned scope need no confirmation.

## Mandatory skills

Open each applicable guide before the work, even if the harness does not load it. Work that crosses domains uses all of them. `CLAUDE.md` imports this file.

| Task | Read |
| --- | --- |
| Implement an assigned issue | [issue-runner](.agents/skills/issue-runner/SKILL.md) |
| Commit, run or troubleshoot checks, prepare a pull request | [quality-gates](.agents/skills/quality-gates/SKILL.md) |
| Rust services, adapters, concurrency, storage | [bronzepilot-rust](.agents/skills/bronzepilot-rust/SKILL.md) |
| Tauri commands, channels, capabilities, sidecar, packaging | [bronzepilot-tauri](.agents/skills/bronzepilot-tauri/SKILL.md) and Rust |
| Svelte components, rune state, Skeleton, Bits UI, accessibility | [bronzepilot-svelte](.agents/skills/bronzepilot-svelte/SKILL.md) and TypeScript |
| TypeScript models, runtime validation, IPC types | [bronzepilot-typescript](.agents/skills/bronzepilot-typescript/SKILL.md) |
| Browser flows, native specs, rendered UI evidence | [e2e-testing](.agents/skills/e2e-testing/SKILL.md) |
| Go helper | [quality standards](docs/quality.md) and [helper protocol](docs/protocol/helper-v1.md) |

[svelte](.agents/skills/svelte/SKILL.md), [svelte-tooling](.agents/skills/svelte-tooling/SKILL.md) and [sveltekit](.agents/skills/sveltekit/SKILL.md) are framework references; open the relevant page only. The project does not use SvelteKit. Project skills take precedence.

## Roles

Use distinct sessions even when roles share a model. Check the actual model, provider and effort before work and record them on the issue. No OpenRouter. Use only these routes and the equivalents in [orchestration](.agents/roles/orchestration.md#provider-and-session-selection).

| Role | Model and effort | Responsibility |
| --- | --- | --- |
| [Orchestrator](.agents/roles/orchestration.md) | GPT-6.3 ASTRA **medium** | Select eligible work, send forms, coordinate checks and merges. Never implement, approve or edit a verdict. |
| [Planner](.agents/roles/planning.md) | GPT-6.3 ASTRA **high** | One detailed plan on the issue. No implementation or review. |
| [Contract author](.agents/roles/contract.md) | GPT-6.1 TERRA **medium** | Lock and correct acceptance tests, diagnose repeated failures. Never implements. |
| [Implementer](.agents/skills/issue-runner/SKILL.md) | Claude Haiku 5.5 **high**; GPT-6.2 SOL **high** for [hard work](.agents/roles/orchestration.md#choose-the-implementer) | One writer per issue. Runs its own checks, commits through hooks, prepares the pull request. Never changes locks, starts review or merges. |
| [Intermittent reviewer](.agents/roles/review.md) | GPT-6.2 SOL **high** | One focused question at an integration point, in a session that did not implement the issue. |
| [Junction reviewer](.agents/roles/review.md) | GPT-6.3 ASTRA **high** | Independent formal verdict on each pull request. Never reviews work it planned, coordinated, contracted or implemented. |

A single assigned session outside a delivery run follows the same steps and still gets a separate review pass over the final diff.

## How we work

1. **Issue.** One GitHub issue per outcome with its plan key, acceptance criteria, dependencies and exclusions. Up to [two independent implementations](.agents/roles/orchestration.md#parallel-eligibility) plus one read-only plan ahead. Branch `feat/N-slug`, `fix/N-slug` or `docs/N-slug` from `origin/main` in a separate worktree. Use `~/.cache/bronzepilot-scratch/N/`, never `/tmp`. Preserve others' work.
2. **Plan and contract.** The planner links the issue and exact base. For new executable behavior the first commit is `test(<scope>): contract for #N`. Tests are locked, stubs are fillable. A wrong lock goes to the contract author for [independent correction](.agents/roles/contract.md#correct-a-locked-test).
3. **Implement.** Run `pnpm install --frozen-lockfile` per worktree. Follow the plan and its size budget. A new dependency needs a concrete capability, a maintenance, licence, platform and advisory review, and an exact pin.
4. **Gate.** Keep hooks enabled. Run `pnpm verify`: it selects the affected checks, runs them in parallel and queues heavy runs from every worktree. [quality-gates](.agents/skills/quality-gates/SKILL.md) covers details and failures.
5. **Verify.** Run `pnpm verify` on the committed head before review, and `pnpm verify --all` for a milestone or release candidate. Browser mocks never prove native, packaging or cluster behavior. Name every environment that ran and every applicable check that did not.
6. **Review.** The junction reviewer posts PASS or BLOCK for the exact source and target. Credentials, encryption, migrations, operation dispatch, IPC capabilities and cluster mutations are **core**: the whole diff is reviewed and the affected checks run again on the final head.
7. **Merge.** Require an active assignment, PASS, green required checks and the [pull request template](.github/pull_request_template.md) with `Closes #N`, or `Refs #N` while an owner action or a later result is open. The branch must be up to date with `main`. Push only your own branch, after a rebase with `--force-with-lease`. Never push to `main`.
8. **Stop.** Three gate failures with one cause go to the contract author for diagnosis. After a second BLOCK allow one more bounded correction and recheck. Stop for the owner at two diagnosis cycles, a third BLOCK, a disputed verdict or about a day of active work. Park the issue with evidence and options, and continue independent work. Do not retry unchanged work.

Use the [delegated approvals](.agents/roles/orchestration.md#delegated-approvals) without asking.

**Never default irreversible or external choices.** Outside that list stop the issue, keep safe work on its branch and ask the owner. This covers data loss, destructive migrations, shared history, credentials, permissions, repository or CI settings, public exposure, weaker security or privacy, paid services, changes to the design and releases. Agents never tag, release, sign or change repository settings.

**Compact output.** Every role saves the complete private stdout and stderr of each attempt under `~/.cache/bronzepilot-scratch/N/`, without secrets or personal data. Capture the original exit status before any preview and propagate it. Preserve first failures and all required evidence. Read summaries first, then open the exact saved detail for failures, uncertainty, verification and review. Never rerun to recover omitted context. Apply the [compact output procedure](.agents/roles/orchestration.md#compact-output) at dispatch and at every handoff.

## Clusters and hosts

- Only disposable fixtures named in a [fixture allowlist](docs/verification/fixtures/talos-c4-disposable.md) may be contacted or changed, with synthetic credentials and the [runbook](docs/verification/fixtures/runbook.md). Amend the allowlist before an action it does not name.
- Existing owner clusters, ambient `kubectl` or `talosctl` contexts, the `Win11 Jump` virtual machine and existing containers are always off limits.
- Kubernetes-only fixtures use kind on the existing Docker daemon, node images pinned by digest and cluster names starting with `bronzepilot-`.
- Change host networking only by the exact recorded remediation, and restore it in the same session.

## Boundaries

- Rust owns credentials, cluster clients, storage, operations and shutdown. Go owns Talos and Helm semantics through upstream libraries. The renderer uses typed application IPC and bounded projections.
- Views, application services, transport adapters and persistence stay separate. No business logic in Svelte components or Tauri command wrappers.
- The renderer never gets generic shell execution, broad file access, cluster credentials or a direct cluster connection.
- Generated code and contracts change only through their source and generator.

## Rules

### Code

- Small modules with clear ownership. Prefer the simplest design that meets the acceptance criteria; add an abstraction only for shared behavior that exists.
- Validate untrusted data at runtime boundaries. Use explicit domain types, exhaustive state machines and structured errors that keep action, target and cause.
- No `any`, unchecked casts, non-null assertions, `unsafe`, or production `unwrap` and `expect`. A local exception explains its invariant and is verified.
- Bound buffers, concurrency, retained data, retries and timeouts. Every watch, terminal, port forward, process and background task has an owner and a cleanup path.
- Conflicting mutations need a backend operation lock and durable state before dispatch.
- Document public APIs with rustdoc, TSDoc, `@component` comments and Go doc comments: purpose, units, errors, cancellation and sensitive fields, not the signature.
- Remove dead code. Never present placeholders or mock-only behavior as finished features.

### Security and privacy

- Keep secrets out of logs, telemetry, browser persistence, fixtures, process arguments, environment variables, plaintext storage, issues and pull requests.
- Expected failures never panic, fall back silently or lose their cause. Redact sensitive values in errors.
- Never disable a check, weaken strict types, add a broad suppression or widen an advisory exception to make a change pass.

### Interface

- Follow the [desktop shell layout](docs/design.md#desktop-shell-layout) and [decision 0009](docs/decisions/0009-desktop-shell-layout.md). Check light and dark mode at 1280×800, 1024×700 and 720×480.
- The affected cluster, context and target stay visible wherever an action could hit the wrong one.
- Every data view has loading, empty, stale, unauthorized, unsupported and failure states where they can occur. A partial result is never shown as complete.
- Status is text as well as color. Everything works from the keyboard, with visible focus and focus return.

### Documentation

- Update contracts, workflows, setup and recovery guidance in the same change as the behavior.
- Record a consequential technical decision under `docs/decisions/` with context, choice, alternatives, consequences and verification.
- Put unfinished work in an issue with acceptance criteria. No unexplained TODOs.

## Tests

[Quality standards](docs/quality.md) are normative. Test behavior a user or caller can observe, including failure paths. A regression test must fail without its fix; check that once. Browser tests use role and text locators and wait on observable conditions, never on time. Talos lifecycle claims need a disposable real cluster. Report failed and unexecuted checks with their reason; a skipped check is not a pass.
