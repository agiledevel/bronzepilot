<div align="center">
  <img src="assets/app-icon.png" alt="Talos Pilot compass and cluster icon" width="128" height="128" />
  <h1>Talos Pilot</h1>
  <p>A local desktop cockpit for Talos Linux and Kubernetes.</p>

<a href="https://github.com/agiledevel/talos-pilot/blob/main/package.json"><img src="https://img.shields.io/github/package-json/v/agiledevel/talos-pilot?label=version" alt="Project version" /></a>
<a href="https://github.com/agiledevel/talos-pilot/actions/workflows/check.yml"><img src="https://github.com/agiledevel/talos-pilot/actions/workflows/check.yml/badge.svg?branch=main" alt="Foundation QA status" /></a>
<a href="https://github.com/agiledevel/talos-pilot/actions/workflows/security.yml"><img src="https://github.com/agiledevel/talos-pilot/actions/workflows/security.yml/badge.svg?branch=main" alt="Security scan status" /></a>
<a href="https://github.com/agiledevel/talos-pilot/actions/workflows/release.yml"><img src="https://github.com/agiledevel/talos-pilot/actions/workflows/release.yml/badge.svg" alt="Release pipeline status" /></a>
</div>

Talos Pilot is being built to bring cluster infrastructure and Kubernetes workloads into one desktop application. The planned v1 covers creating clusters on machines in Talos maintenance mode, inspecting nodes and workloads, managing resources and Helm releases, performing guided upgrades, and backing up and recovering clusters.

**Current stage: milestone 1, foundation. It is not complete, and no build is ready for production use.**

- **Works on Linux in development builds:** the desktop shell, typed IPC, the supervised Go helper, encrypted credential storage and import, bounded Talos reads and event streams, a live Kubernetes Pod list, and the editor, terminal and chart components.
- **Still open:** stalled Talos streams on a live node, Kubernetes 1.35 and 1.37, installed Linux packages on clean machines, performance budgets, and the owner review.
- **Not tested:** installed packages on macOS and Windows. The project has no such machines yet.

The [implementation plan](docs/implementation-plan.md) lists the remaining work in order. The [milestone 1 evidence](docs/verification/milestone-1.md) records what ran and what did not. [Milestone 2](docs/milestone-2.md) adds connections and read views.

## What Talos Pilot is building

- **Talos lifecycle:** maintenance onboarding, upstream configuration generation and validation, bootstrap, node management, upgrades, diagnostics, backup, and recovery.
- **Kubernetes management:** workloads, networking, storage, access policies, custom resources, logs, container terminals, port forwarding, metrics, and Helm.
- **Guided operations:** explicit target review, preflight checks, progress, per-target results, and interruption/recovery handling.
- **Local credentials:** backend-owned API clients and encrypted storage, direct access over your LAN or existing VPN, and no hosted control service.

These are product commitments under development. Their acceptance criteria and milestone order are in the [design](docs/design.md) and [quality standards](docs/quality.md).

## Architecture

| Layer               | Technology and responsibility                                                                                                              |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| Desktop and backend | Tauri 2, Rust, Tokio; native application services and ordinary Kubernetes access                                                           |
| Interface           | Svelte 5, strict TypeScript, Skeleton with Bits UI, Tailwind CSS; bounded application projections through typed IPC                        |
| Talos and Helm      | A bundled Go helper using official upstream APIs and SDKs, introduced during foundation work                                               |
| Development         | Vite 8, pnpm, Oxlint with type diagnostics, Oxfmt, svelte-check                                                                            |
| Verification        | Renderer tests, browser accessibility flows, native/platform checks, and disposable cluster fixtures as their capabilities are implemented |

The renderer does not own cluster credentials or connect directly to cluster APIs. The [dependency research](docs/dependencies.md) records exact versions and primary sources; package and Cargo lockfiles are committed.

## Run from source

