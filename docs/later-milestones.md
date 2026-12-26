# Milestones 3 to 9

These are outlines. They fix which packet delivers each v1 feature, the order and the likely implementer, so nothing is lost between milestones. They are not detailed enough to implement.

**The first row of every milestone writes its specification**, in the form of [milestone 2](milestone-2.md): result, steps, limits, failure states and gates for each packet. The owner reviews it before the second row starts. That review also checks the current Talos and Kubernetes versions, the [safeguards](user-needs.md#5-safeguards-for-later-packets) that apply, and what operators reported since the last milestone.

Every row that changes a cluster is **core**: the whole diff is reviewed. "Threat review" means that a written review is accepted before any code.

## Milestone 3: creation and configuration

Starts after TP29; TP31b may still be open. TP43 and TP46 also wait for TP31a, which fixes the revision of the read-only preview. Order: `TP40 → TP41 → TP42 → (TP43 → TP44 and TP45 → TP46 → TP47) → TP48 → TP49`.

| Key  | Outcome                                                                                                                                                                                                                                                                                                                                                                    | Implementer               |
| ---- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------- |
| TP40 | Specification written and accepted                                                                                                                                                                                                                                                                                                                                         | SOL                       |
| TP41 | Operation plan, journal and per-target results survive a restart. Rust rejects every change to a locked cluster, proved for every mutating command. A cluster is unlocked deliberately, and locked actions stay visible with the reason                                                                                                                                    | SOL backend, Haiku views  |
| TP42 | Configuration is read, validated, tried as a dry run and compared with the live node or a saved file. Every diff is redacted in the backend                                                                                                                                                                                                                                | SOL backend, Haiku editor |
| TP43 | Configuration is applied at once, staged or tried with a countdown, with a separate reviewed reboot. The app keeps staged drafts and blocks every other change while a try is pending. Try mode needs Talos 1.14.3 or later on the node. Control-plane networking changes one node at a time with a quorum check, and an address change that etcd cannot follow is blocked | SOL                       |
| TP44 | Named patches with target filters, a preview for each node and a result for each node                                                                                                                                                                                                                                                                                      | SOL backend, Haiku views  |
| TP45 | Maintenance mode: verified fingerprint, node identity, and one exact install disk with model, serial and contents                                                                                                                                                                                                                                                          | SOL                       |
| TP46 | A cluster is created: secrets, node configurations, encrypted bundle, exactly one bootstrap, health check                                                                                                                                                                                                                                                                  | SOL backend, Haiku wizard |
| TP47 | Workers and control-plane nodes join an existing cluster                                                                                                                                                                                                                                                                                                                   | SOL backend, Haiku wizard |
| TP48 | Talos access is renewed before it expires. The app asks for a secrets bundle for imported clusters too                                                                                                                                                                                                                                                                     | SOL                       |
| TP49 | Creation, join and every apply mode qualified on a disposable cluster                                                                                                                                                                                                                                                                                                      | SOL                       |

## Milestone 4: Kubernetes management

Starts after TP49. Read and daily actions come first, general editing after them. Order: `TP50 → (TP51 → TP52 → TP53 and TP55 → TP100 → TP54) → TP56 → TP57 → TP58 → (TP101 and TP102) → TP103 → TP104 → TP59`.

The rules for Argo CD and Flux are in [0027](decisions/0027-argo-cd-and-flux.md). TP50 tests their assumptions on kind clusters that it first names in an allowlist, and the owner decides the supported versions and the dry-run rule with it. TP100 comes before every action that changes an object, so TP54, TP56 and TP57 warn about managed objects from the start.

| Key   | Outcome                                                                                                                                                                                            | Implementer                  |
| ----- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- |
| TP50  | Specification written and accepted                                                                                                                                                                 | SOL                          |
| TP51  | Logs of a whole workload with a choice of several containers, which continue across a redeploy with the gap marked                                                                                 | SOL backend, Haiku view      |
| TP52  | Interactive terminal in a container, with resize, exit state and cleanup                                                                                                                           | SOL backend, Haiku view      |
| TP53  | Port forwarding on loopback, with an active list and explicit stop                                                                                                                                 | SOL backend, Haiku view      |
| TP100 | Argo CD and Flux are detected with version, installation type and missing permissions. Every object names its manager, and an edit warns what will happen to it                                    | SOL backend, Haiku views     |
| TP54  | Scale, restart, revisions and rollback, Job from CronJob, suspend and resume                                                                                                                       | SOL backend, Haiku views     |
| TP55  | Current CPU and memory from metrics-server beside requests and limits                                                                                                                              | Haiku                        |
| TP56  | Create, apply, patch, diff, export and delete with conflict handling. Force delete is a separate reviewed action. Deleting an Argo CD application set or a Flux Kustomization needs its typed name | SOL backend, Haiku editor    |
| TP57  | Views and actions for network, storage, configuration, policy, access checks and autoscaling. Secrets are revealed explicitly and edited as text                                                   | SOL for Secrets, Haiku views |
| TP58  | File copy and debug containers. Threat review                                                                                                                                                      | SOL                          |
| TP101 | Flux view: sources, Kustomizations and HelmReleases with a plain failure reason, tree, history, events and suspended objects                                                                       | Haiku                        |
| TP102 | Argo CD view: applications, application sets and projects; why one is not synced or not healthy, linked to Pods, logs and events                                                                   | Haiku                        |
| TP103 | Refresh or reconcile, sync with the list of objects it removes, stop, pause and resume. A locked cluster refuses all of them                                                                       | SOL backend, Haiku views     |
| TP104 | An edit of a managed object becomes a file to commit                                                                                                                                               | Haiku                        |
| TP59  | A complete namespace workflow qualified on Kubernetes 1.35 to 1.37, and Argo CD and Flux on their supported versions                                                                               | SOL                          |

## Milestone 5: safe lifecycle operations

Starts after TP59. The snapshot comes first and uses the journal from TP41. Order: `TP60 → TP61 → TP62 → TP63 → (TP64 → TP65 and TP67) → TP66 → TP68 → TP69`.

| Key  | Outcome                                                                                                                                                      | Implementer               |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------- |
| TP60 | Specification written and accepted                                                                                                                           | SOL                       |
| TP61 | On-demand etcd snapshot, encrypted and checked                                                                                                               | SOL                       |
| TP62 | The engine runs plans with several steps and nodes, stops at a failed check and reconciles after a restart                                                   | SOL                       |
| TP63 | Shutdown, service restart, cordon, drain and uncordon, with disruption budgets shown                                                                         | SOL backend, Haiku views  |
| TP64 | Talos upgrade with an image built from the node's own schematic, platform and SecureBoot state. A mismatch is blocked and an automatic rollback is explained | SOL backend, Haiku wizard |
| TP65 | Kubernetes upgrade through upstream orchestration                                                                                                            | SOL backend, Haiku wizard |
| TP66 | Nodes are removed or reset with a membership check, exact wipe scope and typed identity                                                                      | SOL backend, Haiku wizard |
| TP67 | etcd defragmentation and member removal                                                                                                                      | SOL                       |
| TP68 | Talos support bundle with a chosen recipient, and a debug container on a node. Threat review                                                                 | SOL                       |
| TP69 | Every operation qualified on three control planes, with failures, cancellation and restart                                                                   | SOL                       |

## Milestone 6: backup and recovery

Starts after TP69. Order: `TP70 → TP71 → TP72 → TP73 → TP74`.

| Key  | Outcome                                                                                 | Implementer               |
| ---- | --------------------------------------------------------------------------------------- | ------------------------- |
| TP70 | Specification written and accepted                                                      | SOL                       |
| TP71 | Snapshots with integrity details, age and retention                                     | SOL backend, Haiku views  |
| TP72 | Portable encrypted recovery bundle, exported and imported on a fresh profile            | SOL                       |
| TP73 | Guided restore: snapshot and matching secrets, one recovery bootstrap, verified members | SOL backend, Haiku wizard |
| TP74 | A deliberately broken control plane restored from the bundle                            | SOL                       |

## Milestone 7: Kubernetes completeness

Starts after TP74. Order: `TP80 → (TP81 → TP82 and TP83 → TP84) → TP85 → TP86 → TP87`. The topology view comes last because its demand is weakest.

| Key  | Outcome                                                                           | Implementer              |
| ---- | --------------------------------------------------------------------------------- | ------------------------ |
| TP80 | Specification written and accepted                                                | SOL                      |
| TP81 | Helm releases with values, history, rollback and uninstall                        | SOL backend, Haiku views |
| TP82 | A named chart is reviewed, previewed, installed and upgraded                      | SOL backend, Haiku views |
| TP83 | Custom resource schemas, and columns from labels, fields and server definitions   | Haiku                    |
| TP84 | CPU and memory history when a Prometheus source is configured                     | Haiku                    |
| TP85 | Bulk actions that start with nothing selected and report a result for each object | SOL backend, Haiku views |
| TP86 | Related resources and a light topology view                                       | Haiku                    |
| TP87 | Every Kubernetes row of the design verified, or its missing dependency shown      | SOL                      |

## Milestone 8: release preparation

Starts after TP87. Order: `TP90 → (TP91 → TP94 and TP92 → TP93) → TP95 → TP96`. TP14 and TP10 must be finished before TP95, which tests the final credential vault on every system.

| Key  | Outcome                                                                              | Implementer    |
| ---- | ------------------------------------------------------------------------------------ | -------------- |
| TP90 | Specification written and accepted                                                   | SOL            |
| TP91 | Accessibility and performance checked on the complete app, including a screen reader | SOL            |
| TP92 | User documentation for setup, daily use and recovery                                 | Haiku          |
| TP93 | Packages ready for signing, notarization and the update path. The owner signs        | SOL            |
| TP94 | Kubernetes 1.33 and 1.34 browsing and upgrade paths checked                          | SOL            |
| TP95 | The full version and platform matrix passes on clean systems                         | SOL            |
| TP96 | v1 released by the owner                                                             | Haiku prepares |

## Milestone 9: GitOps lifecycle

An update after v1, so it starts after TP96. It completes Argo CD and Flux management ([0027](decisions/0027-argo-cd-and-flux.md)). Order: `TP110 → (TP111 → TP113 and TP112 → TP114) → TP115 → TP116 → (TP117 and TP118) → TP119 → TP120`.

| Key   | Outcome                                                                                                                                                    | Implementer               |
| ----- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------- |
| TP110 | Specification written and accepted. Threat review for Git credentials, Argo CD sessions and installation rights                                            | SOL                       |
| TP111 | Flux preview: build, diff, objects that would be removed, and the rendered HelmRelease. It states what it could not check                                  | SOL                       |
| TP112 | Argo CD session through a port forward, with its token in the vault and its certificate checked: real diff, rendered manifests and health of each resource | SOL backend, Haiku views  |
| TP113 | Flux sources, credentials, Kustomizations and HelmReleases are created, edited and deleted with a preview                                                  | SOL backend, Haiku views  |
| TP114 | Argo CD applications, application sets, projects and repositories are created, edited and deleted. A rollback shows its diff first                         | SOL backend, Haiku views  |
| TP115 | Git credentials in the vault; clone, commit and push with a reviewed change                                                                                | SOL                       |
| TP116 | Pull requests, deploy keys and rollback by revert                                                                                                          | SOL backend, Haiku views  |
| TP117 | Flux is installed, upgraded, migrated and removed, through its operator or by bootstrap                                                                    | SOL backend, Haiku wizard |
| TP118 | Argo CD is installed, upgraded, backed up and removed                                                                                                      | SOL backend, Haiku wizard |
| TP119 | Notifications, image automation, Argo Rollouts, tenancy and several target clusters                                                                        | SOL backend, Haiku views  |
| TP120 | Every step qualified on the supported versions, installation types and restricted identities                                                               | SOL                       |

## Where each v1 feature is delivered

The rows are those of [section 5 of the design](design.md#5-supported-features). When a feature moves, change this table in the same pull request.

| Talos feature                     | Delivered by                                                     |
| --------------------------------- | ---------------------------------------------------------------- |
| Cluster profiles                  | TP21, TP23; renewal TP48; label shown TP22; lock and unlock TP41 |
| Create cluster, add nodes         | TP45, TP46, TP47                                                 |
| Node inspection, live diagnostics | TP24, TP25                                                       |
| Configuration, reusable patches   | TP42, TP43, TP44                                                 |
| Node actions                      | Reboot TP43; the others TP63                                     |
| Talos upgrade, Kubernetes upgrade | TP64, TP65                                                       |
| etcd operations                   | Read TP24, TP25; snapshot TP61; maintenance TP67                 |
| Backups, recovery                 | TP61, TP71, TP72, TP73                                           |
| Remove or reset nodes             | TP66                                                             |
| Support and debugging             | TP68                                                             |
| Activity history                  | TP41, TP62                                                       |

| Kubernetes feature                                                 | Delivered by                                               |
| ------------------------------------------------------------------ | ---------------------------------------------------------- |
| Contexts and namespaces                                            | TP21, TP22, TP23                                           |
| Resource browser                                                   | TP27, TP28; label and field columns TP83                   |
| Resource editing                                                   | TP56                                                       |
| Workload actions                                                   | TP54                                                       |
| Pod logs                                                           | One Pod TP30; workload TP51                                |
| Pod terminals                                                      | TP52; debug containers TP58                                |
| File copy                                                          | TP58                                                       |
| Port forwarding                                                    | TP53                                                       |
| Nodes                                                              | Read TP26, TP27; actions TP63                              |
| Networking, storage, configuration, policy and access, autoscaling | Read TP27, TP28; screens and actions TP57                  |
| Custom resources                                                   | Browse TP27; edit TP56; schemas and columns TP83           |
| Metrics                                                            | Requests and limits TP28; current usage TP55; history TP84 |
| Helm                                                               | TP81, TP82                                                 |
| Related resources                                                  | Owner links TP28; topology TP86                            |
| Bulk operations                                                    | TP85                                                       |

| Argo CD and Flux feature   | Delivered by |
| -------------------------- | ------------ |
| Detection, managed objects | TP100        |
| Flux status                | TP101        |
| Argo CD status             | TP102        |
| GitOps actions             | TP103        |
| Export for Git             | TP104        |

## Where each safeguard is delivered

The rows are those of [section 5 of the user research](user-needs.md#5-safeguards-for-later-packets). The planner of each packet copies them into its acceptance criteria.

| Safeguard                                                                                                                 | Delivered by                                                  |
| ------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| Notice when an import ignores `proxy-url`                                                                                 | TP21                                                          |
| Warning when a Talos endpoint is a virtual IP                                                                             | On connection TP24, shown in TP25; before a change TP43, TP64 |
| Try mode only on Talos 1.14.3 or later                                                                                    | TP43                                                          |
| Control-plane networking changes one node at a time                                                                       | TP43, TP44                                                    |
| Control-plane address change explained and blocked                                                                        | TP43, TP44                                                    |
| Configuration diffs redacted in the backend                                                                               | TP42                                                          |
| One exact install disk                                                                                                    | TP45                                                          |
| Targets never preselected                                                                                                 | TP44, TP85, and every other action with several targets       |
| Automatic rollback explained                                                                                              | TP64                                                          |
| Other changes blocked while a try is pending                                                                              | TP43                                                          |
| Typed identity only for reset, restore, bulk deletion, and deletion of an Argo CD application set or a Flux Kustomization | TP66, TP73, TP85, TP56                                        |
