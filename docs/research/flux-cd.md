# Flux CD management in a local desktop cockpit: research report

> Background for [decision 0027](../decisions/0027-argo-cd-and-flux.md), which says what was accepted. This is a research report from 2026-12-26: recommendations in it are not decisions.

Checked on 2026-12-26. Read-only research: no cluster was contacted, no downloaded program was run, nothing was installed.

How to read the evidence:

- **Source**: read in the tagged source code or official documentation that is linked.
- **Measured**: I compiled or unpacked it and read the size.
- **Inference**: my conclusion from the sources, not something a source says.
- **Unverified**: not checked, or checked only in a search result.

## 1. Short answer

1. Do everything live through the Kubernetes API with the existing Rust client: detection, status, tree, history, reconcile, suspend, resume, create, edit, delete, credentials, notifications. The `flux` CLI does the same thing for these tasks. It has no private API.
2. Do preview and diff in the existing Go helper with Flux's own public Go libraries. With the libraries the design already plans (Helm SDK and the Talos Kubernetes upgrade package), this adds about 0.8 MB, because Talos already depends on Flux's apply library.
3. Recognise the Flux Operator, and offer it as the preferred way to install and upgrade Flux. Talk to it through its resources only. Do not link or copy its code (AGPL-3.0).
4. Do not bundle the `flux` CLI. **The evidence speaks against this part of the starting idea.** The other part, reusing the existing Kubernetes connection, is right for almost everything. The exceptions are writing to Git and reading private charts or registries from the desktop.

## 2. Versions and support window