Install **Node 26.13.1**, **pnpm 12.15.0**, **Rust 1.100.1**, **Go 1.27.5**, and the [Tauri native prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS. Node and Rust are pinned in `.node-version` and `rust-toolchain.toml`; Go is pinned by `helper/go.mod`. The checked-in [toolchain bootstrap](scripts/dev-toolchain.ts) downloads Node, pnpm, and protoc into the gitignored `.tools/` directory, verifies every archive against its published SHA-256, and checks the pinned Go, Rust, and `talosctl` versions without installing anything system-wide.

```sh
git clone https://github.com/agiledevel/talos-pilot.git
cd talos-pilot
node scripts/dev-toolchain.ts    # host Node 22 or newer; provisions .tools/
export PATH="$PWD/.tools/node/bin:$PWD/.tools/protoc/bin:$PWD/.tools/bin:$PATH"
pnpm install --frozen-lockfile
pnpm desktop:dev
```

After the first bootstrap, `pnpm toolchain:bootstrap` re-verifies the same pins. Linux x86_64, macOS arm64, and macOS x64 are supported; on Windows, install the pinned versions by hand and put `protoc` 37.1 on `PATH`. `pnpm install` also sets up the Git hooks.

Use `pnpm dev` for the browser shell at `http://127.0.0.1:1420`. Appearance preferences last for the current session. Native builds target Linux x86_64, macOS 13.3 or later (Apple Silicon and Intel, per [0010](docs/decisions/0010-macos-minimum-webview.md)), and Windows x86_64; configured CI targets are distinct from verified operating-system compatibility.

## Quality checks

```sh
pnpm verify                        # checks affected by your changes, in parallel
pnpm verify --all                  # every local check, including native tests and the release build
pnpm verify --only quick,docs      # chosen groups: quick, docs, browser, go, rust, supply, native, package
```

`pnpm verify` prints one line per check, the first failure and the path of the full log. Git hooks run the fast part before each commit and push. The [quality standards](docs/quality.md#3-required-command-contracts) list each single command. Browser tests need `pnpm exec playwright install chromium` once; the `supply` group needs `cargo-audit`.

The live fixture harnesses are never part of `pnpm verify`. They run only against the [allowlisted disposable cluster](docs/verification/fixtures/talos-c4-disposable.md), following the [runbook](docs/verification/fixtures/runbook.md).

[GitHub Actions](.github/workflows/check.yml) runs the same checks on Linux, macOS and Windows, with parallel lanes for the Go helper, Rust and packaging ([0022](docs/decisions/0022-parallel-ci-lanes-and-local-verification.md)). [Security scans](.github/workflows/security.yml) run CodeQL and Trivy and fail on any finding. The [native tests](.github/workflows/native.yml) run weekly, on demand and before a release. [CI and release setup](docs/ci-release.md) explains triggers, evidence reuse and recovery. The badges above show live results; they do not claim that every planned feature is qualified.

`pnpm test:native` and `pnpm desktop:build` write the same release executable. Run `pnpm desktop:build` again before `pnpm production:check`; `pnpm verify` already keeps that order.

## Preview releases

The [release workflow](.github/workflows/release.yml) starts when a version tag is pushed or when an existing tag is selected through **Actions → Release preview → Run workflow**. It validates matching npm/Tauri/Cargo versions and main-branch ancestry, runs QA, the native workflow, and the CodeQL/Trivy security scans on the exact commit, builds packages for all four desktop targets through the shared [`build-assets.yml`](.github/workflows/build-assets.yml) recipe, generates Angular-commit release notes, and creates a **draft prerelease** with SHA-256 asset hashes and per-target provenance. The tag-free [package qualification workflow](.github/workflows/qualification.yml) calls the same recipe for one immutable commit without creating a tag or release; it has read-only permissions and cannot publish. A hosted build is not installed-runtime evidence.

Linux assets are AppImage, DEB, and RPM; macOS assets are separate Apple Silicon and Intel DMGs; Windows uses an NSIS installer. Current previews are development packages without production signing/notarization. Full production releases require the complete release qualification in [quality.md](docs/quality.md).

Read [CI and release setup](docs/ci-release.md) for repository settings, release commands, and failure recovery. The [changelog](CHANGELOG.md) is generated with the committed `cliff.toml` configuration.

## Contributing

Follow [AGENTS.md](AGENTS.md), the [quality standards](docs/quality.md), and the relevant guides under [.agents](.agents). Use Angular semantic commits, such as `feat(clusters): add connection validation` or `fix(talos): preserve target identity`. Keep architecture decisions, tests, and documentation together with the behavior they explain.
