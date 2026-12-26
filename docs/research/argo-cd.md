# Argo CD management in a local desktop app: research report

> Background for [decision 0027](../decisions/0027-argo-cd-and-flux.md), which says what was accepted. This is a research report from 2026-12-26: recommendations in it are not decisions.

Date: 2026-12-26. Read-only discovery. No cluster was contacted, no container was started and no downloaded program was run.

**How to read the evidence**

- Source links point to Argo CD **v3.6.7**, the newest stable release. Documentation links point to the "stable" pages.
- **[Measured]** means I built or downloaded something and measured it here. The method is in section 2.3.
- **[Derived]** means a conclusion from linked source code or documentation. It was not tried on a cluster.
- **[Unverified]** means I found no primary source, or could not open it.

## 0. Short answer

1. **Build it on the Kubernetes connection the app already has.** Argo CD keeps its state in Kubernetes resources. Status, refresh, sync, stop, rollback, pause, create and delete all work by reading and writing them.
2. **Add an optional connection to the Argo CD API server** for what Kubernetes resources do not hold: the real diff, the rendered manifests, health per resource and the diff before a rollback. Use its REST interface from Rust through a port forward inside the app.
3. **Install and upgrade Argo CD with the Helm support that is already planned** for the Go helper.
4. **Do not bundle the `argocd` CLI and do not use its core mode.**

**What this means for the owner's idea**

| Part of the idea                                        | Verdict                                                                                                                                                                           |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bundle the CLI                                          | **The evidence speaks against it.** It adds about 253 MiB per platform, needs frequent security updates, and gives no function that the REST interface lacks for this app.        |
| Authenticate through the existing Kubernetes connection | **Right for most actions, with two limits.** It cannot show the real diff or rendered manifests. It also bypasses Argo CD's own permission rules, which the app must say plainly. |
| Combine both, which is the CLI's "core mode"            | **Rejected.** It starts a local admin server without authentication, and it can write to the cluster even for a read command.                                                     |

## 1. Lifecycle map

### 1.1 Where Argo CD keeps things

| Item                                               | Where                                                                                                                | Source                                  |
| -------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- | --------------------------------------- |
| Applications, projects, application sets           | Custom resources `Application`, `AppProject`, `ApplicationSet` in `argoproj.io/v1alpha1`                             | [declarative setup][decl]               |
| Repositories, credentials, clusters                | Secrets with the label `argocd.argoproj.io/secret-type`: `repository`, `repo-creds`, `repository-write` or `cluster` | [declarative setup][decl]               |
| Settings and permissions                           | ConfigMaps `argocd-cm`, `argocd-cmd-params-cm`, `argocd-rbac-cm`                                                     | [declarative setup][decl], [RBAC][rbac] |
| Notifications                                      | `argocd-notifications-cm` and `argocd-notifications-secret`, plus annotations on Applications                        | [notifications][notif]                  |
| Rendered manifests, normalized diff, resource tree | **Not in Kubernetes.** Only in the repo server, Redis and the API server                                             | [architecture][arch]                    |

### 1.2 Every step, how it is done and what it needs

"K8s" means a call with the existing Kubernetes connection. "API" means the Argo CD API server. Permissions in the K8s column are Kubernetes RBAC, and they are **[Derived]** from the linked behaviour.

