# Dependencies

The pins of record are the manifests and lockfiles, not this page: [package.json](../package.json), [pnpm-lock.yaml](../pnpm-lock.yaml), [Cargo.toml](../src-tauri/Cargo.toml), [Cargo.lock](../src-tauri/Cargo.lock), [go.mod](../helper/go.mod), `.node-version`, `rust-toolchain.toml` and the [toolchain bootstrap](../scripts/dev-toolchain.ts). The [generated inventory](verification/dependency-inventory.json) lists every resolved package with its licence. This page records why a dependency was chosen, what constrains its version, and what is deliberately held back. Earlier research is in the [history of this file](https://github.com/agiledevel/talos-pilot/blob/258364bf2f9bd3937881317e99b58b58b1c5a94c/docs/dependencies.md).

## Update policy

- Take versions from primary sources: npm and crates.io metadata, the Rust channel manifest, the Node and Go release indexes, and upstream release pages. Never from memory or a search snippet.
- Pin direct dependencies exactly and commit lockfiles. Prefer a release that is at least a few days old unless it fixes an advisory.
- Delete `node_modules` and reinstall from the lockfile before checking. Then regenerate with `pnpm contracts:generate`, `pnpm inventory:generate` and `pnpm notices:generate`, and run `pnpm verify --all`.
- A pin that appears in several files moves in all of them together. The contract gate, the bootstrap and CI fail on a mismatch.
- Record an advisory's applicability instead of silencing it. Exceptions follow [CI and release](ci-release.md#security-scans-codeql-and-trivy).

## Refresh of 2026-12-26

Every direct npm, Rust and Go dependency, the toolchains and the CI actions moved to the current stable release, except the holds below. Before the refresh `main` could not build, because the exception of [decision 0021](decisions/0021-temporary-build-advisory-applicability.md) had expired, and the scanners reported 21 npm and 5 Trivy findings. Afterwards npm, Rust, Go and Trivy reported no vulnerability. TP14 retired the three `unmaintained` records in [decision 0017](decisions/0017-keyring-zbus-advisory-applicability.md) after their crates left the lockfile and desktop graphs.

| Held                                   | Version       | Reason and next step                                                                                                                                                                                                   |
| -------------------------------------- | ------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Talos module, `talosctl`, image        | 1.14.2        | Module, CLI, image and manifest move together in one fixture session ([TP02](implementation-plan.md#tp02--refresh-talos-and-the-fixture)). The first release stays on 1.14 (owner, 2026-12-26); review 1.15 after TP09 |
| Kubernetes schema feature              | `v1_36`       | The design's development baseline. Review 1.38 after TP09 (owner, 2026-12-26)                                                                                                                                          |
| TypeScript compiler API (`typescript`) | 6.0.3         | `svelte-check` loads this API; checking itself uses TypeScript 7                                                                                                                                                       |
| serde-saphyr                           | 3.1.0         | 3.2.0 was one day old at the refresh                                                                                                                                                                                   |
| xterm.js, uPlot                        | 6.0.0, 1.6.32 | Current releases                                                                                                                                                                                                       |

What the refresh changed beyond versions:

- Tauri 2.13 moved its Linux stack to glib 0.22 and gtk 0.19. Both advisories of [decision 0006](decisions/0006-gtk3-advisory-applicability.md) left the graph, and their records and Trivy exception were removed.
- `@sveltejs/vite-plugin-svelte` 7.4 no longer uses deepmerge, so decision 0021's scanner and build guard were removed.
- TypeScript 7.1 reads `.svelte` imports through `@sveltejs/ts-content-mapper`, configured only for `svelte-check`. Oxlint cannot run mappers and uses the module declaration in `src/svelte-modules.d.ts`. With TypeScript 7, `svelte-check` also deletes Svelte's own `*.svelte` declaration from `node_modules`, so lint gave different results before and after its first run. `patches/svelte@5.63.0.patch` removes that declaration at install time. Recreate it with `pnpm patch` for each Svelte update; it changes types only, not shipped code.
- `serde-saphyr` 3 captures comments only behind a feature that stays off. The document size limit still covers comments.
- WebdriverIO 10 needs `@wdio/spec-reporter` as a direct dependency.
- `lefthook` was added for the Git hooks. Its install script stays blocked; the `prepare` script installs the hooks.

## TP02 fixture patch refresh

The Go machinery module, CLI and C4 image use [Talos v1.14.9](https://github.com/siderolabs/talos/releases/tag/v1.14.9). The checked fixture uses Kubernetes v1.36.8 with the existing `v1_36` schema feature. Go's module tooling regenerated the two machinery checksum entries.

The bootstrap enforces the published per-asset lengths of 119,439,522 bytes on Linux amd64, 121,312,928 on macOS amd64, and 114,581,874 on macOS arm64. Downloads stream to temporary files with the existing timeout, SHA-256 and client version checks before installation. The published asset names include the `talosctl-` prefix.

The [Talos advisories](https://github.com/siderolabs/talos/security/advisories) GHSA-3w6x-qqr2-7jqq and GHSA-p7p9-8vf7-3xmj require the planned Talos 1.15 review after TP09. The release stays on 1.14 under the approved scope.

## TP04a candidate Kubernetes fixture pins

The offline fixtures record kind v0.33.0 and three digest-pinned Kubernetes
node image candidates. Acquisition, verification of downloaded bytes, and
use require the later live qualification. [Candidate pins](verification/fixtures/kind-kubernetes.md#candidate-pins)

## Constraints

- **Svelte build chain.** vite-plugin-svelte 7 needs Vite 8. Skeleton 5 needs Tailwind CSS 4, which needs WebKit 16.4, so the macOS minimum is 13.3 ([0010](decisions/0010-macos-minimum-webview.md)). Bits UI needs `@internationalized/date`.
- **Type checking.** Oxlint needs a matching `oxlint-tsgolint`. `svelte-check` runs with `--tsgo`, which needs TypeScript 7 installed as `@typescript/native` next to the version 6 API.
- **npm overrides** in [pnpm-workspace.yaml](../pnpm-workspace.yaml) raise transitive packages past open advisories. `dompurify` reaches the application through Monaco; the others belong to the WebdriverIO test chain ([0002](decisions/0002-wdio-transitive-advisory-remediation.md)). Drop an override once `pnpm audit:npm` passes without it.
- **Install scripts.** Only `esbuild` may run one.
- **Rust TLS.** `ring` is the only Rustls provider in the binary ([0012](decisions/0012-kubernetes-client-session-boundary.md)). `rcgen` and `tokio-rustls` serve tests and `pnpm production:check` asserts that `rcgen` is absent from the default graph.
- **Go.** The helper uses `github.com/siderolabs/talos/pkg/machinery`, the COSI runtime and gRPC through the official Talos client only.
- **Test-only tools.** `cargo-audit`, `govulncheck`, Trivy, ShellCheck, actionlint and the CodeQL action are pinned by version and digest in the workflows and scripts. None is linked into the application.

## Library decisions

- **Tokio** owns helper process I/O, deadlines and reaping. The supervisor uses `kill_on_drop`, `kill` and `wait` and awaits the child's exit on every cleanup path.
- **kube and k8s-openapi** form the Rust Kubernetes adapter. Exactly one schema feature is enabled. kube's `runtime` feature supplies list/watch recovery. `tower`, `http-body` and `bytes` build the streaming boundary: a 15-second limit until response headers and a 2 MiB limit per watch event, with no idle timeout on an established body ([0012](decisions/0012-kubernetes-client-session-boundary.md), [0015](decisions/0015-kubernetes-watch-delivery.md)).
- **rusqlite** compiles its bundled SQLite. SQLCipher, OpenSSL, extension loading and system SQLite stay out of the feature set. `chacha20poly1305`, `getrandom` and `secrecy` implement the [storage envelope](decisions/0003-storage-schema-and-envelope.md).
- **Keyring's split API** uses `keyring-core` and an explicit native store with defaults disabled ([0004](decisions/0004-native-vault-integration.md)). Linux uses the Secret Service store for readback and the direct `dbus-secret-service` pin for legacy collection lookup and non-replacing creation. Both use system `libdbus-1` and Rust crypto. Vault keys are base64 encoded for UTF-8-only stores and the encoded copy is zeroized.
- **tauri-plugin-dialog** opens the native picker from Rust; no renderer capability is granted. **serde-saphyr** parses kubeconfig with explicit budgets, rejects unsupported tags and has no include feature ([0005](decisions/0005-native-kubeconfig-import.md)).
- **sha2** is a Rust development dependency that verifies the fixture's CA fingerprint before any request.
- **@tauri-apps/api** supplies `invoke` and `isTauri` only.
- **Monaco Editor and yaml** form the offline editor with an owned worker, because `monaco-yaml` still used a removed Monaco API and did not stop its workers ([0019](decisions/0019-offline-yaml-editor-worker.md)). No remote schema is fetched.
- **xterm.js and its fit addon** render the terminal. Both come from one upstream commit and declare no peer range, so they move together. `allowProposedApi` and the link, clipboard, WebGL and image addons stay off. Output is limited to 1,048,576 bytes and 10,000 lines, the emulator to 200 columns and 1,000 scrollback rows, and replay to one 32 KiB write at a time with a 5-second stall limit.
- **uPlot** renders charts with at most 8 series of 2,000 samples. It evaluates `Intl.NumberFormat(navigator.language)` on import, which fails under WebKitGTK's POSIX locale `C`. [chartLocale.ts](../src/features/charts/chartLocale.ts) supplies `en-US` for that import only.
- **WebdriverIO with the Tauri service** drives the native suite. The Rust plugins are registered only by the `native-test` feature and never reach a production artifact.

## Licences and inventory

Direct npm packages are MIT, except TypeScript and Playwright (Apache-2.0), the Tauri CLI and API (Apache-2.0 OR MIT) and `yaml` (ISC). `dompurify` is MPL-2.0 OR Apache-2.0. Every shipped component must be [compatible with GPL-3.0](decisions/0026-gpl-3-licence.md); a unit test compares the notice manifest with the reviewed licences. The Rust crates are mostly Apache-2.0 OR MIT.

`pnpm inventory:check` fails on any drift between the committed inventory and the lockfiles, `cargo metadata`, `pnpm licenses` and the Go module graph. It lists 507 npm packages, 560 Cargo packages and 140 Go modules, of which 35 are linked into the helper. The 105 other modules are marked `unobserved`: their licence files are never read, because reading them would make the result depend on the module cache. The npm part is the Linux view of the graph, so the check runs on Linux only.

Licence identifiers and `NOTICE` flags in the inventory are review inputs. The generated notices govern redistribution. `css-value` declares no licence and arrives only through the WebdriverIO chain, which `pnpm production:check` keeps out of shipped artifacts.

## Third-party notices and redistribution

The notices are generated, committed artifacts. The generation contract and its alternatives are [decision 0020](decisions/0020-dependency-notice-generation.md); this section records the reviewed coverage, obligations and limits that the artifacts encode.

### Artifacts, commands and installed location

| Item           | Value                                                                                                                          |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| Notices        | `legal/THIRD-PARTY-NOTICES.txt` — generated, committed, full upstream texts                                                    |
| Manifest       | `legal/third-party-manifest.json` — generated, committed, identity/digest machine record                                       |
| Curated inputs | `legal/sources/` — override texts, canonical SPDX texts and the digest registry, [documented here](../legal/sources/README.md) |
| Generate       | `pnpm notices:generate`                                                                                                        |
| Source check   | `pnpm notices:check` (read-only, live locked inputs)                                                                           |
| Package check  | `pnpm notices:check-packaged -- <payload-root>` (read-only, installed payload)                                                 |
| Packaging      | Tauri `bundle.resources`; no capability, IPC, CSP or runtime download                                                          |

`pnpm notices:check` is part of `beforeBuildCommand` in `src-tauri/tauri.conf.json`, so every Tauri build (including the release overlay) checks the committed artifacts _before_ compiling, and a build that would regenerate them cannot hide a stale file. The `shared` CI job runs the same check, next to `pnpm inventory:check`.

The resources are mapped into the bundle under `legal/`. In the measured Linux DEB (`Bronzepilot_0.1.0_amd64.deb`) they install to **`/usr/lib/Bronzepilot/legal/`** as `THIRD-PARTY-NOTICES.txt` and `third-party-manifest.json`, now joined by `LICENSE`, next to the bundled helper in `/usr/lib/Bronzepilot/binaries/`; the executable is `/usr/bin/bronzepilot`. Recipients read the files with ordinary tools and no network access; the application does not open them, so no filesystem capability is granted. The release workflow extracts the built DEB in a temporary directory and runs `pnpm notices:check-packaged` against that directory before upload. The [F8 verification record](verification/f8-notices-security.md) holds the package digest, the payload digests and the negative tamper/missing/unexpected cases; the RPM and AppImage payloads, and every installed-package runtime row, are [TP06 and TP07](implementation-plan.md#tp06--installed-packages-on-linux).

### Coverage and target strategy

The notices use a **reproducible all-target superset from pinned sources**, not the Linux inventory:

| Ecosystem | Selection rule                                                                                        | Count        | Redistributed by                   |
| --------- | ----------------------------------------------------------------------------------------------------- | ------------ | ---------------------------------- |
| npm       | production dependency graph (`pnpm licenses list --prod`)                                             | 101 packages | frontend JS/CSS assets and workers |
| Cargo     | union of the normal and build closures for Linux x86_64, macOS x86_64/arm64 and Windows x86_64        | 490 crates   | native executable                  |
| Go        | modules providing packages to the helper on linux/amd64, darwin/amd64, darwin/arm64 and windows/amd64 | 35 modules   | bundled helper binary              |

Per-target membership is recorded for every Cargo crate in the manifest, so the superset cannot be mistaken for a Linux claim. The npm production graph is the same on every target: the collector asserts that no production-reachable npm package declares an `os`, `cpu` or `libc` restriction, and fails if one appears. The platform-specific npm packages in the committed inventory (`@typescript/typescript-linux-x64`, `lightningcss-linux-x64-gnu` and their peers) are all build/test-only and therefore absent from the notice graph. Go graph-only modules (105 of the 140) stay `unobserved` and are not redistributed; the helper's linked set is derived per target with `go list -deps`, so a future build-tag change cannot silently add a module.

Tailwind CSS is a production dependency entry and remains in the notices as part of the conservative superset even though only its compiler output is bundled.

### Reviewed obligations

- **Alternatives.** `MIT OR Apache-2.0` style expressions select one alternative where the projects are equivalent; `dompurify` (`MPL-2.0 OR Apache-2.0`) records MPL-2.0, `tauri-plugin` and `libappindicator-sys` (`Apache-2.0 OR MIT`) record Apache-2.0, while the Objective-C binding trio (`Zlib OR Apache-2.0 OR MIT`) records MIT. Where both texts are shipped anyway, the manifest still names the selection, so a later reader knows which grant is relied on.
- **`AND` expressions** need every obligation. Five crates carry one and were checked file by file: `unicode-ident` (`(MIT OR Apache-2.0) AND Unicode-3.0`, ships MIT, Apache and Unicode texts), `brotli` (`BSD-3-Clause AND MIT`, ships both), `dpi` (`Apache-2.0 AND MIT`, ships Apache and LIBM-MIT), `encoding_rs` (`(Apache-2.0 OR MIT) AND BSD-3-Clause`, ships Apache, MIT, WHATWG and a copyright file) and `ring` (`Apache-2.0 AND ISC`, ships the Apache BoringSSL text, the ISC text, a pointer file and its vendored `once_cell` subcomponent texts).
- **Subcomponent and nested notices** are collected recursively (bounded depth 4), which is how `ring`'s vendored `once_cell` licences and `monaco-editor`'s `ThirdPartyNotices.txt` (63,064 bytes, not named `NOTICE`) reach the notices. Monaco is bundled into the editor worker and chunk assets.
- **Bundled native data.** `rusqlite` 0.44.0 compiles `libsqlite3-sys` 0.41.0's bundled SQLite 3.55.0 amalgamation, which is public domain and carries no licence file. The notices reproduce SQLite's own dedication, and the generator verifies the shipped amalgamation's SHA-256 (`d16663a4…`) so the note cannot drift from the code that is compiled. Unicode data obligations arrive through the `icu_*`/`zerovec` crates' `Unicode-3.0` licence files.
- **MPL-2.0.** `selectors` 0.41.0, `cssparser` 0.38.0, `cssparser-macros` 0.7.1, `dtoa-short` 0.3.5 and `option-ext` 0.2.0 are MPL-2.0 in the native closure; `dompurify` offers Apache-2.0 as an alternative. Nine Go modules in the helper, including the Talos module, are MPL-2.0 too. No covered file is modified: each crate is used as published, and `src-tauri/Cargo.lock` pins the registry package and its checksum. Recipients receive the MPL-2.0 text, the exact name/version and the source-availability statement, so the corresponding source is obtainable for the life of the binary. `selectors` publishes no licence file, so its text is the canonical MPL-2.0 text next to the stylo repository's own statement.
- **Missing upstream texts.** 28 reachable Cargo packages and 2 production npm packages publish no licence file. Each is covered by a committed override that names the exact published commit (from `.cargo_vcs_info.json`, the package manifest or the project CHANGELOG) and is digest-checked; `legal/sources/README.md` lists them. Four groups have no upstream text anywhere (`objc2` family, `selectors`, `is-reference`, `locate-character`): for those the canonical SPDX license-list-data text is committed together with upstream's own licensing statement (or the package.json declaration), and the manifest labels the text origin. This is the narrowest compliant option available offline; it is deliberately not applied to packages that do ship texts.
- **Development-only exclusions.** `css-value@0.0.1` (no declared licence) is absent from the production graph, so it never enters the notices; the WebdriverIO chain that pulls it is excluded from production artefacts by `pnpm production:check`. TypeScript, Playwright, Vite, Oxc, Vitest, jsdom and the test harnesses are dev-dependencies and absent from the notice graph for the same reason. The application's own licence is [GPL-3.0-only](decisions/0026-gpl-3-licence.md), installed as `legal/LICENSE`.

### Bounds, determinism and failure semantics

Generation and both checks are bounded and fail closed. Declared limits: at most 2,000 components, 24 texts per component, 4 MiB per text, 32 MiB of text overall, 32 MiB for one vendored native file whose extract is verified, recursion depth 4, 4,096 directory entries per scanned directory, 300 s and 256 MiB per graph command, 48 MiB for the notices output and 8 MiB for the manifest. Only regular files inside a declared package root are read; a resolved path that escapes its root, a symlinked escape, an unreadable/oversized file, a missing text, an override digest mismatch, an override whose component left the graph, a malformed tool payload, a non-zero command, a timeout or an output over its bound are all errors that name the component and provenance.

The output is deterministic: components are ordered by ecosystem, name and version using code-unit comparison, texts by provenance path, and both files end with a newline. The header carries the digests of `pnpm-lock.yaml`, `src-tauri/Cargo.lock`, `helper/go.sum` and `legal/sources/registry.json` plus the coverage counts — never a timestamp, host name, absolute cache path, commit hash or directory-listing order. Generation writes both files only after the complete render succeeded, so a failure cannot leave a half-written artifact. Repeated generation, generation from a warm and from a cold module cache, and generation on another host produce identical bytes.

`pnpm notices:check` compares the regenerated bytes with the committed files and fails on stale, missing, unexpected or malformed output. `pnpm notices:check-packaged` compares an extracted payload directory with the committed artifacts byte for byte and reports missing, tampered and unexpected files separately.

### Limits

Only the development Linux bundle payload and the native boundary are qualified. macOS and Windows packages, all-format Linux inspection, clean guests and scans of the final artifacts are open rows of the [implementation plan](implementation-plan.md). The notices describe the dependency graph that the build resolves; they do not prove that a given installer contains every bundled file, which is why the payload check compares actual bytes.

## Desktop configuration

The main capability grants only the named application settings, credential-import, helper-status, Kubernetes credential/session, and Talos-probe commands documented in [application IPC](protocol/application-ipc.md). It grants no generic shell, filesystem, or remote-navigation access; the backend alone launches the bundled helper and reads selected credential files. The CSP permits bundled scripts and Tauri's IPC origins only. Inline **styles** remain permitted: the stylesheet itself is now a bundled static file, but Skeleton's Zag machines and Bits UI apply inline style attributes for positioning; executable inline scripts and remote assets remain blocked. The Linux native-test build rendered the Svelte shell under this CSP on 2026-10-11 ([0008](decisions/0008-svelte-skeleton-renderer.md)). The editor added no CSP directive: the editor and both workers use bundled same-origin files under the `script-src 'self'` worker fallback, and the native suite observed inline and unauthorized-origin script denial plus no remote editor request. Installed packages and other platforms are open rows of the [implementation plan](implementation-plan.md).

The [canonical project icon](../assets/app-icon.png) is rendered from a vector drawing made for this project; [assets/README.md](../assets/README.md) describes both. The pinned Tauri CLI converts the retained bitmap into PNG/ICO/ICNS assets through `pnpm icons:generate`; `pnpm icons:check` compares generated bytes. ICNS chunk ordering is canonicalized without changing image payloads, resolving the CLI nondeterminism observed at initialization. Release-only configuration enables draft-preview installer builds; the complete helper/signing/platform qualification remains foundation work. See [CI/release setup](ci-release.md).
