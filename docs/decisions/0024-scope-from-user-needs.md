# 0024: Extend v1 from user needs and publish a read-only preview

Date: 2026-12-26. Status: accepted by the owner. Changes sections 5, 7 and 9 of the [design](../design.md). Nothing here is implemented yet. [0027](0027-argo-cd-and-flux.md) adds Argo CD and Flux.

## Context

The feature list came from comparing tools, not from what their users report. The [user needs review](../user-needs.md) checked it against public issues, Hacker News and Reddit. The list held up, but it missed smaller daily needs, placed some read views after the risky actions that depend on them, and planned no public build before all eight milestones were done.

## Decision

1. **Add to v1** every group in [section 2](../user-needs.md#2-add) of the review: Talos safety and access, daily Kubernetes work, interaction, and file copy with the debug tools.
2. **Move earlier:** read-only Pod logs and read-only etcd health to milestone 2, current CPU and memory to milestone 4, and on-demand etcd snapshots before the first change in milestone 5.
3. **Defer past v1:** JSON Patch for Talos, the Talos process list, and searching Helm repositories. The topology view stays in v1.
4. **Lock clusters.** Each profile has a read-only lock. Imported clusters start locked and are unlocked once, per cluster. Clusters created in the app start unlocked. Rust enforces the lock where it dispatches operations, so no control can bypass it.
5. **Publish a read-only preview after milestone 2.** It needs the new name, a licence and qualified packages for each platform it is offered on. The owner approves and tags it.
6. **Rename the project** before that preview, because another public Talos tool already uses the name.
7. **Accept the open plan changes** of the [UI and UX review](../ux-review.md#2-change-in-the-milestone-2-plan), with the corrections in [section 6](../user-needs.md#6-corrections-to-the-ui-and-ux-review) of the user needs review.

## Alternatives

- **Leave file copy, debug containers and the support bundle until after v1.** This was the recommendation, because they add privileged paths. The owner chose to include them. Each needs its own threat review before code.
- **Keep the lock off by default.** Less friction, but the first contact with an existing production cluster would then be unprotected.
- **Publish only the complete v1.** Real use would then be seen only after everything is built.

## Consequences

The first release grows, mostly in milestones 2 and 4. The preview shortens the time to real feedback and makes packaging, the name and the licence urgent. A locked cluster shows its actions as unavailable with the reason, so users learn what unlocking does.

## Verification

Each packet carries its own acceptance criteria. The lock is accepted only with a test that sends every mutating command to a locked profile and sees each one rejected in Rust. The k9s lock [missed one action](https://github.com/derailed/k9s/issues/4293), so the test must enumerate the commands rather than list examples.