| Step                             | How                                                                                                                                                                                             | Permission needed                                                                     |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| **Install**                      | [Four manifest variants][install]: full, high availability, namespace-only, core. Or the [Helm chart][chart]. Since 3.3 the plain manifests need [server-side apply][up33].                     | Practically cluster admin: CRDs, ClusterRoles, a namespace                            |
| **Detect**                       | Look for the CRDs, then for labelled workloads (section 4)                                                                                                                                      | `get`, `list` on CRDs, Deployments, StatefulSets                                      |
| **Repositories and credentials** | K8s: labelled Secret. API: `/api/v1/repositories`, which can also [test access][repo-validate] before saving.                                                                                   | K8s: `create`, `update` on Secrets in the Argo namespace. API: `repositories, create` |
| **Projects and permissions**     | K8s: `AppProject` and `argocd-rbac-cm`. API: `/api/v1/projects`.                                                                                                                                | K8s: write on `appprojects` and ConfigMaps. This is [admin-level power][boot].        |
| **Create an application**        | K8s: create an `Application`. API: `/api/v1/applications`, which also validates it.                                                                                                             | `create` on `applications`. In a powerful project this is also [admin-level][boot].   |
| **Preview or diff**              | **API only** for the real result: [`managed-resources`, `manifests`, `server-side-diff`][swagger]. K8s gives only "Synced / OutOfSync" and "needs pruning" per resource.                        | API: `applications, get`                                                              |
| **Sync**                         | K8s: write the `operation` field. The API server [does the same][setop] after its own checks.                                                                                                   | K8s: `patch` or `update` on `applications`. API: `applications, sync`                 |
| **Waves and hooks**              | Annotations on the resources. The controller [runs them][waves]. A [selective sync][selective] runs no hooks and is not recorded in history.                                                    | None beyond sync                                                                      |
| **Prune**                        | `prune: true` in the operation, or automatic pruning. `Prune=confirm` [waits for an approval annotation][syncopt].                                                                              | Same as sync                                                                          |
| **Stop a sync**                  | K8s: set the operation phase to `Terminating`, as the [API server does][terminate].                                                                                                             | `patch` on `applications`                                                             |
| **Refresh**                      | Annotation `argocd.argoproj.io/refresh` with `normal` or `hard` ([source][refresh])                                                                                                             | `patch` on `applications`                                                             |
| **Health**                       | Total health is in the Application. Since 3.0, [health per resource is not][up30] by default. API: `resource-tree`.                                                                             | `get`, or API `applications, get`                                                     |
| **Logs and events**              | K8s: the normal Pod log and event calls. API: `/logs`, `/events`.                                                                                                                               | `get pods/log`, `list events`                                                         |
| **History**                      | `status.history` in the Application                                                                                                                                                             | `get`                                                                                 |
| **Rollback**                     | A sync pinned to a history entry. The API server [refuses it while auto-sync is on][rollback].                                                                                                  | Same as sync                                                                          |
| **Pause automation**             | `spec.syncPolicy.automated.enabled: false` ([auto-sync][autosync]), or a [sync window][windows] on the project. The [`skip-reconcile` annotation][skip] is alpha and also stops status updates. | `patch` on `applications` or `appprojects`                                            |
| **Application sets**             | K8s: create and edit. API: a [preview of the generated applications][swagger].                                                                                                                  | write on `applicationsets`                                                            |
| **Several clusters**             | Labelled cluster Secret with the target's credentials ([cluster management][clmgmt])                                                                                                            | write on Secrets, plus admin on the target cluster                                    |
| **Notifications**                | Annotations `notifications.argoproj.io/subscribe.<trigger>.<service>` ([subscriptions][subs])                                                                                                   | `patch` on `applications`                                                             |
| **Delete an application**        | With the [resources finalizer][appdel] everything it manages is deleted too. Without it, the workloads stay.                                                                                    | `patch` and `delete` on `applications`                                                |
| **Upgrade Argo CD**              | Apply the newer version after reading [each minor's notes][upgrading]                                                                                                                           | As for install                                                                        |
| **Backup**                       | `argocd admin export` ([disaster recovery][dr]), or read the same resources through K8s                                                                                                         | `get` on CRs, ConfigMaps and Secrets                                                  |
| **Uninstall Argo CD**            | **I found no official uninstall procedure** in the documentation.                                                                                                                               | As for install                                                                        |

One detail matters for permissions. The Application CRD has [no separate status subresource][appcrd]. A person who may patch an Application may therefore also change its status and start syncs. Kubernetes RBAC cannot separate "may sync" from "may edit". Argo CD's own rules can ([RBAC][rbac]).

### 1.3 Related projects

| Project                               | Relevance                                                       | Finding                                                                                                                                              |
| ------------------------------------- | --------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Argo Rollouts [v1.11.0][rollouts-rel] | Progressive delivery; it explains "Progressing" and "Suspended" | Promote, abort, retry and undo are [plain patches][rollouts-cmd]. The plugin (138 to 150 MB) is not needed.                                          |
| Image Updater [v1.5.1][iu-rel]        | Can change an Application without Git                           | Now configured by its own CRD. Its default method [changes the Application directly][iu-docs]. The app should explain why an image differs from Git. |
| Notifications                         | Part of Argo CD                                                 | Showing and editing subscriptions is enough.                                                                                                         |

## 2. Integration options

### 2.1 Comparison

| Question                        | (a) K8s resources only               | (b) `argocd` core mode                  | (c) API server, REST, port forward   | (d) Go libraries in the helper                   | (e) Bundled CLI as a process            |
| ------------------------------- | ------------------------------------ | --------------------------------------- | ------------------------------------ | ------------------------------------------------ | --------------------------------------- |
| **Works without an API server** | Yes                                  | Yes                                     | No                                   | Depends on the library                           | Only in core mode                       |
| **Real diff and manifests**     | No                                   | Yes, through the repo server            | Yes                                  | API client: yes. gitops-engine: no Git rendering | Yes                                     |
| **Install and upgrade**         | With Helm or server-side apply       | No                                      | No                                   | No                                               | No                                      |
| **Size added per platform**     | About 0                              | 239 to 260 MiB                          | About 0 (Rust HTTP)                  | 26 to 67 MiB over a plain client                 | 239 to 260 MiB                          |
| **Version dependence**          | CRD fields (`v1alpha1`)              | Reads internal settings and Redis       | REST JSON, tolerant reading          | Regenerate when types change                     | No official skew rule found             |
| **Structured output**           | Yes                                  | JSON for some commands; errors are text | Yes, JSON and status codes           | Yes                                              | JSON for some commands; errors are text |
| **Streaming**                   | Watch                                | Output text                             | [Stream endpoints][swagger]          | gRPC streams                                     | Output text                             |
| **Cancel**                      | Drop the request; stop the operation | Kill the process                        | Drop the request; stop the operation | Context                                          | Kill the process                        |
| **Uses Argo CD's permissions**  | **No**                               | **No**                                  | **Yes**                              | Yes, with the API client                         | Yes, except in core mode                |
| **Upkeep**                      | Low                                  | High                                    | Medium                               | High                                             | High                                    |

### 2.2 What is impossible without the API server or repo server

- the text diff between Git and the cluster as Argo CD sees it;
- the rendered manifests for a revision;
- health per resource from Argo CD's own rules, unless the cluster [turned that on][up30];
- the diff before a rollback;
- the commit author and message of a revision;
- testing repository credentials before saving;
- a preview of what an application set would generate.

Health can partly be replaced. The app sees Deployments, Pods and events directly. It must then label the result as its own view and not as Argo CD's.

A dry-run sync does not replace the diff. It gives [a result per resource][syncsrc] but no text diff, and it overwrites the last operation's state. **[Derived]**

### 2.3 Sizes

**Published CLI files, v3.6.7** ([release][rel367]), read from the release metadata:

| Platform            |         Bytes | MiB |
| ------------------- | ------------: | --: |
| Linux x64           |   265,044,870 | 253 |
| Linux ARM64         |   250,920,781 | 239 |
| macOS Intel         |   272,143,104 | 260 |
| macOS Apple silicon |   260,211,426 | 248 |
| Windows x64         |   267,294,720 | 255 |
| Windows ARM64       | not published |   – |

- The Linux file compresses to 79.5 MB with xz. **[Measured]**
- It grows with each minor: 223 MB in [3.4.19][rel3419], 249 MB in [3.5.13][rel3513], 265 MB in 3.6.7 and 278 MB in [3.7.0-rc1][rel370].

**Go libraries. [Measured]** Small test programs, Go 1.27.5, no cgo, stripped. They were built and never run.

| Linked library                     | Linux x64 | Windows x64 | macOS ARM64 | Linked modules |
| ---------------------------------- | --------: | ----------: | ----------: | -------------: |
| Plain Kubernetes client (baseline) |  10.6 MiB |    10.9 MiB |    10.1 MiB |             27 |
| gitops-engine (diff and health)    |  36.5 MiB |    37.2 MiB |    34.9 MiB |             90 |
| Only the Application types         |  63.2 MiB |    64.5 MiB |    59.9 MiB |            149 |
| API client                         |  77.8 MiB |    79.5 MiB |    74.0 MiB |            168 |

**In a scratch copy of the app's Go helper. [Measured]**

|                     |   Before | With the API client |
| ------------------- | -------: | ------------------: |
| Stripped, Linux x64 | 19.9 MiB |            77.4 MiB |
| Compressed (xz)     |   5.4 MB |             16.3 MB |
| Linked modules      |       35 |                 191 |

It built without a version conflict. Some shared modules moved to newer versions. One test in the copy failed because a fixture file outside the copied folder was missing. That was a fault of the copy. The combination with the planned Helm and Talos upgrade libraries was **not tested**.

A user of the API client must also copy Argo CD's [`replace` list][gomod] for all Kubernetes modules.

### 2.4 Licences

- Argo CD, Rollouts and Image Updater use [Apache-2.0][lic]. Apache states that Apache-2.0 code [can be included in GPLv3 projects][gplcompat]. The reverse is not allowed.
- I scanned the licence files of 167 modules linked with the API client: 83 Apache-2.0, 41 MIT, 38 BSD, 4 MPL-2.0 (one of these also BSD) and 1 ISC. None is GPL or AGPL. This was a text scan and not legal review. **[Measured]**
- The licence is therefore no obstacle to any option. Linking would add about 156 modules to the notices. The recommended design adds none for daily use.

### 2.5 Version rules

- I found **no official rule** for which CLI version works with which server.
- The documentation advises [downloading the CLI from the server itself][ci] because that copy is "always compatible". This argues against shipping one fixed version.
- In 3.5 a gRPC type changed and generated clients had to be rebuilt, while the [REST JSON stayed the same][up35]. REST is the steadier contract.

### 2.6 Core mode in detail

"Core mode" (`--core`) does not mean "no server". It starts one on the user's computer.

| Finding                                                                                                                                                                                                   | Evidence                                      |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------- |
| It runs a full API server on a random local port with `DisableAuth: true` and without TLS                                                                                                                 | [headless.go, lines 279 to 289][headless]     |
| Any local program that finds the port can act with the user's cluster rights while it runs                                                                                                                | **[Derived]** from the same lines             |
| The start-up code creates missing Argo CD settings, including an admin password and `argocd-secret`. **A read command can therefore write to the cluster.**                                               | [settings.go, `InitializeSettings`][settings] |
| It bypasses Argo CD's login and permission rules, and actions are not tied to a named user                                                                                                                | [user management][usermgmt]                   |
| It still needs the repo server and Redis, through port forwards                                                                                                                                           | [headless.go][headless]                       |
| Known faults: it can [connect to another local process][i29987], it [fails for applications in other namespaces][i16426], and it [cannot use cluster credential plugins that are missing locally][i19640] | linked issues, all open when checked          |

This breaks two of the app's rules: a locked cluster must reject every change, and credential plugins may run only after explicit trust. The CLI loads the kubeconfig itself, so the app could not enforce either. **[Derived]**

### 2.7 The CLI as a separate process

- Errors end the program with [a log line and exit code 20][clierr]. The app would have to interpret text.
- `argocd app diff` [has no JSON output][clidiff].
- The token goes in [an argument or an environment variable][envvars]. The app forbids both. A configuration file on disk is the remaining way. **[Derived]**
- Each security release would need a new app release. The 3.6 line had [seven releases in six weeks][releases].

### 2.8 Direct access to Redis or the repo server

Rejected. Both are internal interfaces. They would need the Redis password or the repository credentials, and Argo CD [restricts them with network policies][netpol].

## 3. Authentication

### 3.1 What each credential allows

| Credential              | What works                                                                 | What does not                                                                                                                                                                   |
| ----------------------- | -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Kubeconfig only**     | Everything marked K8s in section 1.2                                       | Everything in section 2.2                                                                                                                                                       |
| **Project role token**  | API actions inside one project, with an expiry date ([projects][projects]) | Anything outside the project                                                                                                                                                    |
| **Local account token** | API actions that the account's rules allow ([user management][usermgmt])   | –                                                                                                                                                                               |
| **Local login**         | As above, with a session that expires                                      | Not possible when the admin account is disabled and no other local account exists                                                                                               |
| **Single sign-on**      | As the person's own account                                                | Needs the configured Argo CD address to be reachable from the browser. The built-in Dex client allows only [`http://localhost` and `http://localhost:8085/auth/callback`][dex]. |

- The port forward only transports data. The API server still asks for its own login. **[Derived]**
- The Kubernetes API proxy is no way around this. It consumes the `Authorization` header, as the [Headlamp plugin][headlamp] documents.
- The app's Kubernetes library supports port forwards, but [behind its `ws` feature][kubews], which is not enabled yet.

### 3.2 The security consequence of the Kubernetes path

Writing Application resources directly **bypasses Argo CD's permission rules**. This is how Kubernetes access to Argo CD always works, and the [documentation says so for core mode][usermgmt].

| Check                                             | Still applies with a direct write?                                         | Source                        |
| ------------------------------------------------- | -------------------------------------------------------------------------- | ----------------------------- |
| Sync windows                                      | Yes                                                                        | [controller/sync.go][syncwin] |
| Project limits on destinations and resource kinds | Yes                                                                        | [controller/sync.go][syncsrc] |
| Project limits on the source                      | **Only for the source in the spec**, not for a source inside the operation | [util/argo/argo.go][srcperm]  |
| Argo CD roles (`argocd-rbac-cm`)                  | **No**                                                                     | [application.go][syncapi]     |
| Refusing rollback while auto-sync is on           | **No**                                                                     | [application.go][rollback]    |
| Server switch that forbids "replace"              | **No**                                                                     | [application.go][syncapi]     |
| Reliable name of who did it                       | **No**, the field is filled in by the client                               | [application.go][syncapi]     |

Consequences for the app:

1. Say clearly: "This uses your Kubernetes rights. Argo CD's own roles do not apply."
2. Repeat the missing checks in Rust before each write.
3. Never write a source that was not taken from the application's spec or history.
4. When an API session exists, prefer it for actions, so that Argo CD's roles and log apply. This is an owner decision.

### 3.3 The initial admin password

- Argo CD stores it as plain text in the Secret `argocd-initial-admin-secret`. The documentation says to [delete it after changing the password][getting].
- Reading it gives full Argo CD admin rights. Those rights may exceed what the company gave this person in Argo CD.
- **Recommendation: never read it automatically.** The one reasonable case is right after the app itself installed Argo CD: one reviewed "show once" action, followed by an offer to change it and delete the Secret.

### 3.4 Storing sessions

Keep the token only in the app's encrypted vault, tied to the cluster's identity and to the Argo CD namespace. A token must never be sent to another cluster's Argo CD. Prefer a read-only, expiring token.

By default the server uses [its own self-signed certificate][tls]. The app should pin it, for example from the TLS Secret when that is readable, and otherwise ask once. It must not switch checking off silently.

## 4. Detection

### 4.1 Signals

| Question         | Signal                                                                           | Certainty                                                                           |
| ---------------- | -------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| Is it installed? | CRD `applications.argoproj.io`                                                   | Good for "was installed". The CRDs [stay after a Helm uninstall][chart] by default. |
| Is it running?   | Workloads labelled `app.kubernetes.io/part-of: argocd` ([manifest][installyaml]) | Good                                                                                |
| Which namespace? | Those workloads, or `status.controllerNamespace` of an Application               | Good. Never assume `argocd`.                                                        |
| Which version?   | Image tag, or [`/api/version`][swagger]                                          | Good. A private mirror or digest can hide the tag.                                  |

### 4.2 Install modes and behaviour

| Mode                      | How to recognise it                                                        | Behaviour                                                                                                                                                  |
| ------------------------- | -------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Full**                  | `argocd-server` is present                                                 | Everything                                                                                                                                                 |
| **Core**                  | No `argocd-server`, Dex or notifications ([core][core])                    | K8s path only. Say why the diff is missing.                                                                                                                |
| **High availability**     | Redis HA workloads ([manifests][hamanifest])                               | As full                                                                                                                                                    |
| **Helm**                  | Helm release Secret and Helm labels **[Unverified on a cluster]**          | Upgrade only through Helm, never with raw manifests                                                                                                        |
| **Operator**              | An `ArgoCD` resource owns the installation ([operator][operator])          | No upgrade or settings changes. Point to the operator. The community operator calls itself "effectively dormant"; work moved to Red Hat's GitOps operator. |
| **Amazon EKS managed**    | CRDs and Applications, but no Argo CD Pods. [Controllers run at AWS][eks]. | K8s path only. No install, upgrade or port forward. **[Derived]**                                                                                          |
| **Azure extension**       | [Generally available for AKS][aks] since autumn 2026                       | Treat as managed. Details **[Unverified]**.                                                                                                                |
| **Only CRDs left**        | CRDs without any workload                                                  | "Not running". Disable all actions: nothing would process them.                                                                                            |
| **Several installations** | More than one controller namespace                                         | Ask which one. Show it on every view.                                                                                                                      |

### 4.3 Missing permissions

Ask Kubernetes with a self-review request before offering an action. Then show one of these states:

- cannot list CRDs: "cannot tell whether Argo CD is installed", never "not installed";
- can read Applications but not change them: read-only view, with the missing permission named;
- can read only some namespaces: say that the list is incomplete;
- cannot read Secrets: hide nothing. Say that repositories and clusters cannot be shown;
- cannot forward ports: say that the diff needs `create` on `pods/portforward`.

## 5. Safety

### 5.1 Actions that can destroy workloads

| Action                                            | What can happen                                                                                                                             | Guard                                                                                       |
| ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| **Sync with prune**                               | Resources missing from Git are deleted                                                                                                      | Off by default. List every resource marked `requiresPruning`.                               |
| **Automatic prune**                               | The same, without a person. Argo CD [refuses to delete everything][autosync] unless `allowEmpty` is set.                                    | Warn when it is turned on. Strong warning for `allowEmpty`.                                 |
| **Delete an application**                         | With the finalizer [all its resources are deleted][appdel]                                                                                  | Three clear choices: delete the workloads, keep them, or cancel. Show the number and kinds. |
| **Delete an application set**                     | [Deletes its applications and their workloads][appsetdel]. The `create-only` and `create-update` policies [do not prevent this][appsetpol]. | Typed name. Offer "keep the workloads". List all affected applications.                     |
| **Change a generator**                            | Zero results can [delete all applications][i14318]                                                                                          | API preview where possible. Warn when the number of applications falls.                     |
| **Replace and force**                             | [Resources are deleted and created again][syncopt]                                                                                          | Separate, never remembered, own confirmation                                                |
| **Server-side apply**                             | Argo CD [takes over fields from others][syncopt]                                                                                            | Show that it is active                                                                      |
| **Self-heal**                                     | [Manual changes are reverted][autosync] within seconds                                                                                      | Banner on every managed resource: "Argo CD will undo this". Offer a pause.                  |
| **Pause a child application**                     | Its parent application or set can undo the pause                                                                                            | Find the parent first. Explain how to pause there.                                          |
| **Rollback while auto-sync is on**                | Argo CD moves forward again at once                                                                                                         | Refuse, or offer pause and then rollback as one reviewed step                               |
| **Rollback of multi-source apps on old versions** | May deploy wrong revisions before 2.12, according to [Radar's documentation][radar]                                                         | Not supported below the minimum version                                                     |
| **Remove the CRDs**                               | Deletes all Applications. With finalizers and no controller, deletion hangs. **[Derived]** from [app deletion][appdel]                      | Never part of a normal uninstall                                                            |
| **Wrong cluster**                                 | Sync runs in another cluster                                                                                                                | Fix the cluster when the review opens. Check cluster and object UID again before the write. |

These are real events:

- An [application set deleted in the web UI removed all workloads][i29600] in September 2026.
- An earlier report describes [all applications deleted during a GitHub outage][i3473].
- Headlamp's plugin has an open bug where [sync acts on the wrong cluster][h1506].

### 5.2 General rules

1. Never preselect a target. Lens [preselects all out-of-sync applications][lens] for its bulk sync. The app should not copy that.
2. Send the object's version with each write, and check its UID.
3. Refuse when an operation is already running. The API server [does the same][setop].
4. Show **two** clusters when they differ: the one that hosts Argo CD and the one that receives the workloads.
5. Remove Secret values from diffs in Rust, before they reach the screen. Argo CD itself had leaks here: [CVE-2026-42880][cve42880] and [GHSA-jj8j-82j2-7ph7][ghsajj8j].
6. Keep the cluster lock. All of this counts as change, including "refresh", because it writes an annotation.

### 5.3 Safe order for an uninstall

Own proposal, **[Derived]** from the [deletion rules][appdel] and not tested:

1. Back up all Argo CD resources.
2. Turn off automation in every application set and application.
3. Decide per application: keep or delete the workloads.
4. For "keep": remove the finalizers and delete with orphaning, application sets first.
5. Check that no Application is left.
6. Remove the Argo CD release.
7. Remove the CRDs only as a separate, typed step.

## 6. What users need

### 6.1 Wishes and complaints

The number is the count of thumbs-up on the linked issue in December 2026.

| Need                                              | Evidence                                                  | Strength | Fit for this app                               |
| ------------------------------------------------- | --------------------------------------------------------- | -------- | ---------------------------------------------- |
| Manage application sets in a UI                   | [#7352][i7352] (190). Alpha UI since 3.5                  | Strong   | Later phase                                    |
| Pause an application easily                       | [#3039][i3039] (120), [#4808][i4808] (84)                 | Strong   | **Early, cheap**                               |
| Fast lists with many applications                 | [#14947][i14947] (111), [#29438][i29438] (22, new in 3.5) | Strong   | **Early**, native table                        |
| Not logged out all the time                       | [#12189][i12189] (96), [#8325][i8325] (85)                | Strong   | **Early**: the K8s path needs no Argo CD login |
| Rollback together with auto-sync                  | [#9570][i9570] (98)                                       | Strong   | Second phase                                   |
| See the diff **before** a rollback                | [#2355][i2355] (76, open since 2019)                      | Strong   | Needs the API                                  |
| Understand "current sync" and "last sync"         | [#7629][i7629] (75, open)                                 | Strong   | **Early**: plain words                         |
| Understand "stuck in Progressing" or a stuck hook | [#14607][i14607] (58), [#4979][i4979] (38)                | Medium   | **Early**: join with Pods and events           |
| One view for several Argo CD instances            | [#11498][i11498] (38, open)                               | Medium   | Later, read-only first                         |
| Fewer and better confirmations                    | [#6206][i6206] (24)                                       | Medium   | Applies to every phase                         |
| Port forward that stays alive                     | [#14414][i14414] (15)                                     | Weak     | Reconnect with a clear state                   |

**Survey.** The project's [2025 user survey][survey] had 185 answers. I read it through [a republished copy][surveycopy] and the [CNCF summary][cncf]. Users rate the existing web UI highly: it is the second most valued feature. 25% name troubleshooting of deployments as a difficulty. 42% manage more than 500 applications. Helm is the most common way to install.

**What follows from this.** A copy of the Argo CD web UI has little value. The gap is between "OutOfSync" or "Degraded" in Argo CD and the Pod, log or event that explains it. The second half is already part of the app's own plan (workloads, logs and events).

**Limits of this evidence.** Issue votes come from people active on GitHub. The survey is small and run by the project. Reddit blocks our tools, so I could not check opinions there. Hacker News gave nothing useful.

### 6.2 What other tools do today

| Tool         | Argo CD support                                                                                 | Gaps                                                         |
| ------------ | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| **Lens**     | Built-in section, in paid plans. [Status, sync, refresh, bulk sync][lens], opens the Argo CD UI | No diff or rollback described                                |
| **Headlamp** | [Alpha plugin][headlamp] from August 2026: sync, refresh, rollback, read-only application sets  | [Wrong-cluster bug][h1506], no diff                          |
| **Freelens** | Nothing built in. A [small third-party extension][freelens]                                     | By its own account no line diff and no resource tree         |
| **k9s**      | A [community plugin][k9s] that calls `kubectl`                                                  | No health per resource; warns about the wrong context        |
| **Radar**    | [Most complete][radar]: K8s writes plus an optional read-only API connection                    | Its [own gap list][radar601] includes sync windows and waves |

Lens, Headlamp, k9s and Radar all trigger syncs through the Application resource. None of them needs the CLI. Radar chose the same two-layer design that this report recommends.

## 7. Versions and tests

### 7.1 Supported versions

- A new minor comes every three months. [The newest three get fixes][cadence], so about nine months each.
- Supported today: **3.4, 3.5 and 3.6**. Version 3.7 is planned for 2 February 2027, and 3.4 then drops out.

| Argo CD | [Tested with Kubernetes][tested] | Covers the app's 1.35 to 1.37? |
| ------- | -------------------------------- | ------------------------------ |
| 3.6     | 1.34 to 1.37                     | Yes                            |
| 3.5     | 1.33 to 1.36                     | Not 1.37                       |
| 3.4     | 1.32 to 1.35                     | Only 1.35                      |

**Suggestion:** full support for the three newest minors. Older ones read-only with a notice. Newer, unknown ones read-only until tested.

**Security notice.** On 15 December 2026 Argo CD fixed two critical faults that allowed commands to run in the repo server ([GHSA-43vj-mr2c-f2gw][ghsa43vj], [GHSA-32j2-vqvw-hj3m][ghsa32j2]). A notice such as "this version is older than the last security fix" is useful and cheap. The list of fixed versions must ship with the app or come from a source the user approves.

### 7.2 Test setup

Proposal, **not run**. The fixture allowlist must be changed first.

- **Cluster:** [kind v0.33.0][kind] with images pinned by digest. It publishes 1.35.8, 1.36.4 and 1.37.0.
- **Git:** a small Git HTTP server inside the cluster, pinned by digest. Commits are pushed by the test. Use the refresh annotation instead of waiting. Argo CD [does not follow redirects][privrepo], so use the exact `.git` address.
- **Images:** load Argo CD, Redis and the Git server into kind first, so that no test needs the internet.

| Dimension  | Every pull request | Before a release                                 |
| ---------- | ------------------ | ------------------------------------------------ |
| Argo CD    | 3.6                | 3.4, 3.5, 3.6 and the 3.7 candidate              |
| Kubernetes | 1.36               | 1.35, 1.36, 1.37                                 |
| Mode       | Full               | Core, HA, Helm, namespace-only, custom namespace |
| Rights     | Admin, read-only   | No Secrets, no port forward, one namespace       |

Cases that must be covered:

- failing hook, blocked sync window, sync already running;
- prune, delete with and without workloads, application set deletion;
- a parent application that reverts a pause;
- controller stopped, only CRDs left;
- port forward lost during a diff, expired token;
- two clusters with an application of the same name;
- a diff that contains a Secret;
- 1,000 applications in the list.

EKS, AKS and OpenShift cannot be tested this way. They would stay marked as untested.

## 8. Recommended architecture

```
Svelte views  --typed app commands-->  Rust
                                        |-- Kubernetes client:  state, actions, watches   (always)
                                        |-- Argo CD REST client over in-process port forward (optional)
                                        |-- lock, journal, review, redaction, vault
                                        '-- Go helper: Helm only, for install and upgrade
```

- The renderer sees neither tokens nor cluster addresses.
- The port forward stays inside the process. No local port is opened.
- No new Go module is needed for daily use.
- The full `install.yaml` is about 2.1 MB. The helper's message limit is 1 MiB. Installing through the chart avoids sending it as one message.
- The project's design places dedicated Argo CD views after version 1. Building them earlier changes the scope and needs an owner decision.

### 8.1 Phases

Sizes are relative to each other: S is small, M about twice S, L about twice M.

| Phase                       | Content                                                                                                                                                                                  | Size        | Needs first                                                            |
| --------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------- | ---------------------------------------------------------------------- |
| **A. See and explain**      | Detection, application list and details, links to Pods, logs and events, a plain reason for "not synced" and "not healthy", sync windows, waves, conditions, "managed by Argo CD" banner | M           | The planned workload, log and event views; nothing specific to Argo CD |
| **B. Safe daily actions**   | Refresh, sync with a prune list, stop, pause and resume, rollback                                                                                                                        | M           | Operation lock and journal                                             |
| **C. Real diff**            | API session, diff, rendered manifests, health tree, diff before rollback, Secret redaction                                                                                               | L           | Port forward, vault                                                    |
| **D. Create and configure** | Applications, repositories, projects, application sets, cascading delete                                                                                                                 | L           | Resource editor, phase B; phase C for previews                         |
| **E. Argo CD itself**       | Install, upgrade, backup, uninstall through Helm                                                                                                                                         | L           | Helm support in the helper                                             |
| **F. Around it**            | Rollouts, notifications, Image Updater, several clusters                                                                                                                                 | S to M each | Phases A and B                                                         |

In the current plan these prerequisites are: Pod logs TP30 and workload logs TP51 (phase A), operation journal and cluster lock TP41 (B), port forwarding TP53 (C; the plan describes a local loopback port, this use needs only the stream inside the process), editing TP56 and Secrets TP57 (D), Helm TP81 and TP82 (E).

**First useful slice: phase A.** It is read-only, needs no new credentials, works in every install mode and covers the gap from section 6. Then add refresh, sync and pause from phase B.

### 8.2 Biggest risks

1. **Deleting workloads by accident** through prune, application sets or finalizers.
2. **Too much power.** The Kubernetes path skips Argo CD's roles. Tokens, repository Secrets and diffs are sensitive.
3. **Upkeep.** Four minors per year, short support, and behaviour that lives in `v1alpha1` fields. Other tools rely on the same fields, which lowers the risk but does not remove it.

### 8.3 Decisions for the owner

1. Does Argo CD move into version 1, or stay after it?
2. May the app act through Kubernetes rights although Argo CD's own roles then do not apply? And should it switch to the API when a session exists?
3. May the app ever show the initial admin password?
4. May it store Argo CD tokens, and may it open local port 8085 briefly for single sign-on?
5. Are installing, upgrading and uninstalling Argo CD in scope?
6. Which Argo CD versions are supported?
7. Should Argo CD and Flux share one view?

## 9. Not verified

- Nothing was tried on a real cluster. Every statement about combined behaviour comes from source code and documentation.
- Whether a port forward works with Argo CD's network policies on each network plugin.
- Details of the managed services on AWS and Azure beyond the linked pages. Akuity and Codefresh were not examined.
- An official rule for CLI and server versions, and an official uninstall procedure. I found neither. They may exist elsewhere.
- Opinions on Reddit. Some GitHub searches also returned nothing, possibly because of rate limits.
- How the Argo CD libraries combine with the planned Helm and Talos upgrade libraries.
- Go library sizes for macOS Intel and Linux ARM64.
- Anything specific to Argo CD on Talos Linux.

[decl]: https://argo-cd.readthedocs.io/en/stable/operator-manual/declarative-setup/
[rbac]: https://argo-cd.readthedocs.io/en/stable/operator-manual/rbac/
[notif]: https://argo-cd.readthedocs.io/en/stable/operator-manual/notifications/
[subs]: https://argo-cd.readthedocs.io/en/stable/operator-manual/notifications/subscriptions/
[arch]: https://argo-cd.readthedocs.io/en/stable/operator-manual/architecture/
[install]: https://argo-cd.readthedocs.io/en/stable/operator-manual/installation/
[chart]: https://github.com/argoproj/argo-helm/tree/main/charts/argo-cd
[up33]: https://argo-cd.readthedocs.io/en/stable/operator-manual/upgrading/3.2-3.3/
[up30]: https://argo-cd.readthedocs.io/en/stable/operator-manual/upgrading/2.14-3.0/
[up35]: https://argo-cd.readthedocs.io/en/stable/operator-manual/upgrading/3.4-3.5/
[upgrading]: https://argo-cd.readthedocs.io/en/stable/operator-manual/upgrading/overview/
[repo-validate]: https://github.com/argoproj/argo-cd/blob/v3.6.7/server/repository/repository.go#L687
[boot]: https://argo-cd.readthedocs.io/en/stable/operator-manual/cluster-bootstrapping/
[swagger]: https://github.com/argoproj/argo-cd/blob/v3.6.7/assets/swagger.json
[setop]: https://github.com/argoproj/argo-cd/blob/v3.6.7/util/argo/argo.go#L1002
[refresh]: https://github.com/argoproj/argo-cd/blob/v3.6.7/util/argo/argo.go#L279
[srcperm]: https://github.com/argoproj/argo-cd/blob/v3.6.7/util/argo/argo.go#L708-L742
[syncapi]: https://github.com/argoproj/argo-cd/blob/v3.6.7/server/application/application.go#L2105
[rollback]: https://github.com/argoproj/argo-cd/blob/v3.6.7/server/application/application.go#L2286
[terminate]: https://github.com/argoproj/argo-cd/blob/v3.6.7/server/application/application.go#L2537
[syncsrc]: https://github.com/argoproj/argo-cd/blob/v3.6.7/controller/sync.go
[syncwin]: https://github.com/argoproj/argo-cd/blob/v3.6.7/controller/sync.go#L730
[waves]: https://argo-cd.readthedocs.io/en/stable/user-guide/sync-waves/
[selective]: https://argo-cd.readthedocs.io/en/stable/user-guide/selective_sync/
[syncopt]: https://argo-cd.readthedocs.io/en/stable/user-guide/sync-options/
[autosync]: https://argo-cd.readthedocs.io/en/stable/user-guide/auto_sync/
[windows]: https://argo-cd.readthedocs.io/en/stable/user-guide/sync_windows/
[skip]: https://argo-cd.readthedocs.io/en/stable/user-guide/skip_reconcile/
[clmgmt]: https://argo-cd.readthedocs.io/en/stable/operator-manual/cluster-management/
[appdel]: https://argo-cd.readthedocs.io/en/stable/user-guide/app_deletion/
[appsetdel]: https://argo-cd.readthedocs.io/en/stable/operator-manual/applicationset/Application-Deletion/
[appsetpol]: https://argo-cd.readthedocs.io/en/stable/operator-manual/applicationset/Controlling-Resource-Modification/
[dr]: https://argo-cd.readthedocs.io/en/stable/operator-manual/disaster_recovery/
[appcrd]: https://github.com/argoproj/argo-cd/blob/v3.6.7/manifests/crds/application-crd.yaml
[rollouts-rel]: https://github.com/argoproj/argo-rollouts/releases/tag/v1.11.0
[rollouts-cmd]: https://github.com/argoproj/argo-rollouts/tree/master/pkg/kubectl-argo-rollouts/cmd
[iu-rel]: https://github.com/argoproj-labs/argocd-image-updater/releases/tag/v1.5.1
[iu-docs]: https://argocd-image-updater.readthedocs.io/en/stable/
[rel367]: https://github.com/argoproj/argo-cd/releases/tag/v3.6.7
[rel3513]: https://github.com/argoproj/argo-cd/releases/tag/v3.5.13
[rel3419]: https://github.com/argoproj/argo-cd/releases/tag/v3.4.19
[rel370]: https://github.com/argoproj/argo-cd/releases/tag/v3.7.0-rc1
[releases]: https://github.com/argoproj/argo-cd/releases
[gomod]: https://github.com/argoproj/argo-cd/blob/v3.6.7/go.mod
[lic]: https://github.com/argoproj/argo-cd/blob/v3.6.7/LICENSE
[gplcompat]: https://www.apache.org/licenses/GPL-compatibility.html
[ci]: https://argo-cd.readthedocs.io/en/stable/user-guide/ci_automation/
[headless]: https://github.com/argoproj/argo-cd/blob/v3.6.7/cmd/argocd/commands/headless/headless.go#L279-L289
[settings]: https://github.com/argoproj/argo-cd/blob/v3.6.7/util/settings/settings.go#L2602
[usermgmt]: https://argo-cd.readthedocs.io/en/stable/operator-manual/user-management/
[clierr]: https://github.com/argoproj/argo-cd/blob/v3.6.7/util/errors/errors.go
[clidiff]: https://argo-cd.readthedocs.io/en/stable/user-guide/commands/argocd_app_diff/
[envvars]: https://argo-cd.readthedocs.io/en/stable/user-guide/environment-variables/
[netpol]: https://github.com/argoproj/argo-cd/tree/v3.6.7/manifests/base
[projects]: https://argo-cd.readthedocs.io/en/stable/user-guide/projects/
[dex]: https://github.com/argoproj/argo-cd/blob/v3.6.7/util/dex/config.go#L132-L138
[kubews]: https://docs.rs/kube/latest/kube/struct.Api.html
[getting]: https://argo-cd.readthedocs.io/en/stable/getting_started/
[tls]: https://argo-cd.readthedocs.io/en/stable/operator-manual/tls/
[installyaml]: https://github.com/argoproj/argo-cd/blob/v3.6.7/manifests/install.yaml
[hamanifest]: https://github.com/argoproj/argo-cd/tree/v3.6.7/manifests/ha
[core]: https://argo-cd.readthedocs.io/en/stable/operator-manual/core/
[operator]: https://github.com/argoproj-labs/argocd-operator
[eks]: https://docs.aws.amazon.com/eks/latest/userguide/argocd-comparison.html
[aks]: https://techcommunity.microsoft.com/blog/AzureArcBlog/gitops-with-argo-cd-extension-for-aks-is-now-generally-available/4562231
[radar]: https://github.com/skyhook-io/radar/blob/main/docs/gitops.md
[radar601]: https://github.com/skyhook-io/radar/issues/601
[lens]: https://docs.lenshq.io/k8slens/argo-cd/using-argo-cd/
[headlamp]: https://github.com/headlamp-k8s/plugins/tree/main/argocd
[h1506]: https://github.com/headlamp-k8s/plugins/issues/1506
[freelens]: https://github.com/Sebastian-Prokesch/freelens-argocd-extension
[k9s]: https://github.com/derailed/k9s/blob/master/plugins/argocd.yaml
[surveycopy]: https://blogs.apievangelist.com/blogs/argo-2025-07-02-argo-cd-2025-user-survey-results/
[cncf]: https://www.cncf.io/announcements/2025/07/24/cncf-end-user-survey-finds-argo-cd-as-majority-adopted-gitops-solution-for-kubernetes/
[survey]: https://blog.argoproj.io/argo-cd-2025-user-survey-results-ab045f7d5d9a
[cadence]: https://argo-cd.readthedocs.io/en/stable/developer-guide/release-process-and-cadence/
[tested]: https://argo-cd.readthedocs.io/en/stable/operator-manual/tested-kubernetes-versions/
[kind]: https://github.com/kubernetes-sigs/kind/releases/tag/v0.33.0
[privrepo]: https://argo-cd.readthedocs.io/en/stable/user-guide/private-repositories/
[ghsa43vj]: https://github.com/argoproj/argo-cd/security/advisories/GHSA-43vj-mr2c-f2gw
[ghsa32j2]: https://github.com/argoproj/argo-cd/security/advisories/GHSA-32j2-vqvw-hj3m
[ghsajj8j]: https://github.com/argoproj/argo-cd/security/advisories/GHSA-jj8j-82j2-7ph7
[cve42880]: https://nvd.nist.gov/vuln/detail/CVE-2026-42880
[i29987]: https://github.com/argoproj/argo-cd/issues/29987
[i16426]: https://github.com/argoproj/argo-cd/issues/16426
[i19640]: https://github.com/argoproj/argo-cd/issues/19640
[i14318]: https://github.com/argoproj/argo-cd/issues/14318
[i29600]: https://github.com/argoproj/argo-cd/issues/29600
[i3473]: https://github.com/argoproj/argo-cd/issues/3473
[i7352]: https://github.com/argoproj/argo-cd/issues/7352
[i3039]: https://github.com/argoproj/argo-cd/issues/3039
[i4808]: https://github.com/argoproj/argo-cd/issues/4808
[i14947]: https://github.com/argoproj/argo-cd/issues/14947
[i29438]: https://github.com/argoproj/argo-cd/issues/29438
[i12189]: https://github.com/argoproj/argo-cd/issues/12189
[i8325]: https://github.com/argoproj/argo-cd/issues/8325
[i9570]: https://github.com/argoproj/argo-cd/issues/9570
[i2355]: https://github.com/argoproj/argo-cd/issues/2355
[i7629]: https://github.com/argoproj/argo-cd/issues/7629
[i14607]: https://github.com/argoproj/argo-cd/issues/14607
[i4979]: https://github.com/argoproj/argo-cd/issues/4979
[i11498]: https://github.com/argoproj/argo-cd/issues/11498
[i6206]: https://github.com/argoproj/argo-cd/issues/6206
[i14414]: https://github.com/argoproj/argo-cd/issues/14414
