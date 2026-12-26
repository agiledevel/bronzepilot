# Milestone 2: Connections and read views

Status: specified on 2026-10-11, not started. Work starts after the Linux foundation is accepted ([TP09](implementation-plan.md#tp09--foundation-accepted-on-linux)); order and dependencies are in the [implementation plan](implementation-plan.md#milestone-2-rows).

## 1. Objective

Milestone 2 delivers context import and linking, a cluster overview, Talos nodes, services and logs, and the Kubernetes discovery and resource browser. Invalid credentials, partial permissions, unavailable nodes and reconnects must produce usable states. This document places design rows in packets and fixes their contracts, limits and acceptance. The [design](design.md) and [quality standards](quality.md) take precedence.

## 2. Scope and boundaries

| Deliver in milestone 2               | Acceptance boundary                                                                                                                                                                    |
| ------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Saved profiles and context selection | Explicit Talos/kubeconfig context selection, rename/tags/favorites, explicit credential export, backend credential references, independent connection health and storage mode          |
| Connection linking                   | Kubeconfig-only and Talos-only profiles; explicit linking of imported or Talos-retrieved Kubernetes access without assuming both APIs identify the same cluster                        |
| Overview                             | Bounded health, version, node, and event summaries with timestamps, provenance, partial permission and stale states                                                                    |
| Talos read views                     | Node inventory/details, service status, service/kernel logs, and safe resource/event inspection using upstream clients and sensitivity metadata                                        |
| Kubernetes read browser              | Built-in and discovered resources, basic CRD discovery, namespaced/cluster scope, list/filter/sort, details, conditions, events, read-only YAML, read-only Pod logs, basic owner links |
| Context-safe desktop UX              | Cluster switcher, namespace scope, hash routing, a separate workspace and tabs per cluster, accessible status and recovery actions                                                     |

The table condenses these [design](design.md) rows. Each is placed in a
packet below so none is lost between milestones:

| Design row or page                                               | Milestone 2 placement                                                                                                 |
| ---------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| Cluster profiles: import, test, rename/tag, select endpoints     | M2.1 import/rename/tag and endpoint selection; M2.3 connection test                                                   |
| Cluster profiles: inspect certificate expiry                     | M2.3, where the API or credential exposes it                                                                          |
| Cluster profiles: export credentials explicitly                  | M2.1, by owner decision (section 8); the design's milestone table leaves it unassigned                                |
| Contexts and namespaces: favorites, health, access inspection    | M2.1 favorites; M2.3 health; M2.2/M2.7 permission feedback                                                            |
| Node inspection: CPU/memory/disks/volumes/network/extensions     | M2.4 projections, M2.5 views                                                                                          |
| Node inspection: services and containers                         | M2.4 projections, M2.5 views; read-only, with no restart action                                                       |
| Live diagnostics: logs, node events, process/resource inspection | M2.4/M2.5; the process list is deferred past v1 by [0024](decisions/0024-scope-from-user-needs.md)                    |
| Kubernetes Nodes: links to matching Talos nodes                  | M2.6, using demonstrated identity evidence only                                                                       |
| Navigation: Home (saved clusters, connection state)              | M2.2/M2.3; "recent operations" waits for the operation engine                                                         |
| Navigation: Overview, Talos, Custom resources, Kubernetes groups | Entries arrive with their working views, per [0009](decisions/0009-desktop-shell-layout.md)                           |
| Version matrix: legacy 1.33/1.34 browsing                        | Not a milestone 2 acceptance row; M2.7 records whether it ran and M2.9 tracks the remainder for release qualification |

Creation/configuration mutation belongs to milestone 3. Kubernetes CRUD, Pod
exec/forwarding, workload logs and workload actions belong to milestone 4. Lifecycle
operations, backup/recovery, Helm, metrics integration, rich topology/custom
columns/bulk actions remain in their design milestones. Overview shows an
unavailable optional metrics state until the metrics integration exists.
Keep every v1 feature commitment; this is a sequencing boundary.

A read view must not introduce a service restart, configuration apply, Secret
reveal, or arbitrary helper RPC as a convenience action. Access-review API
requests may inform permission feedback; server authorization is always final.
Fixture setup mutations are separately allowlisted harness activity.

## 3. Existing implementation

These paths existed on 2026-10-11. Locate them again before editing and reuse
the contracts and code that the foundation added since.

| Boundary                     | Inspect before editing                                                                                                                                                                                                                                                                                  |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Native commands/capabilities | [lib.rs](../src-tauri/src/lib.rs), [main capability](../src-tauri/capabilities/main.json), [build.rs](../src-tauri/build.rs)                                                                                                                                                                            |
| Storage/import               | [storage runtime](../src-tauri/src/storage/runtime.rs), [kubeconfig parser](../src-tauri/src/storage/kubeconfig.rs), [Talos sessions](../src-tauri/src/talos.rs), [storage contract](storage/storage-v1.md), [0005](decisions/0005-native-kubeconfig-import.md)                                         |
| Contracts and helper         | [Rust DTO source](../src-tauri/src/contracts.rs), [application IPC](protocol/application-ipc.md), [helper protocol](protocol/helper-v1.md), [helper owner](../src-tauri/src/helper/service.rs), [Talos client](../helper/internal/talosprobe/client.go)                                                 |
| Renderer                     | [shell](../src/components/PilotApp.svelte), [shell state](../src/lib/state/shell.svelte.ts), [transport](../src/lib/ipc/transport.ts), [cluster view](../src/features/clusters/ClustersView.svelte), [0008](decisions/0008-svelte-skeleton-renderer.md), [0009](decisions/0009-desktop-shell-layout.md) |
| Harnesses and automation     | [native tests](../tests/native/helper-status.spec.ts), [Talos fixture harness](../scripts/talos-fixture.ts), [fixture authority](verification/fixtures/talos-c4-disposable.md), [CI](../.github/workflows/check.yml), [CI/release setup](ci-release.md)                                                 |

Facts at the reviewed baseline that constrain milestone 2:

- Talos credentials are **session-only**. The store in `talos.rs` admits four
  sessions and bounds an import to 64 KiB, eight endpoints and 64 configured
  nodes. No persistent Talos credential kind exists. Persisting a talosconfig is
  new M2.1 work under the storage contract, not a reuse of C4.
- The configured-node bound limits default targets only. Node inventory comes
  from upstream member discovery, so the design's 100-node fixture must not be
  capped by, or derived from, the talosconfig node list.
- [Storage v1](storage/storage-v1.md) has a nonsecret profile display name,
  credential references with a bounded free-form `value_kind` (unique per
  profile), and encrypted values whose AAD binds profile, reference and value
  kind. One Talos and one Kubernetes credential per profile therefore fit
  without a schema change; tags, favorites and link metadata have no field. [0005](decisions/0005-native-kubeconfig-import.md) writes a generic
  display name and keeps the imported context label out of plaintext rows.
- The C4 Talos probe view and foundation F3's Workloads feasibility view are
  scaffolding for these features. M2.5 and M2.7 absorb or remove them rather
  than leave two paths to the same data. Preserve their tests where they still
  describe behavior.
- [0008](decisions/0008-svelte-skeleton-renderer.md) defers the router
  choice, a small hash router or SvelteKit, to the first routed view, which
  M2.2 introduces.

Keep pinned tools and committed lockfiles. Resolve new API/dependency questions
from primary documentation for the selected version before writing dependent
code. Do not invent SDK methods, pick a new stack, or copy a CLI's lifecycle
implementation. Foundation F3 pins TanStack Query's Svelte adapter; extend that
setup rather than adding a second one. The router and list virtualization need
concrete compatibility/license/advisory evidence when introduced. Use the
existing foundation editor wrappers rather than a second worker setup.

## 4. Contracts, ownership, and resource budgets

These are implementation requirements, not names of existing commands or DTOs.
M2.0 inventories the accepted foundation contracts and M2.1/M2.4/M2.7 define
the exact additions with producer/consumer tests.

- Rust owns profiles, credential references, API clients, discovery caches,
  bounded projections, subscriptions, and shutdown. Go owns Talos API calls.
  Ordinary Kubernetes browsing stays in Rust and shares the foundation adapter.
- A profile has a stable opaque ID and independent optional Talos/Kubernetes
  associations. Distinguish saved profile, imported context, active session,
  target node, and subscription IDs. Labels/endpoints are not cluster identity.
  Linking records an explicit association; it does not establish cryptographic
  equivalence. Show independently observed identities and allow unlinking.
- Keep imported context labels, endpoint material, credentials, and sensitive
  metadata encrypted according to the storage contract. A name the user types
  may occupy the existing nonsecret display-name column, and the rename control
  says that this name is stored unencrypted. The importer never copies an
  imported context label there. Tags and favorites have no v1 field; by owner
  decision (section 8) they are encrypted value kinds, which need no schema
  change and stay hidden until the vault opens. Version any schema change, test
  upgrade/rollback with synthetic v1 data, and preserve unknown-future schema
  rejection. Session-only credentials never become persistent implicitly.
- Native import reads bounded selected files in zeroizing backend memory. Return
  only safe context summaries and opaque selection tokens with an expiry and
  owner. Selection cannot reopen a renderer-supplied path or substitute another
  import. Cancel/expiry releases temporary material. Do not overwrite source
  kubeconfig/talosconfig files.
- Startup can list nonsensitive profile metadata without opening the vault or
  connecting. A user action that opens encrypted metadata or connects may access
  the vault. A restored tab does not silently launch authentication executables.
- Every query/cache key includes profile/session generation, API family,
  namespace or cluster scope, group/version/resource, selectors, sort and page
  identity. Every stream also carries subscription, generation, and sequence.
  Late results for an old connection never populate its replacement or a
  different tab. Replace a snapshot atomically after a successful bounded relist.
- Retain accepted foundation limits for session admission, in-flight requests,
  subscriptions, frames, projection bytes, delivery acknowledgement, retry,
  timeout and cancellation ([application IPC](protocol/application-ipc.md)).
  Today the adapters admit four Talos and four Kubernetes sessions separately,
  and seven Kubernetes watches plus one Talos probe reach the global ceiling of
  eight. Linked sessions must reconcile these caps. Do not count a saved profile
  as an active client or assume a single helper stream multiplexes.
- Before adding each stream, record its numeric per-message, queue, retained
  byte/item, task and aggregate session limits in application/helper contracts.
  A proposed starting log ring is 5,000 lines and 4 MiB per viewer, with at most
  two live log viewers globally; both limits apply. Verify against the accepted
  foundation measurements before adopting them. Overflow visibly reports lost
  data and drops bounded old log entries; object-watch overflow instead becomes
  stale and resyncs. Do not increase the 256-event foundation probe cap silently.
- Log exports use a native destination picker and explicit scope review, stream
  bounded chunks, and handle cancellation/partial output. Logs stay in memory by
  default and may contain workload/operator secrets: no automatic persistence,
  payload logging, telemetry, or background export.
- Navigation stops inactive resource watches/log follows unless an explicitly
  visible shell-owned task retains them. Pause behavior must say whether capture
  continues into the bounded ring. Closing a tab/session, unlinking/replacing
  credentials, failed startup, channel loss and app shutdown cancel and join
  owned tasks and release clients, caches, permits and secret buffers.
- Normal sessions verify TLS. Never convert authenticated failure to maintenance
  mode or insecure TLS. Permission, credential, certificate, unsupported API,
  unavailable, partial, bounded and stale states remain distinct.
- Default projections exclude Secret data/stringData, raw configuration, tokens,
  arbitrary annotations, and unfiltered SDK errors. Generic/custom objects may
  themselves contain secrets: project approved fields by default. Explicit
  read-only YAML inspection is temporary, bounded, redacted, and excluded from
  persisted query caches. Secret reveal is a separate later flow.

## 5. Execution packets

Sequence: **M2.0 → M2.1 → M2.2 → M2.3 → (M2.4 → M2.5 and M2.7 → M2.8 → M2.10 in parallel) → M2.6 → M2.9**.
M2.10 also needs the log viewer from M2.5.
The parallel packets use different adapters. Only generated IPC files may overlap.
Serialize their changes to other shared contracts, the shell, shared list
components and the evidence file.
Each packet leaves a runnable app and updates its contracts and documentation.
An unavailable required integration keeps its packet in progress.

### M2.0 — Accept the foundation handoff and establish the evidence record

**Prerequisite:** TP09. **Result:** the implementing
session can identify accepted APIs, limits, measured budgets and platform/version
evidence without reconstructing chat history.

1. Inspect the current revision and working tree. Reconcile every foundation
   acceptance row with final-candidate evidence; resolve stale status prose. The
   macOS and Windows rows that the owner deferred (TP10, TP14) are listed as not
   executed.
2. Create `docs/verification/milestone-2.md` with these packet IDs, observable
   acceptance criteria, base revision, environment/tool pins, and pending status.
   Do not prepopulate passes from this planning document.
3. Record the now-existing Kubernetes adapter paths, storage handles, offline
   editor wrapper, performance commands and helper scheduling contract. Identify
   extensions versus replacements. Preserve the acknowledged-delivery contract.
4. Refresh frozen/locked installs and applicable baseline gates. Identify fixture
   identity/version allowlists and available native/platform runners.
5. Recheck the current Talos 1.14 patch and the Kubernetes fixture patches from
   primary sources, per the design's version policy. A newer patch moves module,
   CLI, image and manifests together, as F1 did, in an issue of its own. Record the expiry dates of
   accepted security exceptions.

**Acceptance:** prerequisite rows have evidence, except the deferred ones; the baseline passes or newly
found defects are fixed and verified before dependent feature packets proceed.

### M2.1 — Deliver backend profiles and safe multi-context import

**Prerequisite:** M2.0. **Result:** an operator explicitly selects contexts and
saves or retains a session-only profile, then can reopen, rename, tag, favorite,
or remove it without revealing credentials, and can export a credential only
through an explicit reviewed action.

1. Extend native Talos/kubeconfig import to enumerate safe bounded context
   summaries, explicitly choose contexts, and atomically associate credentials.
   Reuse existing validation; reject unsupported auth before any SDK action.
   Add the persistent Talos credential kind under the storage contract. The
   session-only Talos path remains for an unavailable vault or explicit choice.
   Also accept Talos access without a talosconfig: CA, client certificate and key
   from files that the native picker opens, plus typed endpoints. Rust reads the
   files; their content never reaches the renderer.
2. Add backend profile list/update/remove and credential association services.
   Duplicate names remain distinguishable by opaque identity; repeated imports
   require explicit create/update choice and never overwrite another profile.
   Let the operator choose the endpoint order and default targets from the
   imported context's validated lists. Store that choice with the encrypted
   credential, since endpoints are sensitive. The official client still owns
   failover.
3. Store tags and favorites as encrypted value kinds, per the section 8 owner
   decision. Add a tested schema migration only where schema v1 cannot
   represent an association. Separate deleting local credentials from any
   cluster action; block or close dependent sessions through their owner
   before removal.
4. Add explicit credential export, per the section 8 owner decision. The
   operator picks one profile credential and reviews its scope: profile, API,
   contexts, and the fact that the file holds usable unencrypted credentials.
   Rust writes the selected bytes through a native save dialog straight to that
   destination, with owner-only permissions where the platform supports them.
   The bytes never cross IPC, are never logged, and never replace an imported
   source file. Cancel or a failed write leaves no partial file, and nothing
   records the destination path. Portable encrypted recovery bundles remain
   milestone 6 work.
5. Store an environment label and a read-only lock per profile. Imported
   profiles start locked ([0024](decisions/0024-scope-from-user-needs.md)). Say
   when an import ignores `proxy-url` instead of dropping it silently.
6. Cover persistent, session-only and mixed mode; vault unavailable/locked;
   cancelled picker; missing/deleted context; malformed/oversized import;
   atomic failure, concurrent update and restart with encrypted credentials.
   For export, cover cancel, an unwritable or existing destination, an
   interrupted write, session-only credentials, and a plaintext-sentinel scan
   of logs, IPC and the database.

**Gates:** Rust, generated IPC/TypeScript, actual native allowed/denied import and
storage flows, migration/encryption/redaction/restart checks. Source files remain
unchanged; imported bytes/paths stay behind the backend boundary.

### M2.2 — Add cluster selection, namespace scope, and per-cluster tabs

**Prerequisite:** M2.1. **Result:** profile selection opens implemented read
destinations; each cluster keeps its own workspace and tabs
([0023](decisions/0023-cluster-workspaces.md)), so changing the cluster never
retargets an open tab.

1. Introduce the first hash routes with explicit unknown-route recovery. Use
   stable IDs, never credentials, endpoints or imported context labels in URLs.
   By owner decision (section 8), use a small hash router: a pinned package,
   or a minimal in-repository router over rune state. Record the choice, with
   pin, license, advisory, CSP and native evidence, in an ADR that completes
   0008's deferral. SvelteKit is not adopted.
2. Add the cluster switcher above navigation, profile management in Settings,
   Home's saved clusters with their connection state, namespace selection, and
   visible context, including the environment label, in the switcher, the status bar and each work view. Add navigation entries
   only with their implemented view.
3. Extend the TanStack Query setup that foundation F3 established to profile
   and session-scoped keys. Keep presentation state in scoped rune modules; do
   not copy authoritative object caches into separate global stores. A replaced
   session invalidates its keys.
4. A workspace holds a namespace scope of one, several or all namespaces.
   Returning to a view restores its filter, sort, selection and scroll position.
5. Deliver the command palette, the shortcuts and the menus from one command
   list, zoom to 200%, a copy action on full names, and the cluster in the window
   title. Add an About view with the version, the [licence](decisions/0026-gpl-3-licence.md),
   the missing warranty and the address of the source code. The `/` shortcut acts only in a list.
6. Agree the shared list and detail pattern of the [UI and UX
   review](ux-review.md#2-change-in-the-milestone-2-plan) here. M2.5 and M2.7
   both build on it.
7. Test two clusters with identical resource names, tab restore/close, removed
   profiles, unknown hash, changed namespace, slow old responses and keyboard
   focus. Do not require namespace enumeration permission to use an explicitly
   entered allowed namespace.

**Gates:** renderer/state tests, browser/axe in both themes and densities, shell
sizes 1280×800/1024×700/720×480, production build and actual native context flow.

### M2.3 — Link access and expose independent connection states

**Prerequisite:** M2.2. **Result:** Talos-only, Kubernetes-only and linked
profiles connect explicitly; failure of one API leaves the other usable.

1. Build connection test/open/close on foundation sessions. Project version,
   certificate expiry where available, supported capabilities, and safe endpoint
   metadata; classify invalid credentials, TLS, permission and transport failure.
2. Link an imported Kubernetes context explicitly. Also retrieve kubeconfig via
   an authorized Talos connection using the official client, keeping bytes in
   private pipes/Rust storage; review the observed API target before linking.
   Retrieval failure cannot replace existing credentials or break Talos access.
3. Preserve exec/auth-provider rejection by default. For supported kubeconfig
   exec authentication, first define a narrow backend trust contract and threat
   review: native executable selection/resolution, exact arguments/configuration
   binding, working directory/environment allowlist, deadlines, output limits,
   cancellation, credential redaction, expiry and trust invalidation on changes.
   Show a safe explicit trust review before invocation, use no shell, and never
   launch at import/startup. This is a backend credential-provider adapter, not
   renderer process access. Credentials cannot be passed in arguments or
   environment variables; providers requiring that remain unsupported.
   Unsupported providers remain actionable errors.
4. Warn before a Talos certificate expires and explain how to regain access after
   it has. Replacing a credential keeps the profile and its workspace. An
   unreachable cluster never blocks switching. From a saved cluster on Home, one
   Connect action and one navigation lead to a live list.
5. Test admin and restricted identities, expired/wrong certificates, one API
   offline, endpoint failover, helper failure, unlink/relink, restart and stale
   connection results. Test exec denial invokes nothing, changed binary/config
   invalidates trust, and a trusted synthetic provider's failures/cleanup.

**Gates:** Rust/Go/contract/renderer gates, native trust/permission boundary,
allowlisted live Talos retrieval/linking and Kubernetes connection cases. Record
the supported auth subset explicitly; unimplemented exec trust stays open here.

### M2.4 — Extend the helper with owned Talos read subscriptions

**Prerequisite:** M2.3. **Result:** node inventory and service/resource reads
have distinct identities and bounded lifetimes; a diagnostic stream cannot
indefinitely block helper control/status or another admitted read.

1. Resolve the tracked R3 serialization limitation
   ([TP11](implementation-plan.md#tp11-to-tp18)). Use one child
   owner to route admitted requests/events/cancellation and prioritize control
   outcomes. Document numeric concurrency/queue limits; do not add competing
   readers of the same pipe or start a helper per table row.
2. Extend Protobuf at its source with explicit read operation kinds and safe
   projections. Check capability/version negotiation and incompatible builds.
   Preserve cancel-safe framing, node-pinned COSI streams and sensitive-resource
   rejection using pinned upstream metadata.
3. Use upstream discovery and typed resources for members, role, version, stage,
   readiness, unmet conditions, clock state, schematic, hardware/storage/network/
   extensions, services, containers, node events, safe diagnostics, and etcd
   members, status and alarms. Read the pinned upstream role
   rules for each RPC before relying on `os:reader`. Redact
   addresses that embed credentials, such as extra manifest URLs. Permit explicit target selection when discovery is denied; never turn a
   partial member list into complete cluster health.
4. Test concurrent control/stream work, unknown IDs, cancellation races, partial
   frames, slow consumers, overflow, denied resources, TLS failure, helper exit,
   reconnect replacement generations and parent shutdown.

**Gates:** Rust/Go including race tests, cross-language fixtures/regeneration,
actual native channels and allowlisted live reads with restricted identities.

### M2.5 — Deliver Talos nodes, services, and bounded live diagnostics

**Prerequisite:** M2.4. **Result:** an operator selects a node, inspects its
safe details/services/events, and follows service or kernel logs with clear scope.

1. Add searchable nodes and detail/service/container/resource and etcd views
   using M2.4 projections. State why a node is unhealthy in this order:
   reachability, certificate, clock, unmet conditions, etcd, services, network,
   disks. Show per-node permission/unavailable/stale states and
   explicit target identity. Warn when a Talos endpoint is a virtual IP; an
   import cannot tell, because it only lists endpoints. Fold the C4 probe view's read and stream into these
   views and remove the separate probe page once they cover it.
2. Add log source selection, timestamps, follow/pause, search/filter, clear and
   explicit export, with line wrap and JSON formatting. Separate display pause from stopping capture; expose truncation
   and reconnect gaps. Implement the section 4 retention/export contract.
3. On node/source/tab change, stop the old source and reject its late events.
   Returning to a tab starts a new identified follow; no hidden background logs.
4. Test reader/denied roles, absent service, unavailable worker, noisy logs,
   incomplete UTF-8 chunks, export cancellation/failure, helper death and shutdown.

**Gates:** renderer/browser/axe, Rust/Go/contract gates, native file/channel
checks, live multi-node/service/kernel diagnostics and observed task cleanup.

### M2.6 — Add a bounded overview with independent health summaries

**Prerequisite:** M2.5 and M2.8. **Result:** the overview identifies which API, nodes,
and permissions contribute to its health summary and when each observation aged.

1. Compose lightweight Kubernetes node/workload/event and Talos summaries with
   backend ownership. Overview subscribes only while active; avoid a watch for
   every discovered resource. Reuse admitted sessions and existing projections.
2. Keep healthy/degraded/connecting/unavailable/unauthorized/unsupported/stale
   states and partial coverage distinct. Do not compute healthy from zero visible
   objects or missing permission. Show optional metrics as unavailable until
   supported; no fabricated charts or alternate metrics adapter.
3. Link safe summary items into the implemented Talos and Kubernetes details. Correlate Talos/Kubernetes
   nodes only using demonstrated identity evidence; ambiguous matches remain
   unlinked rather than matching display names alone.
4. Test either API offline, restricted namespace-only access, no nodes/events,
   missing optional APIs, stale summary recovery and switching clusters mid-load.

**Gates:** backend invariant tests, renderer/browser/axe, native subscriptions,
live restricted/partial/offline scenarios and measured watch/resource budgets.

### M2.7 — Add permission-aware Kubernetes discovery and list views

**Prerequisite:** M2.3. **Result:** accessible built-in and custom resource
types are browsable in their correct namespace/cluster scope.

1. Extend foundation dynamic discovery in Rust. Bound API groups, versions,
   resource descriptors and response bytes; keep preferred/served versions and
   verbs explicit. Handle unavailable aggregated APIs and denied discovery as
   partial results. Never hide a list permission error as an empty resource list.
2. Add basic CRD discovery and generic resource navigation. Replace foundation
   F3's Workloads feasibility view with the generic list, keeping its
   permission, pagination and stale-response tests. A CRD appearing,
   changing served version, or disappearing refreshes relevant discovery/cache
   generations; inaccessible CRD definitions do not imply no custom APIs exist.
3. Give built-in lists age, restarts, node, reason, a count per state that also
   filters, and columns the user can hide. Restarts are a number, not a fault
   color. Unhealthy rows sort first when a list loads; rows never move under the
   pointer during live updates. Every list shows the age of its data.
4. Reuse paginated list/watch/relist and acknowledged delivery. Virtualize the
   rendered list; document whether search/sort is server-supported or only within
   the loaded bounded snapshot. Avoid claiming global sort across partial pages.
5. Validate selectors/scope/GVR and backend cursor ownership. No renderer URL,
   arbitrary API proxy or unbounded raw-object command. Respect list-only,
   watch-denied and namespace-only identities with usable bounded refresh paths.
6. Test 410/relist, repeated expiration, RBAC/scope faults, absent optional APIs,
   CRD install/remove, cluster-scoped resources, UID replacement, high volume,
   overflow and cancellation on scope change.

**Gates:** Rust/IPC/renderer, native channels, disposable Kubernetes 1.36 and
affected core read/discovery/watch cases on 1.35/1.37. CRD/RBAC fixture changes
must be named in the allowlist before the harness applies them. Record whether
legacy 1.33/1.34 discovery and browsing ran. If not, M2.9 tracks the gap as
release qualification work.

### M2.8 — Add safe resource details, events, and read-only YAML

**Prerequisite:** M2.7. **Result:** selecting a resource opens details for its
exact cluster/scope/GVR/UID, with bounded conditions/events and explicit YAML.

1. Define approved common and built-in detail projections; bound owner references,
   conditions, messages and events. Treat untrusted messages as text. Generic
   custom views begin with metadata and approved fields.
2. Distinguish deleted/recreated objects, missing get/event permission and removed
   API versions. Owner links preserve cluster, namespace and UID; an inaccessible
   related resource leaves the current view usable.
3. Reuse the lazy offline Monaco wrapper for explicit read-only YAML with
   redaction, byte/time bounds and disposal. Exclude Secret values and clear
   temporary documents on close/session replacement. No apply/save mutation or
   persistent raw-object cache is added in this packet. Hide `managedFields` by
   default, and show requests and limits on Pods and workloads.
4. Test malicious markup, annotations/custom secret-bearing fields, oversize
   documents/events, missing related APIs, deletion/recreation, stale detail
   response, native offline workers and editor cleanup.

**Gates:** backend projection/redaction tests, renderer/browser/axe, real native
worker/CSP/detail flow, live restricted built-in/custom resource checks.

### M2.10 — Add read-only Pod logs

**Prerequisite:** M2.8; the log viewer from M2.5. **Result:** an operator follows
the current or previous log of one container from the Pod they are looking at.

1. Add an owned log follow in Rust with the section 4 buffer, retention and
   cancellation rules. Bind it to the Pod's cluster, namespace, name and UID.
2. Reuse the M2.5 viewer: follow, pause, search, line wrap, JSON formatting,
   truncation notices and explicit export. Add container choice and timestamps.
3. When the Pod is replaced or deleted, keep the captured lines, mark the gap and
   say what happened. Following a whole workload is milestone 4 work.
4. Test a denied `pods/log` permission, a container that has not started, a
   missing previous log, a restart during follow, noisy output, split UTF-8 and
   cancellation on scope change.

**Gates:** Rust/IPC/renderer, native channels, disposable Kubernetes 1.36 and the
affected cases on 1.35/1.37.

### M2.9 — Qualify the milestone and prepare the creation handoff

**Prerequisite:** M2.0–M2.8 and M2.10 accepted. **Result:** milestone 2 has a recorded
acceptance decision and a concrete handoff to milestone 3.

1. Run the final applicable suites and real fixture scenarios on the final
   candidate. Refresh affected native/package/vault/helper evidence on the
   platforms qualified so far; build runners alone do not prove minimum OS use. List
   the deferred macOS and Windows rows as not executed.
2. Run the accepted foundation performance harness/budget command against the
   new profiles, queries, logs and virtualized lists. Separate synthetic
   20-profile/3-cluster/100-node/10,000-object load from native/live evidence.
   Resolve regressions before accepting the milestone.
3. Perform a separate correctness, security, ownership, cleanup, accessibility
   and documentation review. Update setup/import/auth/reconnect/export guidance,
   supported versions, limitations, generated contracts and dependency notices.
4. Review the matrix below with the owner, together with every section 8
   question still open and any untracked legacy-version rows. Update the implementation plan for
   milestone 3 only after acceptance. Two or three operators find a failing Pod and a node
   with a stopped service without help; record where they hesitate. Record what TP40
   needs to turn the
   [milestone 3 outline](later-milestones.md#milestone-3-creation-and-configuration)
   into a specification: durable operation plans, locks, journaling and
   reconciliation come before its first mutation.

## 6. Verification

`pnpm verify` selects the local gates ([quality-gates](../.agents/skills/quality-gates/SKILL.md)). Live
reads use the harnesses in the [fixture runbook](verification/fixtures/runbook.md);
extend the [allowlist](verification/fixtures/talos-c4-disposable.md) before a new
action, identity or node. Package rows need actual bundles, not the
`--no-bundle` executable.

Fixture authority is independent of a profile's display label. Verify manifest
identity, API endpoint, version, synthetic credentials, and allowed setup/fault
actions before connecting. Reuse recorded host remediation authorization only
within its existing scope. Destroy fixtures and restore the recorded host
baseline after success and failure; document anything deliberately retained.

## 7. Milestone acceptance matrix

Every row starts pending. Link implementation, revision, commands, actual
environments, results and unexecuted limits in `docs/verification/milestone-2.md`.

| Required result                           | Packets   | Evidence                                                                                                                                                  |
| ----------------------------------------- | --------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Foundation accepted                       | M2.0      | All original C/FND acceptance rows except the deferred macOS and Windows rows, measured budgets, final review and milestone handoff                       |
| Safe profile/context lifecycle            | M2.1      | Atomic import/selection, persistent/session/mixed modes, migration, restart, rename/tag/favorite/remove, reviewed credential export, no plaintext secrets |
| Context and navigation isolation          | M2.2      | Two clusters with same names, namespaces, workspace separation, old response rejection, keyboard/resize/theme checks                                      |
| Independent linked access                 | M2.3      | Talos-only/Kubernetes-only/linked access, retrieval, mismatched/failed links, restricted identities, TLS and trusted exec failure paths                   |
| Talos read/diagnostic views               | M2.4–M2.5 | Upstream read semantics, sensitivity handling, node routing, bounded logs/export, permission/reconnect/helper/control/cleanup cases                       |
| Honest overview                           | M2.6      | Partial coverage, API independence, stale/recovery, missing metrics and identity-safe node links                                                          |
| Kubernetes discovery/browser              | M2.7–M2.8 | Built-in/custom scope, optional/denied APIs, pagination/watch/relist, UID identity, safe detail/YAML/events and version matrix                            |
| Read-only Pod logs                        | M2.10     | Current/previous log of one container, denied `pods/log`, replaced or deleted Pod with a marked gap, bounded buffer, export, cancellation on scope change |
| Native/platform/performance qualification | M2.9      | Real native/fixture evidence, affected packages/vaults/offline CSP on the platforms qualified so far, measured budgets, no production test surfaces       |
| Documentation and review                  | M2.9      | Current contracts/workflows/setup, final diff review, explicit limitations, owner milestone review and next handoff                                       |

## 8. Open questions and decision triggers

**Owner decisions (2026-10-11).** The owner accepted three recommendations:

1. **Tags and favorites are encrypted.** They are stored as encrypted value
   kinds under schema v1 and decision 0005, and appear once the vault opens.
   Startup lists profiles by display name without them. No schema migration or
   0005 amendment is planned for them.
2. **A small hash router serves the first routes.** M2.2 records the pinned
   router, or a minimal in-repository one over rune state, in an ADR that
   completes 0008's deferral. SvelteKit is not adopted.
3. **Explicit credential export is milestone 2 work.** It is delivered in M2.1,
   because the design's milestone table leaves it unassigned. This assigns an
   existing v1 row; it does not change the release scope.

**Owner decisions (2026-12-26).** Each cluster has its own workspace and tabs
([0023](decisions/0023-cluster-workspaces.md)). Talos and Kubernetes views are
built in parallel after M2.3, and the overview comes last. The first release
stays on Talos 1.14 with its latest patch and on Kubernetes 1.35–1.37.
[0024](decisions/0024-scope-from-user-needs.md) adds user needs, Pod logs and etcd
health to this milestone, and a read-only preview after it.

No other milestone 2 scope question is open. The following need an answer
before the step that depends on them. A default applies unless the owner
directs otherwise. An owner-required item blocks only its dependent step.

| Question                                                              | Resolution point       | Default and escalation                                                                                                                                                                                                  |
| --------------------------------------------------------------------- | ---------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Does F2's saved-credential listing need to change for profiles?       | M2.0 inventory         | Reuse F2's handle and label rules as accepted. A different identity or label model needs its own evidence and decision                                                                                                  |
| Which kubeconfig exec providers can be trusted, and on what contract? | M2.3 step 3            | The design permits trusted exec. Write the trust contract and threat review before any code. It runs no provider until the review is accepted. Providers that need credential arguments or environment stay unsupported |
| Do the starting log-ring and viewer limits survive measurement?       | M2.5, against F10 data | 5,000 lines/4 MiB per viewer and two live viewers. Change them only with the measurements and the contract update                                                                                                       |
| Does a new Talos 1.14 patch or Kubernetes fixture patch exist?        | M2.0, M2.9             | Refresh module, CLI, image and manifests together after primary-source verification. Never mix versions                                                                                                                 |
| Does the Trivy exception expire during this milestone?                | Before 2027-02-28      | Repeat the applicability evidence and renew or remove it. Never widen one to unblock a packet                                                                                                                           |
