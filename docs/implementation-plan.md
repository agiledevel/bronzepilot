# Implementation plan

This is the work queue for the [orchestrator](../.agents/roles/orchestration.md). It fixes what is built, in which order, by whom, and what counts as done. It holds no progress: live state and evidence belong to the GitHub issue `[TPnn] Outcome` and its pull request, and the [v1 progress page](https://github.com/agiledevel/bronzepilot/milestone/1) shows the whole.

**How to use it**

1. Take the next row whose dependencies are merged, from the schedule of the current milestone. Fill two slots at most.
2. Create the issue from the row: outcome, dependencies, acceptance and exclusions. Link the row; do not copy it.
3. Use the implementer named in the table. The [routing rule](../.agents/roles/orchestration.md#choose-the-implementer) decides when a row changes hands.
4. A row that exceeds its size budget is split into `TPnna`, `TPnnb` and so on. A row that names two implementers is split the same way. Every acceptance criterion stays on an open issue, and the row is finished when all its parts are.
5. If a row waits for the owner, ask once, park it and take the next one. A parked row holds no slot.
6. Change a row only when its scope, order or dependency changes, and update its line in the tracking issue too. Keep finished rows, because other rows refer to them; a finished section may shrink to the link to its evidence.

The [design](design.md) is the baseline. The earlier planning documents and session ledger are in [Git history](https://github.com/agiledevel/talos-pilot/tree/258364bf2f9bd3937881317e99b58b58b1c5a94c/docs/plans).

## Milestones

| #   | Milestone                  | Finished when                                                                               | Rows                   | Plan                                                                  |
| --- | -------------------------- | ------------------------------------------------------------------------------------------- | ---------------------- | --------------------------------------------------------------------- |
| 1   | Foundation                 | The owner accepts the foundation on Linux (TP09)                                            | TP01–TP18              | [Below](#milestone-1-foundation)                                      |
| 2   | Connections and read views | An operator can connect, inspect and read logs (TP29). The read-only preview follows (TP31) | TP20–TP31              | [Below](#milestone-2-rows), details in [milestone 2](milestone-2.md)  |
| 3   | Creation and configuration | A disposable cluster is created, extended and reconfigured from the app                     | TP40–TP49              | [Outline](later-milestones.md#milestone-3-creation-and-configuration) |
| 4   | Kubernetes management      | Daily work in a namespace needs no other tool, with Argo CD and Flux too                    | TP50–TP59, TP100–TP104 | [Outline](later-milestones.md#milestone-4-kubernetes-management)      |
| 5   | Safe lifecycle operations  | Upgrades, drains and resets are safe on three control planes                                | TP60–TP69              | [Outline](later-milestones.md#milestone-5-safe-lifecycle-operations)  |
| 6   | Backup and recovery        | A deliberately broken control plane is restored                                             | TP70–TP74              | [Outline](later-milestones.md#milestone-6-backup-and-recovery)        |
| 7   | Kubernetes completeness    | Every Kubernetes row of the design has a verified path                                      | TP80–TP87              | [Outline](later-milestones.md#milestone-7-kubernetes-completeness)    |
| 8   | Release preparation        | v1 installs and works on every target system                                                | TP90–TP96              | [Outline](later-milestones.md#milestone-8-release-preparation)        |
| 9   | GitOps lifecycle           | After v1: Argo CD and Flux are managed from installation to removal, with full Git support  | TP110–TP120            | [Outline](later-milestones.md#milestone-9-gitops-lifecycle)           |

Milestones run in this order. TP31 waits for the owner's tag, so milestone 3 starts after TP29 and does not wait for it. The exact completion criteria are in [section 9 of the design](design.md#9-development-course). The owner decided on 2026-10-12 that milestone 1 may stay open for its macOS and Windows rows, TP10 and TP14, without blocking milestone 2. Every later gate that asks for all platforms lists them as not executed. Only TP95 needs them finished.

## Owner actions

Only the owner can do these. Agents prepare them and then wait.

| Action                                                                                                                                                     | Needed for                                             | Until then                         |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ | ---------------------------------- |
| Search the trademark registers for the name                                                                                                                | TP18, then TP31                                        | No public package                  |
| Accept or reject the foundation, in writing                                                                                                                | TP09, then milestone 2                                 | Foundation fixes continue          |
| Decide items 3.2 to 3.4 of the [UI and UX review](ux-review.md#3-reconsider-in-the-design)                                                                 | TP22                                                   | The design stays as it is          |
| Decide between Talos 1.14 and 1.15 after TP09                                                                                                              | Milestone 2 fixtures                                   | Talos 1.14                         |
| Confirm that Bronzepilot follows upstream Talos and supports no fork ([background](user-needs.md#8-changes-around-talos))                                  | TP64                                                   | Upstream only                      |
| Review the trust rules for kubeconfig exec plugins                                                                                                         | That part of TP23                                      | Exec plugins stay rejected         |
| Find two or three operators for a short test                                                                                                               | TP29                                                   | Milestone 2 stays open             |
| Provide a Mac and a Windows 11 machine                                                                                                                     | TP10, TP14, v1                                         | The preview covers Linux only      |
| Decide whether to add an explicit linking permission for Microsoft's WebView2 loader to the licence (recommended, [0026](decisions/0026-gpl-3-licence.md)) | TP10                                                   | No public Windows package          |
| Review the specification of each new milestone                                                                                                             | TP40, TP50, TP60, TP70, TP80, TP90, TP110              | The milestone does not start       |
| Push the test tag and the preview tag                                                                                                                      | TP15b, TP31b                                           | Drafts only                        |
| Decide the [open Argo CD and Flux questions](decisions/0027-argo-cd-and-flux.md#open-for-the-specifications)                                               | TP50 for the versions and dry runs, TP110 for the rest | The recommendations stay proposals |
| Sign the packages with your own credentials. Agents prepare the step and never hold the keys                                                               | TP93                                                   | Unsigned development packages      |

## Milestone 1: foundation

Start in the evidence record at its [checkpoint table](verification/milestone-1.md#checkpoint-status-and-acceptance-criteria) and open other sections only when a row needs them. The whole file is very long.

**Schedule.** Two slots. A step starts when TP01 is confirmed and its dependencies are merged; a slot does not wait for the other one.

| Step | Slot A           | Slot B                      | Reason for the order                                                                                 |
| ---- | ---------------- | --------------------------- | ---------------------------------------------------------------------------------------------------- |
| 1    | TP16             | TP02a, then TP02b           | The interface work and the Talos update share no files                                               |
| 2    | TP11             | TP05                        | TP11 changes the helper pipes, so it comes before live stream evidence                               |
| 3    | TP13             | TP03 with TP12              | One issue and one fixture session cover both live rows                                               |
| 4    | TP08a, harness   | TP04b                       | Kubernetes 1.36 needs the fixture that step 3 releases                                               |
| 5    | TP06             | TP15a, then TP07 after TP06 | TP06 tests the application with every earlier change. Packages are scanned once they install and run |
| 6    | TP08b, final run | —                           | Budgets are measured on the final package                                                            |
| 7    | TP09             | —                           | Collects every result for the owner                                                                  |

TP15b follows TP07 when the owner can push the tag. TP14 and then TP10 wait for machines; that order lets TP10 test the final credential vault. TP18 waits for the owner and blocks only TP31.

| Key   | Outcome                                                                                              | Depends on                        | Implementer                        | Reserves                              |
| ----- | ---------------------------------------------------------------------------------------------------- | --------------------------------- | ---------------------------------- | ------------------------------------- |
| TP01  | `main` passes its checks, security scans and native tests                                            | —                                 | Orchestrator confirms, SOL repairs | —                                     |
| TP02a | Talos and Kubernetes fixture pins, guarded bootstrap and baseline harness verified deterministically | TP01                              | SOL                                | —                                     |
| TP02b | Refreshed Talos and Kubernetes fixture qualified live and host restoration proved                    | TP02a                             | SOL                                | Talos fixture                         |
| TP03  | Stalled Talos streams proved on a live node                                                          | TP02b, TP11                       | SOL                                | Talos fixture                         |
| TP04a | Dormant kind pins, refusal, admission and ownership checked offline                                  | TP01                              | SOL                                | —                                     |
| TP04b | Kubernetes 1.35, 1.36 and 1.37 qualified live                                                        | TP04a, TP02b                      | SOL                                | Docker daemon; Talos fixture for 1.36 |
| TP05  | Clean Ubuntu 22.04 and Fedora desktop guests                                                         | TP01                              | SOL                                | KVM                                   |
| TP06  | Installed AppImage, DEB and RPM qualified                                                            | TP02b, TP03–TP05, TP11–TP13, TP16 | SOL                                | KVM, Talos fixture                    |
| TP07  | Final Linux artifacts scanned and checked                                                            | TP06                              | Haiku                              | —                                     |
| TP08  | Performance harness and enforced budgets                                                             | TP01; TP08b on TP07               | SOL                                | A quiet machine for TP08b             |
| TP09  | Foundation accepted on Linux                                                                         | TP02b, TP03–TP08, TP11–TP13, TP16 | Haiku                              | Owner                                 |
| TP10  | Installed macOS and Windows packages qualified                                                       | TP07, TP14                        | SOL                                | Mac, Windows 11 machine               |
| TP11  | Helper status never waits for a probe                                                                | TP01                              | SOL                                | Helper protocol                       |
| TP12  | Live cancellation during a reconnect attempt                                                         | TP02b, TP11                       | SOL                                | Talos fixture                         |
| TP13  | First migration does not fail with `DatabaseBusy`                                                    | TP01                              | SOL                                | —                                     |
| TP14  | Credential vault crate moved to keyring 4                                                            | TP01                              | SOL                                | macOS and Windows vaults              |
| TP15  | One release published end to end as a draft                                                          | TP01; TP15b on TP07               | Haiku                              | Owner tag for TP15b                   |
| TP16  | The shell shows only applied context and leaves room for data                                        | TP01                              | Haiku                              | —                                     |
| TP18  | Name cleared for a public package                                                                    | TP01                              | Haiku                              | Owner                                 |

## Foundation rows

### TP01 — Restore `main`

The temporary build advisory exception expired on 2026-11-11, so `main` could not build. Accept when Foundation checks, Security scans and Native tests on all four systems pass for one commit on `main`. The first two run on every push. Start the third for the same commit with `gh workflow run native.yml --ref main -f revision=<sha> -f system=all`. Cache maintenance is not part of this gate. A repair of `main` belongs to TP01 and may start at once. The Windows native job had failed on every scheduled run. Its fixes passed [once on Windows](https://github.com/agiledevel/talos-pilot/actions/runs/51872267565) before the project was renamed, so confirm them on `main`.

### TP02 — Refresh Talos and the fixture

TP02 requires both parts. Dependencies on the full fixture result pass through TP02b.

#### TP02a — Deterministic pins, bootstrap and harness

Move the Talos module, `talosctl`, the image and the fixture manifest together after checking the current patch in primary sources. Move the fixture's Kubernetes patch in the same change. Verify the pinned CLI in a guarded bootstrap and prove that the launcher selects exactly the four baseline cases: read and stream, reader and denied identities, wrong targets and authority, and endpoint failover. Run the deterministic rejection tests and affected repository gates. [Issue #13](https://github.com/agiledevel/bronzepilot/issues/13)

The new fixture is called `bronzepilot-c4` ([0025](decisions/0025-rename-to-bronzepilot.md)). The owner approved [its names, host commands and actions](verification/fixtures/talos-c4-disposable.md#renamed-fixture) for milestones 1 and 2 on 2026-12-26. Add the new versions to that entry first, then change the runbook, the manifest `tests/fixtures/talos-c4.json`, the probe namespace and the constants in both harnesses and their tests together.

Use 1.14.9 or later, because [Talos advisories](https://github.com/siderolabs/talos/security/advisories) from November and December 2026 affect earlier 1.14 releases. The owner decided on 2026-12-26 that the first release stays on Talos 1.14 and Kubernetes 1.35–1.37. Review Talos 1.15 and Kubernetes 1.38 after TP09. That review weighs two advisories fixed only in 1.15: GHSA-3w6x-qqr2-7jqq and GHSA-p7p9-8vf7-3xmj.

#### TP02b — Live fixture evidence and restoration

After TP02a merges, provision the approved disposable fixture under the [allowlist](verification/fixtures/talos-c4-disposable.md#renamed-fixture) and [runbook](verification/fixtures/runbook.md). Record the ISO identity and digest. Replace the inherited, unusable Kubernetes CA fingerprint with the SHA-256 of the live fixture's decoded inline CA before Kubernetes dispatch. Run the four Talos baseline cases and Kubernetes list and watch harness, then prove host restoration in the same session. Stall, reboot and cancellation remain in TP03 and TP12. [Issue #15](https://github.com/agiledevel/bronzepilot/issues/15)

### TP03 — Prove stall detection live

The harness exists; no live case has run. Run it after TP11, because TP11 changes the owner of the helper pipes that these streams use. Do not tune the retry policy, the 30-second window or the 15-second deadline to pass. Use only the worker, resolve its QEMU process by state directory and machine name, and never simulate a partition with firewall rules.

TP03 and TP12 change the same test file and share one fixture session, so they are one issue, `[TP03] [TP12]`, with one pull request. Three checks of the harness are too weak. The contract author corrects them before the session:

- Its limits of 50 and 97 seconds include five seconds for scheduling. Record the measured times and explain any above 45 or 92 seconds.
- The reboot case takes the expected outcome from the stream itself. Measure with a separate probe when the worker first delivers a new snapshot; an open port is not enough. The stream must recover if that was before the deadline of its last retry, and must end `TALOS_UNAVAILABLE` if it was later. Repeat a run that is too close to the deadline to decide. The issue plan fixes that margin and the most repetitions before the session.
- The cancellation case waits for the reboot to finish, so it cancels a stream that has already recovered. The reboot must run independently.

1. A suspended worker produces a stale marker within 45 seconds.
2. The same subscription ends `TALOS_UNAVAILABLE` within about 92 seconds and shows nothing as current after the marker.
3. A worker resumed at the marker recovers in the same session with generation and sequence each advanced by one.
4. An idle healthy stream stays current for more than 60 seconds.
5. The reboot case records its measured outage and asserts the matching outcome. Record when the marker appears relative to the reboot: 30 to 45 seconds supports [decision 0013](decisions/0013-talos-stream-stall-detection.md), an immediate watch failure refutes its reading.
6. No case leaves the worker suspended, on success, failure or panic.
7. TP12: a cancellation lands on an observed retry, or on the wait before one, and ends the stream within five seconds.
8. The four baseline cases of TP02 still pass, and the host is restored to its baseline.

Update decision 0013's unverified section and the C4 row.

### TP04 — Qualify the Kubernetes versions

#### TP04a — Verify fixture guards offline

Synthetic checks cover the
[dormant kind candidates](verification/fixtures/kind-kubernetes.md), both launch
refusals, and shared admission, ownership, and request limits. Offline check 12
is complete for two distinct boundaries. Harness-owned dispatch stops at the
local `Unresolved` latch. Successful cancellation of the intended watch stops
new reader transport calls and polls at gate closure. The interval between
those events remains unproved, and a request handed off before gate closure can
arrive afterward.

Failed cancellation stays `Unproved`. The run and cleanup stay `Unresolved`,
even if a later local join succeeds. An absent session or unavailable registry
leaves the join unproved. An overdue join is reported and retained. The
synthetic evidence leaves live behavior, descendant exit, and restoration
pending. [Check 12 disposition](https://github.com/agiledevel/bronzepilot/issues/39#issuecomment-8110656678)

#### TP04b — Qualify the Kubernetes versions live

Kubernetes 1.36 runs inside the Talos fixture, so that part waits until TP03 and TP12 release it. 1.35, 1.36 and 1.37 run on kind clusters named `bronzepilot-*` on the existing Docker daemon, with node images pinned by digest from primary sources. They prove Kubernetes behavior only. With 1.36 on kind too, the Kubernetes rows of milestone 2 do not need the Talos fixture. Name the clusters and their permitted actions in an allowlist first. Never touch existing containers. If a tool needs a firewall, zone or bridge change, stop and ask.

For each version: a real paginated list; an allowed and a restricted read; add, change, delete and recreate through the watch; prompt cancellation; recovery after a disconnect. Once: a wrong identity, a wrong server version and a wrong manifest are rejected, and cleanup succeeds after a partial setup and after a failed test. A version that cannot be provisioned stays pending with the missing resource named. Run the fixtures from an explicit workflow or locally, never as a required check ([decision 0016](decisions/0016-ci-test-tiering.md)).

Confirm the unexpected-version refusal on a real disposable server after the
synthetic version comparisons in TP04a.

### TP05 — Clean Linux guests

QEMU with user-mode networking, no host firewall, bridge or zone change. Name the guests and their permitted actions in an allowlist first. Pin the Ubuntu 22.04 and current Fedora image URLs and digests with their retrieval date. Use an immutable base with disposable overlays, a non-root desktop user, a graphical session, D-Bus and a working Secret Service, and no development tools. Provide one repeatable script with real exit codes, bounded waits and cleanup on success and failure. An image without a desktop vault is not enough.

### TP06 — Installed packages on Linux

Rows F9-02 to F9-07 in the [package evidence](verification/f9-linux-packages.md): clean install, launch, reinstall and uninstall with retained profile data; packaged helper handshake with no global tool; vault available, locked and unavailable, and a stored credential after a restart; editor, terminal and chart offline in each format; missing or wrong helper, crash, stalled startup, non-ASCII paths and quitting with an active stream, each with nothing left running. The active stream needs a Talos endpoint that the guest can reach, so this row also reserves the Talos fixture. Start the fixture first, because its baseline allows no other QEMU process, and stop the guest before the fixture is removed. Do not disable the WebKit sandbox, run as root, or put test support into the installer.

### TP07 — Final Linux artifacts

Rows F9-08 to F9-10: production exclusion and notices checked in the actual payload of all three formats, tamper tests, per-format scans, and a recorded signing feasibility without invented credentials.

The [licence review](decisions/0026-gpl-3-licence.md) covers only npm, Rust and Go components. Accept when a generated list names every other library in the AppImage with its version, licence text and the address of its exact source, the Go and Rust standard libraries have their notices, and a package with an unlisted library fails the check.

### TP08 — Budgets

A reproducible command records hardware, OS, WebView, display, revision, method and repetitions. Measure cold and warm start, interaction latency for the main views, idle CPU and memory, and growth under a sustained stream, as distributions. Report native, real-cluster and synthetic load separately, using the [initial performance fixture](design.md#verification-strategy). List the parts of it that need milestone 2 as not measurable yet; TP29 measures them. Derive each budget from the measurement with a written margin, and show that a deliberate overrun fails. Never raise the 256-event probe cap for a measurement.

### TP09 — Foundation accepted on Linux

Every milestone 1 criterion links to a result on the final revision or is listed as unexecuted with its reason. `pnpm verify --all` passes on the final tree and a separate review of the whole change is resolved. The owner then reviews a short summary in `docs/verification/foundation-owner-review.md`: a walkthrough, rough edges, tradeoffs, measurements, supported environments, deferred rows and the decisions requested. Acceptance needs an explicit dated answer; silence is not acceptance. Until then the milestone stays in progress.

### TP10 — macOS and Windows packages

Needs macOS 13.3 and the current release on Apple Silicon and Intel, and Windows 11. A newer system does not prove the minimum ([decision 0010](decisions/0010-macos-minimum-webview.md)). Repeat TP06 and TP07 with the DMG and NSIS installers, Keychain and Credential Manager. The approved Talos fixture does not cover this row, so agree with the owner on an endpoint for the active stream first. Add the notice for the NSIS stub. Review whether macOS should mirror the View menu, as a proposal only. The `Win11 Jump` virtual machine is not a test target.

### TP11 to TP18

- **TP11 (R3).** `status()` returns during a multi-event probe, with one owner of the helper pipes and no second helper ([limitation](protocol/helper-v1.md)). Required before any view polls status.
- **TP12.** Part of the issue of [TP03](#tp03--prove-stall-detection-live), which holds its acceptance.
- **TP13.** `concurrent_initialization_serializes_the_first_migration` failed twice on hosted Ubuntu and passed 25 of 25 local runs. Find the cause; a retry in the test is not a fix.
- **TP14.** keyring 4 restructures the credential backends. Accept with store, restart and failure evidence on each OS using the [vault qualification procedure](verification/tp14-vaults.md), and remove [decision 0017](decisions/0017-keyring-zbus-advisory-applicability.md)'s records if its unused crates leave the lockfile.
- **TP15.** TP15a comes before TP31a and TP15b before TP31b, because the preview uses the same path. The parallel asset builds and the gated draft have only been linted. The workflow also attaches the installers of every platform. **TP15a** changes it: a draft can be limited to named systems, with checksums for exactly its files. It does not wait for the owner. **TP15b** publishes one draft with a version of its own, such as `0.1.0-alpha.1`, set in a reviewed pull request, because a tag is never reused. Do not push a tag to obtain test installers; use the qualification workflow.
- **TP16.** Section 1 of the [UI and UX review](ux-review.md#1-correct-now), with its row counts as acceptance. The first item needs a regression test that edits the namespace during a live watch.
- **TP18.** Accept when the owner's trademark search is recorded in [0025](decisions/0025-rename-to-bronzepilot.md) with registers, date and result. The owner registered the domains on 2026-12-26. Agents do not judge the legal result.

## Milestone 2 rows

Starts after TP09. [Milestone 2](milestone-2.md) holds the full specification of each packet.

**Schedule.** `TP20 → TP21 → TP22 → TP23`, then two slots: `TP24 → TP25` and `TP27 → TP28 → TP30`. Then `TP26 → TP29 → TP31`. TP30 also needs the log viewer from TP25. If TP20 finds a newer Talos or Kubernetes patch, the update is an issue of its own, TP20b, for SOL with the Talos fixture. Only generated IPC files may overlap between the slots, as the owner accepted: the later merge rebases and generates them again. New contract types get a file of their own. A change to a file that both slots use, such as the shell, a shared list component or `docs/verification/milestone-2.md`, is merged from one slot before the other touches it. TP27, TP28 and TP30 use the kind clusters of TP04, so TP24 and TP25 keep the Talos fixture. TP29 repeats the affected Kubernetes cases on it.

| Key  | Outcome                                       | Packet                                                                                      | Implementer                         | Reserves                       |
| ---- | --------------------------------------------- | ------------------------------------------------------------------------------------------- | ----------------------------------- | ------------------------------ |
| TP20 | Foundation handoff recorded                   | [M2.0](milestone-2.md#m20--accept-the-foundation-handoff-and-establish-the-evidence-record) | Haiku                               | —                              |
| TP21 | Profiles, context import and export           | [M2.1](milestone-2.md#m21--deliver-backend-profiles-and-safe-multi-context-import)          | SOL backend, Haiku views            | Storage schema                 |
| TP22 | Cluster selection, routes, tabs, shared list  | [M2.2](milestone-2.md#m22--add-cluster-selection-namespace-scope-and-per-cluster-tabs)      | Haiku                               | Shell state                    |
| TP23 | Linked access and connection states           | [M2.3](milestone-2.md#m23--link-access-and-expose-independent-connection-states)            | SOL backend, Haiku views            | Talos fixture                  |
| TP24 | Talos read subscriptions, including etcd      | [M2.4](milestone-2.md#m24--extend-the-helper-with-owned-talos-read-subscriptions)           | SOL                                 | Helper protocol, Talos fixture |
| TP25 | Talos nodes, services and logs                | [M2.5](milestone-2.md#m25--deliver-talos-nodes-services-and-bounded-live-diagnostics)       | SOL backend, Haiku views            | Talos fixture                  |
| TP26 | Overview                                      | [M2.6](milestone-2.md#m26--add-a-bounded-overview-with-independent-health-summaries)        | SOL backend, Haiku views            | kind clusters, Talos fixture   |
| TP27 | Kubernetes discovery and lists                | [M2.7](milestone-2.md#m27--add-permission-aware-kubernetes-discovery-and-list-views)        | SOL discovery, Haiku lists          | kind clusters                  |
| TP28 | Details, events and read-only YAML            | [M2.8](milestone-2.md#m28--add-safe-resource-details-events-and-read-only-yaml)             | SOL redaction, Haiku views          | kind clusters                  |
| TP30 | Read-only Pod logs                            | [M2.10](milestone-2.md#m210--add-read-only-pod-logs)                                        | SOL backend, Haiku views            | kind clusters                  |
| TP29 | Milestone qualified, handoff to TP40 recorded | [M2.9](milestone-2.md#m29--qualify-the-milestone-and-prepare-the-creation-handoff)          | SOL                                 | All fixtures, owner            |
| TP31 | Read-only preview published                   | [Below](#tp31--read-only-preview)                                                           | Haiku prepares; the owner publishes | TP15, TP18, owner tag          |

### TP31 — Read-only preview

**TP31a, preparation**, starts when TP29 is accepted ([0024](decisions/0024-scope-from-user-needs.md)) and TP15a is merged. **It must merge before TP43 and TP46**, the first rows that can change a cluster. Its merge commit is the revision of the preview; record it on the issue. Accept when:

1. A test proves that no command in the package can change a cluster.
2. `docs/release-preview.md` describes what this preview does, that it changes nothing in a cluster, its known limits, that it is unsigned, how to remove it and where to report a problem. The present text describes the foundation and would be wrong.
3. The version is set, and it is not the one TP15b uses.

**TP31b, publication**, waits for TP31a, TP15b, TP18 and the owner, and uses exactly that revision. If it needs a fix after TP43 or TP46 has merged, ask the owner. Accept when:

1. The installers of that revision, built by the qualification workflow, are installed and qualified on every system that the preview is offered for.
2. The owner pushes the tag. The draft contains installers for those systems only, and checksums for exactly its files.
3. The draft's files pass their checksums, and one installed from the draft starts and connects to a kind cluster.
4. The owner publishes the draft.

## Dates

- **2027-02-28:** the one Trivy exception, [GO-2026-5932](ci-release.md#security-scans-codeql-and-trivy), expires. Open its issue by 2027-02-14. Repeat its proof, then renew or remove it. Never widen it.
