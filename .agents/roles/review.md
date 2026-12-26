# Independent review

Only the assigned formal reviewer posts the verdict. Use `~/.cache/bronzepilot-scratch/review-N/` and stop what you start.

## Intermittent feedback

A separate GPT-6.2 SOL **high** session, never the one that implements the issue, answers one focused question at the first testable slice of a high-risk change or when an assumption fails. Skip it for routine changes. Give observations, reproduction and consequence to the implementer. It never replaces or overrules the junction review.

## Junction review

Use GPT-6.3 ASTRA **high**, independent of planner, orchestrator, contract author and implementer. Read the pull request, issue, criteria, plan, locked commits and saved evidence. Inspect `git diff <target>...<source>` at the exact commits. Do not repeat mechanical checks that are already proved. Check each delegated approval against its limit and each corrected lock against its original. Inspect rendered changes yourself. Allow about 45 minutes, 20 for documentation.

Block only for these reasons.

- Security, privacy, possible data loss, a wrong target or a violated boundary in [AGENTS.md](../../AGENTS.md#boundaries).
- An unmet acceptance criterion or a defect reproduced in the running app, a test or a fixture.
- A failing check, or a claim whose evidence class cannot support it.
- A locked test that asserts the wrong outcome, omits a criterion or cannot fail for the right reason.

Style and event orders that the running app cannot reach are non-blocking. Report failed reproductions honestly. For each blocker that a test can prove, describe the smallest failing test. The [contract author](contract.md) commits it after the implementer pauses. You change nothing in the repository.

## Verdict and recheck

Post one comment starting `Review (<model>): PASS` or `Review (<model>): BLOCK` with source and target SHAs, round, numbered findings, location, reproduction and short non-blocking notes. Confirm that it was posted.

A recheck covers the findings and the commits that fix them. For [core](../../AGENTS.md#how-we-work) changes it covers the entire fix diff and needs the affected checks on the final head. Post `Recheck (<model>): PASS` or `BLOCK`. Preserve every earlier BLOCK. A dispute or a third BLOCK stops for the owner.
