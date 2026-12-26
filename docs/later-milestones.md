# Milestones 3 to 8

These are outlines. They fix which packet delivers each v1 feature, the order and the likely implementer, so nothing is lost between milestones. They are not detailed enough to implement.

**The first row of every milestone writes its specification**, in the form of [milestone 2](milestone-2.md): result, steps, limits, failure states and gates for each packet. The owner reviews it before the second row starts. That review also checks the current Talos and Kubernetes versions, the [safeguards](user-needs.md#5-safeguards-for-later-packets) that apply, and what operators reported since the last milestone.

Every row that changes a cluster is **core**: the whole diff is reviewed. "Threat review" means that a written review is accepted before any code.

## Milestone 3: creation and configuration

Starts after TP29. Order: `TP40 → TP41 → TP42 → (TP43 → TP44 and TP45 → TP46 → TP47) → TP48 → TP49`.

| Key  | Outcome                                                                                                                                               | Implementer               |
| ---- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------- |
| TP40 | Specification written and accepted                                                                                                                    | SOL                       |
| TP41 | Operation plan, journal and per-target results survive a restart. Rust rejects every change to a locked cluster, proved for every mutating command    | SOL                       |
| TP42 | Configuration is read, validated and compared with the live node or a saved file. Every diff is redacted in the backend                               | SOL backend, Haiku editor |
| TP43 | Configuration is applied at once, staged or tried with a countdown, with a separate reviewed reboot. Try mode needs Talos 1.14.3 or later on the node | SOL                       |
| TP44 | Named patches with target filters, a preview for each node and a result for each node                                                                 | Haiku                     |
| TP45 | Maintenance mode: verified fingerprint, node identity, and one exact install disk with model, serial and contents                                     | SOL                       |
| TP46 | A cluster is created: secrets, node configurations, encrypted bundle, exactly one bootstrap, health check                                             | SOL backend, Haiku wizard |
| TP47 | Workers and control-plane nodes join an existing cluster                                                                                              | SOL backend, Haiku wizard |
| TP48 | Talos access is renewed before it expires. The app asks for a secrets bundle for imported clusters too                                                | SOL                       |
| TP49 | Creation, join and every apply mode qualified on a disposable cluster                                                                                 | SOL                       |

## Milestone 4: Kubernetes management

Starts after TP49. Read and daily actions come first, general editing after them. Order: `TP50 → (TP51 → TP52 → TP53 and TP55 → TP54) → TP56 → TP57 → TP58 → TP59`.

| Key  | Outcome                                                                                                                                          | Implementer                  |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------- |
| TP50 | Specification written and accepted                                                                                                               | SOL                          |
| TP51 | Logs of a whole workload, which continue across a redeploy with the gap marked                                                                   | Haiku                        |
| TP52 | Interactive terminal in a container, with resize, exit state and cleanup                                                                         | SOL backend, Haiku view      |
| TP53 | Port forwarding on loopback, with an active list and explicit stop                                                                               | SOL backend, Haiku view      |
| TP54 | Scale, restart, revisions and rollback, Job from CronJob, suspend and resume                                                                     | SOL backend, Haiku views     |
| TP55 | Current CPU and memory from metrics-server beside requests and limits                                                                            | Haiku                        |
| TP56 | Create, apply, patch, diff, export and delete with conflict handling. Force delete is a separate reviewed action                                 | SOL backend, Haiku editor    |
| TP57 | Views and actions for network, storage, configuration, policy, access checks and autoscaling. Secrets are revealed explicitly and edited as text | SOL for Secrets, Haiku views |
| TP58 | File copy and debug containers. Threat review                                                                                                    | SOL                          |
| TP59 | A complete namespace workflow qualified on Kubernetes 1.35 to 1.37                                                                               | SOL                          |

## Milestone 5: safe lifecycle operations

Starts after TP59. The snapshot comes before the first upgrade or reset. Order: `TP60 → TP61 → TP62 → TP63 → (TP64 → TP65 and TP67) → TP66 → TP68 → TP69`.

| Key  | Outcome                                                                                                                                                      | Implementer               |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------- |
| TP60 | Specification written and accepted                                                                                                                           | SOL                       |
| TP61 | The engine runs plans with several steps and nodes, stops at a failed check and reconciles after a restart                                                   | SOL                       |
| TP62 | On-demand etcd snapshot, encrypted and checked                                                                                                               | SOL                       |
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

Starts after TP87. Order: `TP90 → (TP91 → TP94 and TP92 → TP93) → TP95 → TP96`. TP10 must be finished before TP95.

| Key  | Outcome                                                                              | Implementer    |
| ---- | ------------------------------------------------------------------------------------ | -------------- |
| TP90 | Specification written and accepted                                                   | SOL            |
| TP91 | Accessibility and performance checked on the complete app, including a screen reader | SOL            |
| TP92 | User documentation for setup, daily use and recovery                                 | Haiku          |
| TP93 | Signed packages, notarization and the update path. Owner credentials                 | SOL            |
| TP94 | Kubernetes 1.33 and 1.34 browsing and upgrade paths checked                          | SOL            |
| TP95 | The full version and platform matrix passes on clean systems                         | SOL            |
| TP96 | v1 released by the owner                                                             | Haiku prepares |

## Where each v1 feature is delivered

The rows are those of [section 5 of the design](design.md#5-supported-features). When a feature moves, change this table in the same pull request.

| Talos feature                     | Delivered by                                     |
| --------------------------------- | ------------------------------------------------ |
| Cluster profiles                  | TP21, TP23; renewal TP48; lock enforced TP41     |
| Create cluster, add nodes         | TP45, TP46, TP47                                 |
| Node inspection, live diagnostics | TP24, TP25                                       |
| Configuration, reusable patches   | TP42, TP43, TP44                                 |
| Node actions                      | Reboot TP43; the others TP63                     |
| Talos upgrade, Kubernetes upgrade | TP64, TP65                                       |
| etcd operations                   | Read TP24, TP25; snapshot TP62; maintenance TP67 |
| Backups, recovery                 | TP62, TP71, TP72, TP73                           |
| Remove or reset nodes             | TP66                                             |
| Support and debugging             | TP68                                             |
| Activity history                  | TP41, TP61                                       |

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