| Item                | Current state                                                                                 | Source                                                                                                                    |
| ------------------- | --------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Flux                | v2.10.2 (2026-12-10); v2.10.0 on 2026-10-26; v2.9.0 on 2026-06-30; v2.8.0 in February 2026    | [releases](https://github.com/fluxcd/flux2/releases)                                                                      |
| Support window      | The last three minor versions. At least three minors a year, about two weeks after Kubernetes | [release policy](https://fluxcd.io/flux/releases/)                                                                        |
| CLI skew            | The CLI is supported within one minor version of Flux in the cluster                          | [release policy](https://fluxcd.io/flux/releases/)                                                                        |
| Upgrade path        | From any v2.x to any later v2.x                                                               | [release policy](https://fluxcd.io/flux/releases/)                                                                        |
| Kubernetes for 2.10 | 1.35.2+, 1.36.1+, 1.37.0+                                                                     | [v2.10.0](https://github.com/fluxcd/flux2/releases/tag/v2.10.0)                                                           |
| Kubernetes for 2.9  | 1.34 to 1.36                                                                                  | [v2.9.0](https://github.com/fluxcd/flux2/releases/tag/v2.9.0)                                                             |
| Kubernetes for 2.8  | 1.33 to 1.35                                                                                  | [v2.8.0](https://github.com/fluxcd/flux2/releases/tag/v2.8.0)                                                             |
| Flux Operator       | v0.65.0 (2026-12-10). Web interface GA is provisional for Q1 2027                             | [releases](https://github.com/controlplaneio-fluxcd/flux-operator/releases), [roadmap](https://fluxoperator.dev/roadmap/) |

Stable APIs today: source v1, kustomize v1, helm v2, image v1, notification v1 (Receiver earlier; Alert, Provider and Event since 2.10). ArtifactGenerator is still v1beta1.

API removals happen almost every minor release, so the app must discover the served version and never assume one:

| Flux | Removed or changed                                                                                                                                                                                                                                                      |
| ---- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2.7  | v1beta1 APIs, HelmRelease v2beta1                                                                                                                                                                                                                                       |
| 2.8  | source and kustomize v1beta2, HelmRelease v2beta2                                                                                                                                                                                                                       |
| 2.9  | image and notification v1beta2                                                                                                                                                                                                                                          |
| 2.10 | Alert and Provider become v1; v1beta3 still served but deprecated. `Alert.spec.summary`, `Provider.spec.interval` and `.proxy` are gone. Default RBAC no longer allows creating service account tokens ([pull request 6139](https://github.com/fluxcd/flux2/pull/6139)) |

Sources: the release pages above, the [2.10 announcement](https://fluxcd.io/blog/2026/10/flux-v2.10.0/) and the [upgrade procedure](https://github.com/fluxcd/flux2/discussions/5572).

**Recommendation:** support the latest three minors for changes. Show older versions read-only with a clear "unsupported" state.

## 3. Lifecycle map

"Rust" means plain Kubernetes calls. "Helper" means Go libraries. Permissions are the user's own, on top of `get`/`list`/`watch`.

| Stage                        | Mechanism                                                                                                                                                                                           | Permission                                                 | Where                  |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- | ---------------------- |
| Detect                       | CRDs, Deployments, labels, `FluxInstance`, `FluxReport` (section 6)                                                                                                                                 | Read CRDs and Deployments; API discovery as fallback       | Rust                   |
| Install, classic             | [`flux bootstrap`](https://fluxcd.io/flux/installation/bootstrap/): clone, commit manifests, push, apply, create Secret, apply sync                                                                 | cluster-admin **and** Git write access                     | Helper, only if wanted |
| Install, operator            | Helm chart plus one [`FluxInstance`](https://fluxoperator.dev/docs/crd/fluxinstance/) named `flux`                                                                                                  | cluster-admin; Git needs only a read credential            | Helper (Helm) and Rust |
| Sources                      | `GitRepository`, `OCIRepository`, `HelmRepository`, `HelmChart`, `Bucket`, `ExternalArtifact`                                                                                                       | create/patch on the kind                                   | Rust                   |
| Credentials                  | A Secret referenced by `secretRef`, or a cloud or SPIFFE identity                                                                                                                                   | create/patch Secrets in the namespace                      | Rust                   |
| Create workload objects      | `Kustomization`, `HelmRelease`                                                                                                                                                                      | create/patch on the kind                                   | Rust                   |
| Preview, Kustomization       | Fetch source, kustomize build, substitute, server-side dry run                                                                                                                                      | **patch and create on every target object**                | Helper                 |
| Preview, HelmRelease         | Fetch chart, merge values, render, dry run. No official command exists                                                                                                                              | As above                                                   | Helper                 |
| Reconcile                    | Annotation `reconcile.fluxcd.io/requestedAt`. Finished when `.status.lastHandledReconcileAt` matches and Ready is current                                                                           | patch                                                      | Rust                   |
| Reconcile with source        | Same on the source first, then on the object                                                                                                                                                        | patch on both                                              | Rust                   |
| Force or reset a HelmRelease | `reconcile.fluxcd.io/forceAt` or `resetAt` with the same value as `requestedAt` ([spec](https://github.com/fluxcd/helm-controller/blob/v1.7.3/docs/spec/v2/helmreleases.md))                        | patch                                                      | Rust                   |
| Order                        | `dependsOn`, `readyExpr`                                                                                                                                                                            | read                                                       | Rust                   |
| Prune                        | `spec.prune`, `spec.deletionPolicy`, `.status.inventory` ([spec](https://github.com/fluxcd/kustomize-controller/blob/v1.10.3/docs/spec/v1/kustomizations.md))                                       | read to show                                               | Rust                   |
| Health                       | Conditions Ready, Reconciling, Stalled; `wait`, `healthChecks`, `healthCheckExprs`                                                                                                                  | read                                                       | Rust                   |
| Events and logs              | Kubernetes Events; logs of the controller Pods                                                                                                                                                      | read events; `get pods/log` in the Flux namespace          | Rust                   |
| Who owns this object         | Labels `kustomize.toolkit.fluxcd.io/name` and `/namespace`, `helm.toolkit.fluxcd.io/name` and `/namespace`; then follow `sourceRef`                                                                 | read                                                       | Rust                   |
| History                      | `.status.history` (last five for a Kustomization), applied and attempted revision; Helm release history for a HelmRelease                                                                           | read                                                       | Rust                   |
| Rollback                     | **No rollback command exists.** Revert in Git, or pin the source to an older commit. HelmRelease has automatic remediation after a failed install or upgrade                                        | Git write, or patch on the source                          | Rust, plus Git         |
| Suspend, resume              | `spec.suspend`                                                                                                                                                                                      | patch                                                      | Rust                   |
| Suspend, special kinds       | ArtifactGenerator: annotation `source.extensions.fluxcd.io/reconcile`. FluxInstance and ResourceSet: `fluxcd.controlplane.io/reconcile`                                                             | patch                                                      | Rust                   |
| Image automation             | `ImageRepository`, `ImagePolicy`, `ImageUpdateAutomation`, plus markers in the Git files ([guide](https://fluxcd.io/flux/guides/image-update/)). The controllers are not in a default install       | create/patch; the source Secret needs **Git write access** | Rust                   |
| Multi-tenancy                | `serviceAccountName`, controller flags ([guide](https://fluxcd.io/flux/installation/configuration/multitenancy/))                                                                                   | cluster-admin to change the flags                          | Rust, display first    |
| Multi-cluster                | `spec.kubeConfig` on Kustomization and HelmRelease                                                                                                                                                  | patch                                                      | Rust                   |
| Notifications                | `Provider`, `Alert`, `Receiver`. A Receiver also needs a public entry point and a token Secret                                                                                                      | create/patch and Secrets                                   | Rust                   |
| Upgrade, classic             | New manifests committed to Git, by re-running bootstrap or a pull request                                                                                                                           | Git write                                                  | Helper or export       |
| Upgrade, operator            | Change `spec.distribution.version`                                                                                                                                                                  | patch on `FluxInstance`                                    | Rust                   |
| API migration                | Rewrite each object in the new storage version, then clean the CRD `storedVersions` ([migrate.go](https://github.com/fluxcd/flux2/blob/v2.10.2/cmd/flux/migrate.go)). The operator does this itself | cluster-admin                                              | Rust or operator       |
| Uninstall, classic           | Delete controllers, remove finalizers, delete CRDs, delete namespace, **in this order** ([uninstall.go](https://github.com/fluxcd/flux2/blob/v2.10.2/cmd/flux/uninstall.go))                        | cluster-admin                                              | Rust with own checks   |
| Uninstall, operator          | Delete the `FluxInstance`, then the operator. Workloads stay ([guide](https://fluxoperator.dev/docs/guides/install/))                                                                               | cluster-admin                                              | Rust and Helm          |

### What Kubernetes resources alone cannot do

1. Show what a new Git revision would change. That needs the build and diff logic.
2. Render a HelmRelease before it is applied.
3. Commit to Git: classic bootstrap, classic upgrade, true rollback, lasting edits of objects that Git owns.
4. Create deploy keys or repositories at a Git provider.

## 4. Integration options

### 4.1 Comparison

|                                  | (a) Resources through Rust | (b) Go libraries in the helper                | (c) Bundled `flux` CLI                                             | (d) Flux Operator                                    |
| -------------------------------- | -------------------------- | --------------------------------------------- | ------------------------------------------------------------------ | ---------------------------------------------------- |
| Status, tree, reconcile, suspend | Complete                   | Possible, no gain                             | Complete                                                           | Complete for clusters it manages                     |
| Kustomization diff               | No                         | Yes                                           | Yes, needs a local checkout                                        | CLI and MCP offer manifest diffs                     |
| HelmRelease diff                 | No                         | Yes, own code on the Helm SDK                 | **No** ([issue 2808](https://github.com/fluxcd/flux2/issues/2808)) | Not found                                            |
| Install and upgrade              | Only through the operator  | Bootstrap packages can be imported            | Yes                                                                | Yes, its main purpose                                |
| Added size, compressed           | none                       | about 0.25 MB; about 4 MB more with bootstrap | 24.6 to 26.9 MB                                                    | about 21 MB for its CLI                              |
| Structured output                | Native                     | Native                                        | Mostly human text                                                  | JSON and YAML                                        |
| Progress and cancellation        | Watches; clean             | Context cancellation; clean                   | Kill the process, parse text                                       | Watches                                              |
| Version coupling                 | Served API version         | Library version, tested against three minors  | One minor                                                          | Operator image decides which Flux versions it offers |
| Licence                          | none added                 | Apache-2.0                                    | Apache-2.0                                                         | **AGPL-3.0**                                         |
| Fits the credential rules        | Yes                        | Yes, over private pipes                       | Poorly                                                             | Yes, as resources                                    |

Proof that (a) works in Rust: [flux9s](https://fluxcd.io/blog/2026/10/flux9s-ga/) is an Apache-2.0 terminal interface for Flux written in Rust on kube-rs. It reached 1.0 in October 2026.

### 4.2 Measured sizes

Go 1.27, `-trimpath -s -w`, CGO off. Test programs reference the real functions, but real features will add some code. Bytes, with gzip size in parentheses.

| Platform       | Talos machinery + Helm SDK | plus Flux build and diff | plus Flux bootstrap, install, uninstall |
| -------------- | -------------------------- | ------------------------ | --------------------------------------- |
| Linux x86_64   | 82,743,456 (24,973,474)    | 84,365,472 (25,501,400)  | 99,565,728 (29,678,218)                 |
| Windows x86_64 | 84,647,936 (25,562,152)    | 86,306,304 (26,101,687)  | 101,974,528 (30,400,833)                |
| macOS arm64    | 79,490,866 (23,062,267)    | 81,023,906 (23,558,141)  | 95,825,378 (27,610,692)                 |
| macOS x86_64   | 84,648,224 (25,510,746)    | 86,312,720 (26,050,889)  | 102,211,840 (30,407,507)                |

The locked design also plans the Talos Kubernetes upgrade package. Measured on Linux only:

| Helper contents                  | Size                    |
| -------------------------------- | ----------------------- |
| Talos upgrade package + Helm SDK | 93,032,608 (26,655,262) |
| the same + Flux build and diff   | 93,868,192 (26,904,136) |
| **difference**                   | **835,584 (248,874)**   |

Bundled CLI for comparison, from the [2.10.2 release files](https://github.com/fluxcd/flux2/releases/tag/v2.10.2), unpacked (compressed). Checksums matched.

| Platform       | `flux`                  |
| -------------- | ----------------------- |
| Linux x86_64   | 82,022,560 (26,183,421) |
| Windows x86_64 | 83,988,480 (26,880,143) |
| macOS arm64    | 78,587,490 (24,597,876) |
| macOS x86_64   | 84,167,968 (26,834,740) |

The Flux Operator CLI for Linux is 62,566,560 bytes unpacked and 20,944,835 compressed.

### 4.3 Option (b): what can be imported

Usable, all Apache-2.0:

- [`fluxcd/pkg/kustomize`](https://github.com/fluxcd/pkg/tree/main/kustomize): safe build that can refuse remote bases, and variable substitution.
- [`fluxcd/pkg/ssa`](https://github.com/fluxcd/pkg/tree/main/ssa): server-side apply, diff and normalisation.
- `fluxcd/cli-utils`: status calculation. `fluxcd/pkg/chartutil`: merging HelmRelease values.
- The API type modules of the controllers.
- In flux2: [`pkg/bootstrap`, `pkg/manifestgen`, `pkg/uninstall`, `pkg/status`](https://github.com/fluxcd/flux2/tree/v2.10.2/pkg).

Not importable, because Go forbids it for `internal` packages and commands:

- The CLI's own [build and diff](https://github.com/fluxcd/flux2/blob/v2.10.2/internal/build/diff.go) and tree code. The helper needs its own thin layer over the public libraries.
- The render and post-render code of helm-controller. A HelmRelease preview must rebuild those steps and be tested against the real controller.
- The CLI's migrate, trace and reconcile commands. They are small.

Dependency conflicts: none found. Talos v1.14.2, Helm v4.3.3 and the Flux libraries resolve to one Kubernetes client version (0.37.2). The set with the Talos machinery module compiles for all four platforms; the set with the Talos upgrade package was compiled on Linux only. Two cautions:

- Go picks one version of `fluxcd/pkg/ssa` for the whole helper. Talos v1.14.2 asks for 0.77.0, and Flux build and diff raised it to 0.83.1. So a Flux update can change the library under the **Talos Kubernetes upgrade**. The upgrade tests must run whenever this version moves.
- The library is still 0.x and releases often, so breaking changes are normal.

### 4.4 Option (c): why not the CLI

- **Weight.** It would roughly double the helper's share of the package for functions the app already has.
- **Text output.** Only a few commands have machine-readable output. `get`, `events`, `reconcile`, `check` and `diff` print text for people.
- **Lost errors.** `flux uninstall` [ignores the results of its steps](https://github.com/fluxcd/flux2/blob/v2.10.2/cmd/flux/uninstall.go#L94-L106) and [skips failed list calls](https://github.com/fluxcd/flux2/blob/v2.10.2/pkg/uninstall/uninstall.go#L44-L130), then prints "uninstall finished".
- **Credentials.** It takes the Kubernetes token as an argument or from a kubeconfig file, and the Git token from the environment or standard input. The design allows neither arguments nor environment variables.
- **Bypasses app controls.** It runs kubeconfig login helpers by itself, so the app's trust prompt would not apply. It also loads [plugins](https://github.com/fluxcd/flux2/blob/v2.10.2/internal/plugin/discovery.go) from the user's home folder.
- **Skew.** One minor version of tolerance cannot cover three supported minors with one binary.
- **Still no HelmRelease diff**, the most requested function.

One good use remains: show the equivalent `flux` command for people who want to copy it, and use the real CLI in tests to compare results.

### 4.5 Option (d): the Flux Operator

**Licence.** The [licence file](https://github.com/controlplaneio-fluxcd/flux-operator/blob/v0.65.0/LICENSE) is AGPL-3.0, and so are the headers of the Go files, including the API types.

- Section 13 of both the [GPL-3.0](https://www.gnu.org/licenses/gpl-3.0.txt) and the [AGPL-3.0](https://github.com/controlplaneio-fluxcd/flux-operator/blob/v0.65.0/LICENSE) allows combining the two. The AGPL terms would then continue to apply to that part of the app. So linking is legal, but it changes the licence situation of the product. The project's own licence check does not accept AGPL today.
- Reading and writing the operator's resources in a cluster copies no code. It has no effect on the app's licence. (Inference, not legal advice.)
- Installing the operator from its published chart at the user's request does not put it in the app. Shipping a copy inside the app would be distribution and would bring AGPL duties.

**As a base for the app:** rejected. Its [web interface](https://fluxoperator.dev/web-ui/) runs in the cluster, covers one cluster, offers actions only after authentication is configured, and has no create or edit. It officially supports only clusters that the operator manages. Embedding it would mean a second interface with other safety rules.

**As something to integrate with:** recommended. It gives install, upgrade, API migration, drift correction of Flux itself and safe uninstall through one resource, with no Git admin token.

**Risk:** one company leads it, it is still 0.x, and it contains code for paid editions. Classic installations must therefore stay fully supported.

## 5. Authentication and security

### 5.1 What works with only the kubeconfig

| Works                                                        | Does not work                                                               |
| ------------------------------------------------------------ | --------------------------------------------------------------------------- |
| Everything marked "Rust" in section 3                        | Any commit to Git                                                           |
| Operator install and upgrade                                 | Deploy keys and repository settings                                         |
| Preview, if the source artifact can be read from the cluster | Preview of private charts and repositories that the cluster has not fetched |

Preview without a Git credential: every source publishes its fetched files as an artifact in source-controller (`.status.artifact.url` and `.digest`). The app can fetch it through a port-forward, which needs `create` on `pods/portforward` in the Flux namespace. This previews what the cluster has already fetched. Comparing a branch before merge needs a local folder or a Git credential. Where [mutual TLS between controllers](https://fluxcd.io/blog/2026/10/flux-v2.10.0/) is switched on, this download will probably be refused (**unverified**).

### 5.2 Creating a Flux object can mean cluster-admin

This is the most important security fact in this report.

- By default, kustomize-controller and helm-controller work as cluster-admin ([security documentation](https://fluxcd.io/flux/security/), [manifests](https://github.com/fluxcd/flux2/tree/v2.10.2/manifests/rbac)).
- The default role [`flux-edit`](https://github.com/fluxcd/flux2/blob/v2.10.2/manifests/rbac/edit.yaml) adds create, patch and delete on all Flux kinds to the standard `edit` and `admin` roles.
- So on a cluster without lockdown, a person with `edit` in one namespace can create a Kustomization that applies anything anywhere. (Inference from the two facts; the lockdown guide exists for this reason.)

Consequences for the app:

- Show if lockdown is active. The signs are the controller arguments `--no-cross-namespace-refs`, `--no-remote-bases` and `--default-service-account`. A maintainer discussion calls [the default service account](https://github.com/fluxcd/flux2/discussions/6109) the strongest of these.
- When a new Kustomization or HelmRelease has no `serviceAccountName` and no default exists, say in the review step: "This will be applied with cluster administrator rights."
- A permission check for the user is not a permission check for the effect. The app must say this.
- Reconcile, suspend and edit all need the same `patch` right. Kubernetes cannot separate them ([discussion 5911](https://github.com/fluxcd/flux2/discussions/5911)).

### 5.3 Git provider credentials

| Need                                                                          | Credential                                          | Where it ends up                                                                              |
| ----------------------------------------------------------------------------- | --------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| Flux reads a private repository                                               | Read-only deploy key or token                       | A Secret in the cluster                                                                       |
| Image automation                                                              | Key or token with **write** access                  | A Secret in the cluster                                                                       |
| [Bootstrap for GitHub](https://fluxcd.io/flux/installation/bootstrap/github/) | Token with contents write and administration rights | Used once for a deploy key. With `--token-auth` **the token itself is stored in the cluster** |
| GitHub App                                                                    | App ID and private key                              | A Secret; the tokens made from it last one hour                                               |
| Secretless                                                                    | Cloud or SPIFFE identity                            | Nothing stored                                                                                |

Recommended handling:

1. Do not ask for a Git admin token in the first phases. Generate an SSH key pair in the app, store the private key directly in the cluster Secret, and show the public key for the user to add as a read-only deploy key.
2. Prefer a deploy key or GitHub App over a personal token. Offer secretless identity where the cluster supports it.
3. If Git write is approved later, keep the token in the operating system's credential store, use one narrow token per repository, and never copy it to the cluster.
4. Everybody who can read Secrets in that namespace can read the Git credential. Say this when saving one.

## 6. Detection

Order of checks. Each has a fallback, because reading CRDs needs cluster-wide permission.

| Question                 | How                                                                                                                                                              | If forbidden                                                    |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| Is Flux there?           | CRD `gitrepositories.source.toolkit.fluxcd.io`, as the [CLI does](https://github.com/fluxcd/flux2/blob/v2.10.2/cmd/flux/cluster_info.go)                         | API discovery lists the served groups for most users            |
| Version                  | CRD label `app.kubernetes.io/version`; `FluxReport`; image tags                                                                                                  | "Version unknown", changes that depend on it stay locked        |
| Namespace and components | Deployments labelled `app.kubernetes.io/part-of=flux` in **all** namespaces                                                                                      | Ask for the namespace; suggest `flux-system`                    |
| Classic bootstrap        | Labels `kustomize.toolkit.fluxcd.io/name` and `/namespace` on the CRD                                                                                            | Unknown mode, read-only for install and upgrade                 |
| Helm or operator install | Label `app.kubernetes.io/managed-by`                                                                                                                             | as above                                                        |
| Operator                 | API group `fluxcd.controlplane.io`; `FluxInstance` and `FluxReport` named `flux`                                                                                 | as above                                                        |
| Managed by Azure         | CRD `fluxconfigs.clusterconfig.azure.com` and its agents ([documentation](https://learn.microsoft.com/en-us/azure/azure-arc/kubernetes/conceptual-gitops-flux2)) | as above                                                        |
| Sharding                 | Controller argument `--watch-label-selector` with `sharding.fluxcd.io/key` ([guide](https://fluxcd.io/flux/installation/configuration/sharding/))                | Show a hint if an object has the label but no controller reacts |
| Lockdown                 | Controller arguments, see 5.2                                                                                                                                    | "Not known", never "off"                                        |

Behaviour:

| Case                     | Behaviour                                                                                  |
| ------------------------ | ------------------------------------------------------------------------------------------ |
| Not installed            | Explain it and offer install in a later phase. No empty dashboards                         |
| CRDs without controllers | Warn: nothing reconciles. Reconcile is disabled. Deleting objects would hang on finalizers |
| Classic bootstrap        | Full daily functions. Upgrade through Git, or move to the operator                         |
| Operator                 | Full. Install and upgrade edit the `FluxInstance`; the controllers are never edited        |
| Plain Helm chart         | Full daily functions. Upgrade through the Helm view                                        |
| Azure-managed            | Daily functions. Install, upgrade and configuration are read-only, because Azure owns them |
| Older than supported     | Read-only with an upgrade notice                                                           |
| Partly readable          | Name the missing permission per kind. Never show a partial list as complete                |

## 7. Safety

| Action                                 | What really happens                                                                                                                                                                                                                                                            | Guard                                                                                                                                     |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------- |
| Delete a Kustomization                 | With `prune: true` and the default policy, **all its objects are deleted** ([code](https://github.com/fluxcd/kustomize-controller/blob/v1.10.3/internal/controller/kustomization_controller.go#L1245-L1280))                                                                   | List the objects from the inventory, include child Kustomizations and HelmReleases, require the typed name                                |
| Delete a **suspended** Kustomization   | Nothing is pruned; the objects stay without an owner (same code)                                                                                                                                                                                                               | Say so; offer to resume first                                                                                                             |
| Delete a HelmRelease                   | The release is uninstalled, **unless it is suspended** ([code](https://github.com/fluxcd/helm-controller/blob/v1.7.3/internal/controller/helmrelease_controller.go#L465-L475))                                                                                                 | Same as above; name persistent volume claims                                                                                              |
| Remove a file in Git, or change `path` | The objects it defined are pruned at the next run                                                                                                                                                                                                                              | Prune list in the preview                                                                                                                 |
| Remove a parent Kustomization          | Deletes the children and what they own. `flux diff --recursive` hides this ([issue 6042](https://github.com/fluxcd/flux2/issues/6042))                                                                                                                                         | Follow the chain through the inventories                                                                                                  |
| Uninstall in the wrong order           | If CRDs or objects go while the controllers run, finalizers prune everything (inference from the code)                                                                                                                                                                         | Stop the controllers first and prove it, check each step, stop at the first error                                                         |
| Delete the Flux namespace by hand      | Can hang on finalizers or prune workloads (inference)                                                                                                                                                                                                                          | Refuse; point to the uninstall flow                                                                                                       |
| Suspend and forget                     | No updates, no drift correction, no pruning, and no warning                                                                                                                                                                                                                    | Permanent badge, count in the overview, age if known. Upstream asks for a [suspended column](https://github.com/fluxcd/flux2/issues/2384) |
| Edit an object Git owns, Kustomization | Changes by `kubectl` and other listed managers are reverted at the next run. Fields that another manager sets and Git does not define can stay ([code](https://github.com/fluxcd/kustomize-controller/blob/v1.10.3/internal/controller/kustomization_controller.go#L960-L985)) | Name the owner and source. Offer suspend first, or export for Git                                                                         |
| Edit an object Git owns, HelmRelease   | [Drift detection](https://github.com/fluxcd/helm-controller/blob/v1.7.3/docs/spec/v2/helmreleases.md#drift-detection) is **off by default**, so the change stays until the next upgrade and is then lost                                                                       | A different text from the row above                                                                                                       |
| `force: true`                          | Deletes and recreates objects; can lose data                                                                                                                                                                                                                                   | Separate confirmation                                                                                                                     |
| Force a HelmRelease                    | Starts a new upgrade even without a change                                                                                                                                                                                                                                     | Show release and namespace                                                                                                                |
| Remote cluster in `spec.kubeConfig`    | Everything happens in another cluster                                                                                                                                                                                                                                          | Show the target. Never look up its inventory locally                                                                                      |

Real accidents: root Kustomizations deleted through a namespace change ([discussion 5472](https://github.com/fluxcd/flux2/discussions/5472)) and [discussion 3443](https://github.com/fluxcd/flux2/discussions/3443).

Rules for the app:

1. All changes use the existing lock, plan and journal. A locked cluster allows no reconcile either, because a reconcile can prune.
2. The root Kustomization and the Flux namespace are protected objects.
3. A preview states what it could not check. Known gaps: encrypted secrets, remote bases, values from Secrets the user cannot read, CRDs that do not exist yet, targets in other clusters.
4. A server-side dry run changes nothing but [needs the same permission as the real change](https://kubernetes.io/docs/reference/using-api/api-concepts/#dry-run-authorization). A read-only user gets a manifest comparison with a note instead. Dry runs also call admission webhooks. Decide explicitly if a locked cluster allows them.
5. The app never adopts Flux's field manager and never removes a finalizer outside the uninstall flow.

## 8. What users ask for

| Wish                       | Evidence                                                                                                                                                                                                                                                    | Strength                                                 |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| Diff for HelmRelease       | [Issue 2808](https://github.com/fluxcd/flux2/issues/2808), 96 reactions, open since 2022. [Discussion 820](https://github.com/fluxcd/flux2/discussions/820), 40 votes. Third parties fill the gap ([flux-local](https://github.com/allenporter/flux-local)) | **Strong**                                               |
| Dependencies between kinds | [Issue 5879](https://github.com/fluxcd/flux2/issues/5879), 31 reactions                                                                                                                                                                                     | Medium                                                   |
| A gate before deployment   | [Discussion 870](https://github.com/fluxcd/flux2/discussions/870), 28 votes; [issue 3164](https://github.com/fluxcd/flux2/issues/3164), 13                                                                                                                  | Medium                                                   |
| Prune in reverse order     | [kustomize-controller 301](https://github.com/fluxcd/kustomize-controller/issues/301), 17 reactions                                                                                                                                                         | Medium                                                   |
| See what is suspended      | [Issue 2384](https://github.com/fluxcd/flux2/issues/2384), 13 reactions                                                                                                                                                                                     | Medium                                                   |
| An official dashboard      | [Discussion 5922](https://github.com/fluxcd/flux2/discussions/5922), [503](https://github.com/fluxcd/flux2/discussions/503). Single-digit votes; the answer is now "use the Flux Operator interface"                                                        | **Weak in votes**, medium through many third-party tools |
| Interface equal to the CLI | [Hacker News](https://news.ycombinator.com/item?id=43647315), [another](https://news.ycombinator.com/item?id=41561397)                                                                                                                                      | Anecdotal                                                |
| No web interface at all    | [Hacker News](https://news.ycombinator.com/item?id=39271207): a web interface is extra attack surface                                                                                                                                                       | Anecdotal; supports a local app                          |

Reddit refused automated access and was not used. The view of ordinary users is therefore under-represented.

### Existing interfaces today

| Tool                                                                           | State                                                                                                                                                                                                        | Gap this app could fill                                                        |
| ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------ |
| [Flux Operator interface](https://fluxoperator.dev/web-ui/)                    | Very active, AGPL-3.0                                                                                                                                                                                        | One cluster, needs the operator and an authentication setup, no create or edit |
| [Capacitor](https://github.com/gimlet-io/capacitor)                            | Apache-2.0, local, has a diff. Last commit February 2026, Flux 2.8 support requested                                                                                                                         | Maintenance, Windows                                                           |
| [Weave GitOps](https://github.com/weaveworks/weave-gitops)                     | Last stable version December 2023. [Breaks with Flux 2.7](https://github.com/weaveworks/weave-gitops/issues/5223)                                                                                            | Practically no longer an option                                                |
| [Headlamp plugin](https://github.com/headlamp-k8s/plugins/tree/main/flux)      | View, reconcile, suspend. Hides edit and delete on Flux-managed objects by default, a **pattern worth copying**                                                                                              | No preview, no lifecycle, no operator support                                  |
| [Freelens extension](https://github.com/freelensapp/freelens-fluxcd-extension) | v6.3.0 (2026-12-23), very active, all kinds, Flux 2.0 to 2.10                                                                                                                                                | No preview or install found                                                    |
| [Lens](https://docs.lenshq.io/k8slens/flux-cd/using-flux-cd/)                  | Built in since 2026.6: dashboard, reconcile with source, force, reset, suspend, owner column. [Paid plans only](https://docs.lenshq.io/k8slens/flux-cd/configure-flux-cd/). Does not support installing Flux | Free, preview, lifecycle                                                       |
| [k9s](https://github.com/derailed/k9s/blob/master/plugins/flux.yaml)           | A plugin that calls the `flux` CLI                                                                                                                                                                           | No tree, no health overview                                                    |
| [flux9s](https://fluxcd.io/blog/2026/10/flux9s-ga/)                            | 1.0 in October 2026, read-only by default                                                                                                                                                                    | Terminal only                                                                  |
| Kunobi                                                                         | Commercial desktop app for Flux and Argo CD, v1 in May 2026 (**unverified**, search results only)                                                                                                            | Closest competitor; look at it by hand                                         |

Conclusion: status, tree and reconcile are now standard. What sets a product apart is a trustworthy preview including HelmRelease and prune effects, safe deletion, and the lifecycle of Flux itself.

## 9. Testing

Allow each fixture in the project's allowlist first. Use kind clusters with the `bronzepilot-` name prefix and node images pinned by digest.

| Part            | Recipe                                                                                                                                                                                              |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Cluster         | kind, as the [upstream end-to-end tests](https://github.com/fluxcd/flux2/blob/v2.10.2/.github/workflows/e2e.yaml) do. Calico if network policies matter                                             |
| Git server      | Gitea in the cluster for realistic keys and tokens; [`gittestserver`](https://github.com/fluxcd/pkg/tree/main/gittestserver) for Go tests                                                           |
| Charts and OCI  | A local registry on port 5000; [`helmtestserver`](https://github.com/fluxcd/pkg/tree/main/helmtestserver)                                                                                           |
| Flux 2.10       | Kubernetes 1.35, 1.36, 1.37                                                                                                                                                                         |
| Flux 2.9        | Kubernetes 1.35, 1.36                                                                                                                                                                               |
| Flux 2.8        | Kubernetes 1.35                                                                                                                                                                                     |
| Install modes   | bootstrap, operator, Helm chart, controllers missing                                                                                                                                                |
| Identities      | cluster-admin, namespace `edit`, view only, no CRD access                                                                                                                                           |
| Special setups  | lockdown, a second shard, a remote target cluster, SPIFFE                                                                                                                                           |
| Must-pass cases | Delete with and without suspend; parent removal; uninstall with one failing step; edit revert for both kinds; diff equal to the real CLI; HelmRelease preview equal to what helm-controller applies |

Azure-managed Flux cannot be tested locally. Its detection stays unproven until somebody tests on Azure.

## 10. Phases

Relative sizes: S = 1, M = 2 to 3, L = 5 or more. These are rough estimates, not measurements.

| Phase                       | Content                                                                                                                                                                 | Size   | Needs                     |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ | ------------------------- |
| **1. See**                  | Detection, install mode, sources, Kustomizations, HelmReleases with a plain failure reason, tree, history, events, "Managed by Flux" on every object, permission states | M      | Resource browser          |
| **2. Operate**              | Reconcile (with source), suspend, resume, force, reset; overview of suspended objects                                                                                   | S      | Lock and journal          |
| **3. Preview**              | Build and diff, prune list with cascade, HelmRelease render and diff, stated gaps                                                                                       | L      | Helm SDK                  |
| **4. Author**               | Create and edit sources, credentials, workloads, notifications and image automation; export for Git; guarded delete                                                     | L      | Phase 3, resource editing |
| **5. Own the lifecycle**    | Install, upgrade, API migration, move from bootstrap to operator, uninstall                                                                                             | L      | Phases 2 and 4            |
| **6. Git write (optional)** | Commit or pull request, classic bootstrap, rollback by revert                                                                                                           | L      | Owner decision            |
| Across 1 to 4               | Tenancy, sharding and remote clusters: display first, change later                                                                                                      | S to M |                           |

**First useful slice:** phase 1. It has no mutation risk, needs no new Go code and no new credential, and already answers "why is this not deployed?" and "who owns this object?".

## 11. Decisions for the owner

1. **Timing.** The locked design puts dedicated Flux dashboards after v1. Pulling any phase forward changes the release scope.
2. **Default installer.** Flux Operator (simpler, no Git admin token, but AGPL software from one company in the user's cluster) or classic bootstrap (upstream default, about 4 MB more per download, needs Git admin rights)?
3. **Git credentials.** May the app ever hold Git provider credentials and push commits? Without this, rollback and lasting edits end in an export.
4. **Direct changes.** May the app create Flux objects directly in the cluster, or only produce files for Git?
5. **Supported versions.** Latest three Flux minors, older ones read-only?
6. **Dry runs on locked clusters.** Allowed as a read, or blocked as a write request?

## 12. Not verified

- Anything on a running cluster. All behaviour comes from source code and documentation.
- Download of source artifacts through a port-forward, especially with mutual TLS.
- A HelmRelease preview that matches the controller exactly.
- How an in-cluster suspend behaves when a parent Kustomization does not mention `suspend` in Git. I expect it to stay suspended.
- Talos Kubernetes upgrade with the newer `fluxcd/pkg/ssa`. It compiles; behaviour is untested.
- Final helper size with real feature code, and the size with the Talos upgrade package on Windows and macOS.
- Opinions on Reddit; claims about Kunobi; hands-on behaviour of every compared tool.
- The FSF licence FAQ was unreachable. The licence view rests on the licence texts and is not legal advice.
