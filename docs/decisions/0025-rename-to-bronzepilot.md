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
- The recorded fixture `talos-pilot-c4-20261009` and its `talos-pilot-list-probe` namespace. The [allowlist](../verification/fixtures/talos-c4-disposable.md) permits exactly these names. TP02 replaces the fixture and its names together.

## Consequences

A development build made before the rename keeps its settings and vault key under the old identifier. The new build does not read them; import the credentials again.

The bundle identifier assumes that the owner controls `bronzepilot.dev`. A trademark search has not been done and must be finished before the first public package.

## Verification

`pnpm verify --all`, the production exclusion check and the package payload tests run with the new names on every platform.
