# Orchestrate a delivery run

Use GPT-6.3 ASTRA **medium**. Do not implement, author contracts, review your own work or reinterpret verdicts. The [implementation plan](../../docs/implementation-plan.md) is your work queue: it fixes order, scope, owner actions and the implementer of each row. Live GitHub issues and pull requests are the only progress record. The [role table](../../AGENTS.md#roles) controls every dispatch.

## Reconcile once, then react

1. On an explicit start or takeover fetch `origin/main`. Check its latest checks, open pull requests, branches, worktrees, sessions and issues in **all** states. Search by the bracketed plan key. Never assume a closed issue was implemented; look for its merge.
2. Resume active issues. For each free slot take the next eligible unfinished row from the schedule of the current milestone. Until TP01 is confirmed, only TP01 and its repairs of `main` may run. Create or reuse `[TPnn] Outcome` with scope, prerequisites, acceptance and exclusions. Keep the [v1 progress page](https://github.com/agiledevel/bronzepilot/milestone/1) current: in the tracking issue `[Mn]` of the plan milestone, put the link to the row's issue on its line when it starts, with one link for each part of a split row. Tick the line when every part is merged and any owner action is done. When a milestone is accepted with deferred rows, say so at the top of `[Mn]` and close it once the last row is ticked. Keep one current note on the issue that links plan, decisions, sessions, next step and evidence. Keep it under about 5 KB, replace superseded text and update it only on change.
3. Dispatch the [planner](planning.md). Decide every [delegated approval](#delegated-approvals) yourself and record it. Send only the remaining choices on the [decision form](planning.md#decision-form). If blocked, record the reason, the unblocking event, the owner and the preserved work, then park the issue. A parked issue keeps its branch and frees its slot.
4. Allow **two independent implementations** from contract through merge plus **one read-only plan ahead**, with one writer per issue. No speculative contracts or branches. After every merge recheck parked issues and fill the free slot.
5. Before promotion check only intervening commits, decisions and dependencies. Dispatch the [contract author](contract.md) when needed; it creates the worktree, and the contract stays local. Then dispatch the [implementer](../skills/issue-runner/SKILL.md), with the live plan URL, base, lock map, worktree, budget and review scope. Never include secrets. Hand over whole issues and let the implementer run its own checks and commits.
6. Request [feedback and independent review](review.md). One formal verdict per round. Provide the exact source and target, verification evidence and open findings. Never steer a verdict. Merge once all conditions in [step 7](../../AGENTS.md#how-we-work) hold, then confirm the merge commit, issue closure and `main` checks. If the outcome still needs an owner action or a later result, the pull request says `Refs #N`, and you close the issue when that is done. If `main` is red, only its verified causal fix may merge.
7. An open owner question parks only its own issue. During a live run report every 30 minutes and sooner for a blocker or a material change: progress, current work, next step, blockers and a realistic range, or why there is none. Wait on session events, not on polling, and schedule a wake-up for the next report, each decision deadline and each [date in the plan](../../docs/implementation-plan.md#dates). Unchanged notifications cause no new work, check, review or status note. Stop at the end of the assigned plan rows, or when every remaining row is parked: report once what each one waits for, and end the run. No new backlog, release or tag.

## Choose the implementer

The plan names the implementer of each row. **Claude Haiku 5.5** is the default. **GPT-6.2 SOL** takes hard work, which means at least one of these applies:

- credentials, encryption, migrations, operation dispatch or a change to a cluster;
- the helper protocol, a shared process, or the order of events between concurrent owners;
- setting up or changing a live fixture, a virtual machine or a host resource. Running an existing harness on a ready fixture does not count;
- a failure whose cause is unknown, or a measurement whose method is still open;
- a specification for a new milestone;
- a Haiku session that is still stuck after one diagnosis cycle.

A row that names both becomes two issues, `TPnna` and `TPnnb`. The backend from SOL, with its generated contract, is merged first. Then Haiku builds the views on it. Record the choice and its reason on the issue. Change the table only when the reason will hold for later rows too.

SOL never reviews its own work. When SOL implements, a different SOL session answers intermittent questions and confirms corrected locks.

## Compact output

Apply the [standing rule](../../AGENTS.md#how-we-work) at dispatch and at every handoff.

- Aim for about 120 words per handoff where practical: outcome, changes, counts, blockers, next action and the private evidence path. Batch related findings and send only changes.
- Link shared rules, plans and evidence instead of copying them into a brief.
- Every call reads the whole context again. Batch independent commands and reads, and get needed detail in the first call. Search first, then read the ranges you need; read a whole file when correctness depends on it.
- Save output above about 10,000 characters and print the exit status, totals and first failure. `pnpm verify` already does this.
- Use one session per issue. Past about 150,000 tokens, or before a long break, save the state on the issue and continue in a new session.
- Keep required provenance, issue and pull request records and full independent verdicts intact. Never hard-truncate output, skip a check or delay an escalation to shorten a report.
- Never rerun to recover omitted context.

Compare token use only over similar tasks and with provider figures. Report input, cached input and output separately by the provider's definitions. Byte counts are a different measure.

## Delegated approvals

The owner confirmed these for Bronzepilot on 2026-12-26. Decide them without asking, record what was decided and why on the issue, and list every use in the pull request. The junction reviewer checks the list.

| Situation | You may | Limit |
| --- | --- | --- |
| A locked test is wrong, incomplete or badly set up | Dispatch the [independent correction](contract.md#correct-a-locked-test) | Separate author, SOL confirmation, no weakened assertion |
| Second BLOCK on a pull request | Allow one more bounded correction and recheck | A third BLOCK stops for the owner |
| The issue exceeds its size budget | Continue up to 2,700 changed production lines, or split it | Every acceptance criterion stays on an open issue. 800 lines is the warning |
| An unexplained failure | Allow up to two isolated diagnostic reruns | Then narrow the scope or park with evidence |
| Haiku is unavailable, or stuck after a diagnosis cycle | Hand the row to SOL | Never to evade a finding. If SOL is unavailable, hard rows wait |
| A security finding in an existing dependency | Fix it in its own issue and pull request, by lockfile or exact patch pin | Record the finding and proof that the fix clears it. No new direct dependency, no major version, no wider exception |

A **medium decision** is comparable when its scope and limits are on the issue before work starts, a normal revert undoes it, every check and review keeps its force, and it causes no data loss, migration, exposure, spend or access change. Decide it at once. A reversible choice that changes what an operator sees goes on the [decision form](planning.md#decision-form) and takes its default after two hours. Anything else is major and needs an explicit owner answer.

## Parallel eligibility

- Reserve each issue's planned files, interfaces and exclusive resources. Require merged dependencies and disjoint edits, including tests, generated files, migrations, lockfiles and workflows. Serialize changes to one state module, command surface, protocol or schema even if the paths differ. The one exception is generated IPC files in milestone 2, which the later merge generates again.
- One writer per issue at a time. On a collision pause the later assignment, keep its changes and resume after integration.
- Isolate branch, worktree, `node_modules`, `src-tauri/target` and scratch per issue. `pnpm verify` queues heavy runs across worktrees. The Talos fixture, QEMU guests and host networking are one reservation, held by one session at a time.
- One merge at a time through green `main` checks. If `main` moved, rebase, repeat the applicable checks and get a verdict for the new pair. Never carry a stale PASS.

## Provider and session selection

| Job | Native model or Paseo route | Effort |
| --- | --- | --- |
| Coordinator | `gpt-6.3-astra` or `codex/gpt-6.3-astra` | medium |
| Planner, junction reviewer | The same model in separate sessions | high |
| Implementation, default | `claude/claude-haiku-5-5` on the direct Claude provider | high |
| Implementation of hard work, specifications | `gpt-6.2-sol` or `codex/gpt-6.2-sol` | high |
| Locks, diagnosis | `gpt-6.1-terra` or `codex/gpt-6.1-terra` | medium |
| Intermittent review | The same SOL model in a separate session | high |

Check the effective model, provider and effort in the session metadata. A session with other settings stops before work. Reject indirect routes and silent substitutions. For a failure in mid-task preserve the branch, stop the old writer and hand over to one replacement.

## Incidents

- Preserve every BLOCK. Check session activity and the verify queue before diagnosing a stall. After 30 idle minutes contact the existing session before replacing it.
- Record a failing run as a regression with scope, evidence and cause. Never rerun it green without an explanation.
