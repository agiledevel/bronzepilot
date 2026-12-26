# Contributing

Read [AGENTS.md](AGENTS.md) for the working rules and the [quality standards](docs/quality.md) for the required checks. The [implementation plan](docs/implementation-plan.md) shows what is open.

## Set up

Install the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system, Rust through `rustup`, and the Go version named in `helper/go.mod`. Rust picks its pinned version by itself. A host Node 22 or newer then provides the rest:

```sh
git clone https://github.com/agiledevel/bronzepilot.git
cd bronzepilot
node scripts/dev-toolchain.ts    # downloads the pinned Node, pnpm and protoc into .tools/
export PATH="$PWD/.tools/node/bin:$PWD/.tools/protoc/bin:$PWD/.tools/bin:$PATH"
pnpm install --frozen-lockfile   # also installs the Git hooks
pnpm desktop:dev
```

The bootstrap verifies every download and installs nothing system-wide. It supports Linux x86_64 and macOS; on Windows, install the versions listed in [`scripts/lib/dev-toolchain.ts`](scripts/lib/dev-toolchain.ts) by hand.

`pnpm dev` starts the interface alone at `http://127.0.0.1:1420`, without native functions.

## Check a change

```sh
pnpm verify                      # checks affected by your changes, in parallel
pnpm verify --all                # every local check
pnpm verify --only quick,docs    # quick, docs, browser, go, rust, supply, native, package
```

It prints one line per check, the first failure and the path of the full log. Browser tests need `pnpm exec playwright install chromium` once, and the `supply` group needs `cargo-audit`. `pnpm test:native` replaces the release executable with a test build, so run `pnpm desktop:build` before you use it again.

Live cluster tests are separate. They run only against the [approved disposable cluster](docs/verification/fixtures/talos-c4-disposable.md), following its [runbook](docs/verification/fixtures/runbook.md).

## Submit it

Use Angular commit messages, such as `feat(clusters): add connection validation`. Keep tests and documentation in the same change as the behavior, and fill in the pull request template. [CI and releases](docs/ci-release.md) explains the hosted checks and how packages are built.

## Licence of contributions

Bronzepilot is licensed under [GPL-3.0-only](LICENSE), and so is every contribution to it. Submit only work that you are allowed to license this way. A new shipped dependency needs a licence that is [compatible with it](docs/decisions/0026-gpl-3-licence.md).
