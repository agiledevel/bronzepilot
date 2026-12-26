# Implementation plan

This plan fixes the order and acceptance of the remaining work. It is not a progress log: live state and evidence belong to the GitHub issue `[TPnn] Outcome` and its pull request. Update a row only when its scope, order or dependency changes, and remove it when its result is recorded in the linked evidence.

The [design](design.md) is the baseline, [milestone 1 evidence](verification/milestone-1.md#checkpoint-status-and-acceptance-criteria) holds the checkpoint criteria, and [milestone 2](milestone-2.md) defines the next features. The earlier planning documents and session ledger are in [Git history](https://github.com/agiledevel/talos-pilot/tree/258364bf2f9bd3937881317e99b58b58b1c5a94c/docs/plans).

## Order

`TP01 → TP02 → (TP03 and TP04 in parallel) → TP05 → TP06 → TP07 → TP08 → TP09`, then milestone 2 in its own order. TP10 has no hardware. TP16 comes directly after TP01, by owner decision. TP17 finishes before TP06, so package evidence carries the final name. TP11 to TP15 fill free slots.

| Key  | Outcome                                                           | Depends on              | Blocked by                          |
| ---- | ----------------------------------------------------------------- | ----------------------- | ----------------------------------- |
| TP01 | `main` builds and every scheduled workflow is green               | —                       | Owner merge of the revival change   |
| TP02 | Talos 1.14 patch and fixture versions refreshed                   | TP01                    | Fixture session                     |
| TP03 | Stalled Talos streams proved on a live node                       | TP02                    | Fixture session                     |
| TP04 | Kubernetes 1.35, 1.36 and 1.37 qualified                          | TP02                    | Container tooling check             |
| TP05 | Clean Ubuntu 22.04 and Fedora desktop guests                      | TP01                    | —                                   |
| TP06 | Installed AppImage, DEB and RPM qualified                         | TP05                    | An external stream source           |
| TP07 | Final Linux artifacts scanned and checked                         | TP06                    | —                                   |
| TP08 | Performance harness and enforced budgets                          | TP01, final run on TP07 | —                                   |
| TP09 | Foundation accepted on Linux                                      | TP02–TP08               | Owner review                        |
| TP10 | Installed macOS and Windows packages qualified                    | TP07                    | No macOS or Windows machine         |
| TP11 | Helper status never waits for a probe                             | TP01                    | Needed before TP24                  |
| TP12 | Live cancellation during a reconnect attempt                      | TP02                    | Fixture session                     |
| TP13 | First migration does not fail with `DatabaseBusy`                 | TP01                    | —                                   |
| TP14 | Credential vault crate moved to keyring 4                         | TP01                    | Vault evidence on macOS and Windows |
| TP15 | One release published end to end as a draft                       | TP07                    | Owner tag                           |
| TP16 | Current shell shows only applied context and leaves room for data | TP01                    | Finish before TP09                  |
| TP17 | New project name and a licence                                    | TP01                    | Owner chooses both                  |

The owner decided on 2026-10-12 that milestone 1 may stay open for the macOS and Windows rows without blocking milestone 2. Milestone 2 feature work starts after TP09.

## Foundation rows

### TP01 — Restore `main`

The temporary build advisory exception expired on 2026-11-11, so `main` could not build. Accept when Foundation checks, Security scans and all four Native tests runners pass on `main` for one commit. The Windows native job had failed on every scheduled run; its two fixes are only proved by that run.

### TP02 — Refresh Talos and the fixture

Move the Talos module, `talosctl`, the image and the fixture manifest together after checking the current patch in primary sources. Move the fixture's Kubernetes patch in the same session. Re-run the read, stream and Kubernetes harnesses under the [runbook](verification/fixtures/runbook.md). Never mix versions. Use 1.14.9 or later, because [Talos advisories](https://github.com/siderolabs/talos/security/advisories) from November and December 2026 affect earlier 1.14 releases. The owner decided on 2026-12-26 that the first release stays on Talos 1.14 and Kubernetes 1.35–1.37. Review Talos 1.15 and Kubernetes 1.38 after TP09. That review weighs two advisories fixed only in 1.15: GHSA-3w6x-qqr2-7jqq and GHSA-p7p9-8vf7-3xmj.

### TP03 — Prove stall detection live

The harness is ready; no live case has run. Do not tune the retry policy, the 30-second window or the 15-second deadline to pass. Use only the worker, resolve its QEMU process by state directory and machine name, and never simulate a partition with firewall rules.

1. A suspended worker produces a stale marker within 45 seconds.
2. The same subscription ends `TALOS_UNAVAILABLE` within about 92 seconds and shows nothing as current after the marker.
3. A worker resumed at the marker recovers in the same session with generation and sequence each advanced by one.
4. An idle healthy stream stays current for more than 60 seconds.
5. The reboot case records its measured outage and asserts the matching outcome. Record when the marker appears relative to the reboot: 30 to 45 seconds supports [decision 0013](decisions/0013-talos-stream-stall-detection.md), an immediate watch failure refutes its reading.
6. No case leaves the worker suspended, on success, failure or panic.
7. The six earlier live cases still pass, and the host is restored to its baseline.

Update decision 0013's unverified section and the C4 row.

### TP04 — Qualify the Kubernetes versions

Kubernetes 1.36 runs inside the Talos fixture. 1.35 and 1.37 run on kind clusters named `talos-pilot-*` on the existing Docker daemon, with node images pinned by digest from primary sources. They prove Kubernetes behavior only. Never touch existing containers. If a tool needs a firewall, zone or bridge change, stop and ask.

For each version: a real paginated list; an allowed and a restricted read; add, change, delete and recreate through the watch; prompt cancellation; recovery after a disconnect. Once: a wrong identity, a wrong server version and a wrong manifest are rejected, and cleanup succeeds after a partial setup and after a failed test. A version that cannot be provisioned stays pending with the missing resource named. Run the fixtures from an explicit workflow or locally, never as a required check ([decision 0016](decisions/0016-ci-test-tiering.md)).

A server that reports an unexpected version has no test today; add one that fails when the version is ignored.

### TP05 — Clean Linux guests

QEMU with user-mode networking, no host firewall, bridge or zone change. Pin the Ubuntu 22.04 and current Fedora image URLs and digests with their retrieval date. Use an immutable base with disposable overlays, a non-root desktop user, a graphical session, D-Bus and a working Secret Service, and no development tools. Provide one repeatable script with real exit codes, bounded waits and cleanup on success and failure. An image without a desktop vault is not enough.

### TP06 — Installed packages on Linux

Rows F9-02 to F9-07 in the [package evidence](verification/f9-linux-packages.md): clean install, launch, reinstall and uninstall with retained profile data; packaged helper handshake with no global tool; vault available, locked and unavailable, and a stored credential after a restart; editor, terminal and chart offline in each format; missing or wrong helper, crash, stalled startup, non-ASCII paths and quitting with an active stream, each with nothing left running. Do not disable the WebKit sandbox, run as root, or put test support into the installer.

### TP07 — Final Linux artifacts

Rows F9-08 to F9-10: production exclusion and notices checked in the actual payload of all three formats, tamper tests, per-format scans, and a recorded signing feasibility without invented credentials.

### TP08 — Budgets

A reproducible command records hardware, OS, WebView, display, revision, method and repetitions. Measure cold and warm start, interaction latency for the main views, idle CPU and memory, and growth under a sustained stream, as distributions. Report native, real-cluster and synthetic load separately, using the [initial performance fixture](design.md#verification-strategy). Derive each budget from the measurement with a written margin, and show that a deliberate overrun fails. Never raise the 256-event probe cap for a measurement.

### TP09 — Foundation accepted on Linux

Every milestone 1 criterion links to a result on the final revision or is listed as unexecuted with its reason. `pnpm verify --all` passes on the final tree and a separate review of the whole change is resolved. The owner then reviews a short summary in `docs/verification/foundation-owner-review.md`: a walkthrough, rough edges, tradeoffs, measurements, supported environments, deferred rows and the decisions requested. Acceptance needs an explicit dated answer; silence is not acceptance. Until then the milestone stays in progress.

### TP10 — macOS and Windows packages

Needs macOS 13.3 and the current release on Apple Silicon and Intel, and Windows 11. A newer system does not prove the minimum ([decision 0010](decisions/0010-macos-minimum-webview.md)). Repeat TP06 and TP07 with the DMG and NSIS installers, Keychain and Credential Manager. Review whether macOS should mirror the View menu, as a proposal only. The `Win11 Jump` virtual machine is not a test target.

### TP11 to TP16

- **TP11 (R3).** `status()` returns during a multi-event probe, with one owner of the helper pipes and no second helper ([limitation](protocol/helper-v1.md)). Required before any view polls status.
- **TP12.** The remaining live cancellation shape in the [milestone record](verification/milestone-1.md).
- **TP13.** `concurrent_initialization_serializes_the_first_migration` failed twice on hosted Ubuntu and passed 25 of 25 local runs. Find the cause; a retry in the test is not a fix.
- **TP14.** keyring 4 restructures the credential backends. Accept with store, restart and failure evidence on each OS, and remove [decision 0017](decisions/0017-keyring-zbus-advisory-applicability.md)'s records if its unused crates leave the lockfile.
- **TP15.** The parallel asset builds and the gated draft have only been linted. Do not push a tag to obtain test installers; use the qualification workflow.
- **TP17.** Another public Talos tool uses the name ([review](user-needs.md#7-name)). Check candidates against GitHub, package registries and trademarks before the owner chooses. Change the product name, bundle identifier, data directory, vault service name, binary, packages and documents together. No user data exists yet, so no migration is needed.
- **TP16.** Section 1 of the [UI and UX review](ux-review.md#1-correct-now), with its row counts as acceptance. The first item needs a regression test that edits the namespace during a live watch.

## Milestone 2 rows

| Key  | Packet                                                                                                                    |
| ---- | ------------------------------------------------------------------------------------------------------------------------- |
| TP20 | [M2.0](milestone-2.md#m20--accept-the-foundation-handoff-and-establish-the-evidence-record) Accept the handoff            |
| TP21 | [M2.1](milestone-2.md#m21--deliver-backend-profiles-and-safe-multi-context-import) Profiles, multi-context import, export |
| TP22 | [M2.2](milestone-2.md#m22--add-cluster-selection-namespace-scope-and-per-cluster-tabs) Cluster selection, routes, tabs    |
| TP23 | [M2.3](milestone-2.md#m23--link-access-and-expose-independent-connection-states) Linked access and connection states      |
| TP24 | [M2.4](milestone-2.md#m24--extend-the-helper-with-owned-talos-read-subscriptions) Talos read subscriptions                |
| TP25 | [M2.5](milestone-2.md#m25--deliver-talos-nodes-services-and-bounded-live-diagnostics) Talos nodes, services, logs         |
| TP26 | [M2.6](milestone-2.md#m26--add-a-bounded-overview-with-independent-health-summaries) Overview                             |
| TP27 | [M2.7](milestone-2.md#m27--add-permission-aware-kubernetes-discovery-and-list-views) Kubernetes discovery and lists       |
| TP28 | [M2.8](milestone-2.md#m28--add-safe-resource-details-events-and-read-only-yaml) Details, events, read-only YAML           |
| TP29 | [M2.9](milestone-2.md#m29--qualify-the-milestone-and-prepare-the-creation-handoff) Qualification and handoff              |
| TP30 | [M2.10](milestone-2.md#m210--add-read-only-pod-logs) Read-only Pod logs                                                   |
| TP31 | [Read-only preview](decisions/0024-scope-from-user-needs.md) published by the owner, after TP17 and TP29                  |

Order: `TP20 → TP21 → TP22 → TP23 → (TP24 → TP25 and TP27 → TP28 → TP30 in parallel) → TP26 → TP29 → TP31`.

## Dates

- **2027-02-28:** the one Trivy exception, [GO-2026-5932](ci-release.md#security-scans-codeql-and-trivy), expires. Repeat its proof, then renew or remove it. Never widen it.
