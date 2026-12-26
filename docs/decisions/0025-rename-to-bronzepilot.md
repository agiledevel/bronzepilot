# 0025: Rename the project to Bronzepilot

Date: 2026-12-26. Status: accepted by the owner.

## Context

Another public tool for Talos operators is called [talos-pilot](https://github.com/Handfish/talos-pilot), and Talos is reported to be a trademark of Sidero Labs ([review](../user-needs.md#7-name)). No release exists, so nobody has data, packages or links to migrate.

## Decision

The project is called **Bronzepilot**, one word with one capital. In the Greek myth Talos was a giant made of bronze. The name was chosen because it is easy to say on the phone and its domains were free.

- The code lives in a new repository, `agiledevel/bronzepilot`, with the complete Git history. `agiledevel/talos-pilot` is archived, not deleted, because its pull requests and runs are the evidence that the verification records link to.
- The bundle identifier is `dev.bronzepilot.desktop`, the vault service is `dev.bronzepilot.encryption-key`, and the Protobuf package is `bronzepilot.helper.v1`. The binary, helper, packages, database, environment variables and scratch directory follow the same name.
- The icon shows a bronze Greek helmet with pilot goggles. Its [vector source](../../assets/app-icon.svg) is in the repository.

## What keeps the old name

- Verification records and earlier decisions, because they describe what was true then.
- The recorded fixture `talos-pilot-c4-20261009` and its `talos-pilot-list-probe` namespace. The [allowlist](../verification/fixtures/talos-c4-disposable.md) permits exactly these names. TP02 replaces the fixture and its names together, once the owner has approved the [renamed fixture](../verification/fixtures/talos-c4-disposable.md#renamed-fixture).

## Consequences

A development build made before the rename keeps its settings and vault key under the old identifier. The new build does not read them; import the credentials again.

The bundle identifier uses `bronzepilot.dev`. The owner reported on 2026-12-26 that the domains are registered. A trademark search has not been done and must be finished before the first public package.

## Verification

`pnpm verify --all` passed on Linux with the new names: 28 of 28 checks, including the native suite, the production build and the production exclusion check. On GitHub the helper, Rust and package lanes run on Linux, macOS and Windows; the checks of [pull request 1](https://github.com/agiledevel/bronzepilot/pull/1) are the record for each system. The package payload tests run only on Linux. No installer with the new name has been installed yet; TP06 and TP10 do that.
