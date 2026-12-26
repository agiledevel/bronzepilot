# TP10 macOS and Windows package qualification

Preparation A defines the procedure and evidence record for [issue #24](https://github.com/agiledevel/bronzepilot/issues/24).
The source baseline for this procedure is `8719b1b89a0ac70bbc5cb382fe4ad25431b70ae5`.
All package, hardware, vault and live cases await later authorization.
Stage A reviews this document against [TP06 through TP10](../implementation-plan.md#tp06--installed-packages-on-linux)
and [F9-01 through F9-10](f9-linux-packages.md), with the frozen install, quick/docs checks
and selected verification at the committed documentation revision.
No prepared qualification steps were executed in this pass.

## Entry gates for later execution

- Require [TP07](../implementation-plan.md#tp07--final-linux-artifacts) for complete
  added-library and standard-library notice coverage, and [TP14](https://github.com/agiledevel/bronzepilot/issues/23)
  for the final native vault. At the preparation baseline, Cargo still pins keyring
  3.6.3 with target-scoped Apple and Windows providers. The merged SQLite WAL
  contention fix ([#29](https://github.com/agiledevel/bronzepilot/pull/29)) addresses
  database opening after migration. Installed vault, restart and Windows app-data
  ACL evidence are still due. See the [storage contract](../storage/storage-v1.md#master-key-vault-and-session-only-memory).
- Obtain owner approval for dedicated clean targets, exact workflow dispatch and
  artifact access. Assign one operator per target with a standard-user desktop,
  a restorable clean baseline and no development tools or global cluster CLI.
  Record the actual runtime and how it was provisioned, including offline
  prerequisites. An unavailable target or runtime leaves the cell open.
- Obtain a separate owner decision on the WebView2 proposal and review the exact
  NSIS and loader notice coverage before distribution. Signing, notarization,
  tags and releases require separate owner action. Public Windows packaging
  remains on hold.
- For the live case, obtain explicit approval for a disposable endpoint with a
  dedicated allowlist and cleanup procedure. The [existing Talos allowlist](fixtures/talos-c4-disposable.md)
  excludes TP10. Keep ambient contexts, existing VMs and owner clusters outside
  the run. Reserve the approved endpoint exclusively for the live case.

## Target matrix

| Cell | Runtime target                 | Installer target       | Status and reason                   |
| ---- | ------------------------------ | ---------------------- | ----------------------------------- |
| M1   | macOS 13.3 on Apple Silicon    | aarch64-apple-darwin   | Unexecuted (dedicated Mac required) |
| M2   | macOS 13.3 on Intel            | x86_64-apple-darwin    | Unexecuted (dedicated Mac required) |
| M3   | Current macOS on Apple Silicon | aarch64-apple-darwin   | Unexecuted (dedicated Mac required) |
| M4   | Current macOS on Intel         | x86_64-apple-darwin    | Unexecuted (dedicated Mac required) |
| W1   | Windows 11 on x86_64           | x86_64-pc-windows-msvc | Unexecuted (dedicated PC required)  |

Record the current macOS release at execution and ask the owner about any
unavailable OS/CPU pairing. Keep that cell open pending an explicit decision.
Use the native architecture for each cell. The macOS 13.3 rows require opened
and working installed apps on 13.3 and `LSMinimumSystemVersion` equal to `13.3`
in the shipped app's `Info.plist`. Record WebKit's actual `CFBundleVersion` on
each Mac. Record the WebView2 runtime version and setup path on Windows.
Windows 10 remains outside this matrix. See [decision 0010](../decisions/0010-macos-minimum-webview.md)
and the [design targets](../design.md#initial-packaging-targets).

## B. Build and verify artifact identity (F9-01)

Use the read-only, manually dispatched [Package qualification workflow](../../.github/workflows/qualification.yml)
for one final merged SHA after clearance. The workflow builds all four targets
through [build-assets.yml](../../.github/workflows/build-assets.yml). The tag-based
release path now selects draft attachments through a reviewed
`.github/release-targets/<version>.txt` on the tagged commit. That selection
governs draft attachments only. Qualification still uses its full matrix and a
separate retained artifact for each target. See the [release workflow contract](../ci-release.md#tag-free-package-qualification)
and [reviewed draft selection](../ci-release.md#reviewed-draft-selection).

1. Keep the three original TP10 downloads in separate target directories.
   Preserve them intact as evidence from the same run and attempt. Record the
   full source SHA, version, run ID and attempt, and target artifact IDs.
   Each target contributes one installer, `<target>-provenance.json` and
   `<target>-SHA256SUMS.txt`.
2. Check all entries in the three target directories before copying. Reject
   subdirectories, symlinks, other non-regular entries, and any filename
   collision, including names the destination filesystem treats as equivalent.
   Create a fresh, empty verification directory outside the original downloads.
   Copy every entry directly into it with its exact filename and bytes, without
   overwriting any destination file. Stop on a collision or copy error. Retain
   the originals and discard only the incomplete copy.
3. Use that single flat directory as `<dir>`. It must contain nine regular files
   directly at its root. From the matching checkout run:

```sh
pnpm release:verify --directory "<dir>" --mode qualification \
  --revision "<sha>" --version "<version>" \
  --targets aarch64-apple-darwin,x86_64-apple-darwin,x86_64-pc-windows-msvc
```

Require the clean flat set to verify all three targets and installers, and
confirm the recorded run and attempt against the provenance and downloads.
Preserve the verified set. Create a separate copy of it for each missing,
foreign, swapped or altered-byte case. Require the expected rejection for
each change and record the first failure if the clean set fails or a negative
case fails for a different reason. See [release asset tests](../../scripts/release-assets.test.ts)
and [artifact tests](../../scripts/lib/artifacts.test.ts). Build-output helper
hashes identify the inputs to bundling. Record package, extracted helper and
installed helper hashes separately to account for packaging transformations.

## C. Inspect the actual payloads (F9-04, F9-08)

1. Mount each verified DMG image read-only. Check its actual app with
   `pnpm payload:check --platform macos-app --root "<app>"`. Inspect the shipped
   `Info.plist`, inspect executable architectures and inventory the app, libraries,
   helper and legal resources by relative path, type and hash. Compare the
   mounted and installed trees. The hosted check covers the app before imaging.
2. Record the NSIS installer archive members, stub and linked or embedded
   components, then inventory the clean installed tree separately. Use a reviewed
   extraction method that accounts for components invoked during installation.
   The workflow checks the Windows release directory. Record any missing
   extraction or inventory coverage as open and stop payload acceptance.
3. Reconcile both formats with the expected paths and identities. On disposable
   copies, demonstrate that the inspection detects an extra executable and a
   same-path swapped helper. Check expected helper identity as well as file name.
   Exclude unexpected programs, drivers, mock/test commands, maintainer tools
   and bypasses. On the running installed app check for a driver listener.
   `pnpm production:check` supplies supporting build evidence. Use the
   [payload tests](../../scripts/lib/payload.test.ts) to identify existing checks.

## D. Notices, scans and signing feasibility (F9-09)

Run `pnpm notices:check` against the candidate checkout and
`pnpm notices:check-packaged -- "<extracted-legal-directory>"` against the real
legal resources of each payload. Check that the exact regular files
`LICENSE`, `third-party-manifest.json` and `THIRD-PARTY-NOTICES.txt` defined
in the [Tauri configuration](../../src-tauri/tauri.conf.json) are delivered.
Demonstrate failure for missing, extra and changed files on copies. See the
[packaged notice tests](../../scripts/lib/notices/payload.test.ts) and
[notice-generation decision](../decisions/0020-dependency-notice-generation.md).

Compare the extracted inventories with reviewed, exact versions, notice texts
and source references for every added library, Go and Rust standard libraries,
the NSIS stub and plugins, and the WebView2 loader and any runtime components
actually conveyed. Treat an unexpected or unlisted component as a failed
coverage check. Record the scanner version, database date, input hash, result
and unresolved findings for each DMG and the NSIS installer as required by
[TP07](../implementation-plan.md#tp07--final-linux-artifacts). Record actual
signature state and feasibility for macOS signing/notarization and Windows
publisher signing. The preparation authorizes no signing action.

### NSIS notice worksheet

Start at the pinned Tauri CLI 2.13.1 and identify the exact bundler source,
build/run evidence and download selection for the target. For every NSIS
component, record upstream distribution and version, archive/source URL and
SHA-256, notice-text location, required attribution, exact source obligations
for review, and proposed notice placement. Bind it to shipped bytes with the
archive member identity, digest and a documented match to the emitted installer,
accounting for transformations such as compression where relevant.

| Component                      | Evidence to collect                                   | Status |
| ------------------------------ | ----------------------------------------------------- | ------ |
| NSIS installer stub            | Bundler selection, upstream stub and emitted identity | Open   |
| Bundled NSIS plugins, if any   | Plugin set, member paths and individual source inputs | Open   |
| Compression components, if any | Exact included code and bound upstream source         | Open   |

Confirm presence or absence for each candidate component. The
[component manifest](../../legal/third-party-manifest.json) records WebView2 SDK
1.0.3800.47. The manifest and CLI pin leave the emitted stub's distribution,
version, digest, text and obligations unresolved. Compare with TP07 coverage
and the complete extracted inventory before notice sign-off. Reviewed source
inputs, generator updates, actual notice inclusion and packaged proof remain
open. Coordinate shared notice work after TP07 and TP14 integration.

### WebView2 permission proposal for owner review

Review a version-specific GPLv3 section 7 additional permission for portions
whose copyright holders adopt it. The proposed permission would allow linking
those portions with the unmodified Microsoft WebView2Loader from SDK
1.0.3800.47 solely to load the WebView2 runtime, and conveying the resulting
combination. The proposal excludes the runtime and other SDK components and
leaves applicable third-party terms in force. Reassess after any SDK change.

Before deciding, identify the exact loader binary and linkage in the candidate,
confirm copyright-holder authority and third-party terms and notices, and obtain
legal review. The owner can approve reviewed wording, request revisions, or
decline or defer while public Windows packaging stays on hold. The proposal
grants no permission. [Decision 0026](../decisions/0026-gpl-3-licence.md) and
the [GPL-3.0-only licence](../../LICENSE) remain in force.

## E. Install, retain data and exercise the vault (F9-02 to F9-05)

1. From the clean baseline, install by copying the app from the DMG or by running
   the verified NSIS installer as a standard user. Record prompts and any
   WebView2 setup path. Launch from the installed location, verify native
   architecture and record the bundled helper path, hash, and negotiated
   identity and protocol. Require the [helper handshake](../protocol/helper-v1.md)
   without global tools. Exit and verify cleanup, then reinstall and relaunch.
2. Exercise an upgrade from an identified prior build when available. Create
   synthetic preferences and encrypted profile data, then verify restart,
   upgrade and uninstall retention against the app's documented profile behavior.
   Confirm which app files were removed and what app data and vault entry remain.
   Reinstall to confirm any retained profile can be reopened. Record a missing
   prior build or unverified retention as open.
3. On a clean dedicated profile exercise Keychain or Credential Manager
   available, locked and unavailable. Record how each state was established,
   the visible result and the exact vault entry identity in private evidence.
   Verify explicit session-only fallback and retry. A session-only import
   disappears after restart. A successful retry allows new persistent imports
   and preserves old session entries only until exit. A persistent import
   must recover after restart through the intended vault entry. A failed
   persistent import must leave no orphan reference or undecryptable record.
4. On synthetic data only, check user-scoped access controls and search for
   plaintext markers in the SQLite database, WAL and other side files,
   logs and retained profile data. Record the check method and sanitized
   result. An incorrect entry, silent fallback, unverified fault state, or
   plaintext leak blocks the installed vault result.

## F. Offline operation and local faults (F9-06, F9-07)

Disconnect the dedicated target after approved runtime setup and launch the
installed build under its production CSP. Exercise editor worker operations
and diff, terminal interaction and chart rendering. Check visible output and
confirm cleanup after exit. Repeat with a non-ASCII install or profile path
as supported by the format. In isolated copies separately exercise a missing
helper, wrong helper, helper crash and stalled startup. Record the expected
bounded failure, observed user-visible state, and exit and recovery behavior.
Require restoration of baseline before advancing. Preserve verified originals.

Compare the [native specs](../../tests/native/) for helper status, editor
worker, terminal and chart. Any `pnpm test:native` evidence comes from separate
test builds. Keep test support out of the installer and record hosted and
installed results separately.

## G. Active stream and cleanup (F9-07)

Use the expressly approved endpoint and synthetic credentials only. Check
endpoint identity and allowlist coverage before contact. Record a baseline of
owned processes and listeners. Establish a stream and observe a live event
through the installed application, then quit with the stream active. Verify
the stream ends, the helper, its children and their listeners return to
baseline, and the endpoint observes disconnect. Missing live events or cleanup
evidence keeps the case open.

On failure or cancellation, preserve original inputs and the first failure
with its exit status in private evidence. Stop only owned work, close sessions,
detach owned mounts, restore the approved clean baseline and verify process
and listener counts. Use disposable profiles for cleanup. Record incomplete
cleanup and stop before another case.

## H. macOS View menu and closeout (F9-10)

Observe the existing View menu's theme and density controls with the pointer,
keyboard traversal, Escape and focus return. Use light and dark at 1280×800,
1024×700 and 720×480. Record discoverability, shortcut conflicts and state
synchronization costs of a possible native menu mirror, including what happens
when the app changes the setting. The menu observation supports a proposal
only under [decision 0009](../decisions/0009-desktop-shell-layout.md).

Tie final evidence to the same revision, hosted Foundation, Security, Native
and package results, independent review on the exact pair, and
`pnpm verify --all` for milestone qualification. Apply the
[quality standards](../quality.md#7-cluster-and-release-qualification) and
reconcile the resulting support, setup and recovery documentation with the
verified matrix. Leave failed and unexecuted cases open on #24.

## Evidence record for each case

| Field                | What to record                                                       |
| -------------------- | -------------------------------------------------------------------- |
| Target and case      | Matrix cell, B–H and F9 row, date, actual OS/build, CPU, display     |
| WebView              | WebKit CFBundleVersion or WebView2 runtime version and setup path    |
| Source and package   | SHA, version, run ID/attempt, target, artifact ID, installer SHA-256 |
| Payload identity     | Extracted and installed helper hashes, architecture, provenance      |
| Procedure and result | Preconditions, steps, expected and observed behavior, exit status    |
| Cleanup and evidence | Before/after counts, retained data, state and sanitized evidence URL |
| Open items           | Failed or unexecuted case, reason and required approval or resource  |

Record one result per case per applicable cell. Keep raw logs, paths,
identifiers, credentials and unredacted captures private. Publish only
sanitized results and evidence links. Provisioning only some targets leaves
the missing cells open, with no qualification inferred from hosted builds.
