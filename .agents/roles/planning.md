# Plan one issue

Only GPT-6.3 ASTRA **high** in a fresh session. Work read-only in the repository and publish the plan on the assigned issue. Never create a plan file.

## Issue plan

Start with `Plan [TPnn] · #N`, the planner session and the exact `origin/main` SHA. Keep one current version. It must be detailed enough to implement without rediscovering requirements.

1. State the operator's journey, the observable difference and excluded work. Separate observations from hypotheses.
2. Cite design sections, decisions, contracts, existing tests, reused code and merged dependencies. List every expected write path, including tests and generated files, and conflicts under [parallel eligibility](orchestration.md#parallel-eligibility).
3. Give ordered steps with paths, types, inputs, outputs, failure and cancellation behavior, ownership and affected consumers. State numeric limits for every new buffer, stream, task or cache.
4. For rendered changes specify content, states, keyboard and pointer paths, focus return and the three window sizes.
5. Map 3–10 observable acceptance checks to tests, their intended failure, commands and evidence class: deterministic, browser mock, native, or real cluster. Name fixtures and platforms that are missing.
6. Confirm the implementer that the implementation plan names, or give the [reason](orchestration.md#choose-the-implementer) to change it. Give a size estimate against the 800-line warning, review risks, the intermittent review trigger and whether the change is core.

## Decision form

Send **one grouped choice form** per issue during planning. Never ask about delegated approvals, settled behavior or routine reversible engineering choices.

- **Question** — what should an operator experience, and in which situation?
- **Recommended option first** — benefit, cost, risk and what is harder to change later.
- **Other options** — with their consequences, including deferral.
- **Decision type** — “Reversible, recommendation applies at [UTC deadline]” or “Explicit answer required, [work] waits”.

An unanswered **reversible product choice** takes the stated default two hours after delivery: a normal revert undoes it, and it is not on the never-default list. Check for an answer first. Everything in the [never-default list](../../AGENTS.md#how-we-work) waits for an explicit answer. Record options, answer and affected criteria on the issue, and durable decisions in the design or `docs/decisions/`.
