# 0027: Manage Argo CD and Flux natively

Date: 2026-12-26. Status: accepted by the owner. Changes sections 5 and 9 of the [design](../design.md) and extends [0024](0024-scope-from-user-needs.md). Nothing here is implemented yet.

## Context

Many Talos clusters are run through Argo CD or Flux. The design showed their objects only in the general resource browser. That is not enough for safe editing either: a change to an object that Git owns is reverted, or lost at the next upgrade.

The owner wants real management of both products over their whole lifecycle, tightly integrated when the cluster supports it. The starting idea was to bundle both command-line tools and to authenticate through the existing Kubernetes connection. Two studies tested it: [Argo CD](../research/argo-cd.md) and [Flux](../research/flux-cd.md).

## Decision

1. **v1 shows and operates both products.** Milestone 4 delivers detection, status with plain reasons, the manager of every object, refresh or reconcile, sync, stop, pause and resume.
2. **Milestone 9 completes the lifecycle** as an update after v1: preview and real diff, creating, editing and deleting, rollback, installation, upgrade and removal.
3. **Integration is native. No command-line tool is bundled.**
   - Rust reads and writes the Kubernetes resources of both products through the existing client.
   - The Go helper links Flux's public libraries for previews.
   - Rust calls the Argo CD API through a port forward for what only that server knows: its real diff and the rendered manifests.
4. **The app may change Argo CD applications with Kubernetes rights.** Argo CD's own roles do not apply then. The review step says so, the app repeats the checks that the Argo CD server would make, and it uses an Argo CD session instead when one exists.
5. **v1 exports files for Git and stores no Git credentials. Milestone 9 has full Git support:** credentials in the operating system's vault, commit, push, pull requests, rollback by revert and Flux bootstrap.

## Rules for every packet

They apply to the general editor and to workload actions too, so detection of managed objects comes before both.

- A locked cluster refuses refresh, reconcile and sync too. They write to the cluster, and a reconcile can delete objects.
- Never write a source that does not come from the application's own specification or history.
- Before a sync or deletion, list what will be removed. Deleting an Argo CD application set or a Flux Kustomization can delete every workload it manages, so it needs the typed name.
- Show both clusters when the one that runs the controller and the one that receives the workloads differ.
- "Cannot tell" is a state of its own. A missing permission never reads as "not installed", and a partial list never reads as complete.
- Nothing is preselected.
- The app never reads the initial Argo CD admin password by itself.

## Alternatives

- **Bundle the tools.** Argo CD's adds about 250 MB for each platform and Flux's about 80 MB; the helper has about 20 MB. Errors are mostly text, and both expect credentials in arguments or environment variables, which the design forbids. Flux's tool cannot preview a HelmRelease, the most requested function.
- **Argo CD's core mode.** It starts a local API server without authentication, and a read command can write settings to the cluster. The cluster lock could not be enforced.
- **Argo CD's Go libraries.** In a trial they raised the helper from 20 to 77 MB and from 35 to 191 modules.
- **The code or web interface of the Flux Operator.** It is under AGPL-3.0 and covers one cluster. Using its resources in a cluster copies no code.
- **The whole lifecycle in v1.** Most of the work is in previews, editing and installation, so v1 would come much later.

## Open, for the specifications

| Question                                                                      | Recommendation                                                                            | Needed for |
| ----------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- | ---------- |
| Which versions are supported?                                                 | The newest three minor versions of each product. Older and unknown versions are read-only | TP50       |
| How does the app install Flux?                                                | The Flux Operator by default, classic bootstrap also supported                            | TP110      |
| May the app store Argo CD tokens and open local port 8085 for single sign-on? | Yes, in the vault, bound to one cluster and namespace                                     | TP110      |
| May the app show the initial Argo CD admin password?                          | Once, after the app itself installed Argo CD                                              | TP110      |
| Are server-side dry runs allowed on a locked cluster?                         | No. Show a comparison of manifests and say what is missing                                | TP50       |

## Consequences

- v1 grows by five rows in milestone 4. By the rough sizes in the studies this is about a fifth of the whole.
- Flux and the Talos Kubernetes upgrade share the library `fluxcd/pkg/ssa`. Each update of it repeats the upgrade tests.
- Argo CD releases four minor versions a year and Flux at least three, so the supported versions need regular qualification.
- Installing the Flux Operator puts AGPL software from one company into the user's cluster. The app says so first.

## Verification

Sizes, licences and source code were checked. **Nothing was tried on a running cluster.** The specification rows TP50 and TP110 must confirm the assumptions on disposable clusters, starting with the "not verified" lists of both studies.
