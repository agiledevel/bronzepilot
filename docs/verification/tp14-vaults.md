# TP14 vault qualification

TP14 updates the native vault adapters and checks key recovery before accepting
persistent imports. [Issue #23](https://github.com/agiledevel/bronzepilot/issues/23)
tracks the remaining qualification. The approved identity, lookup, and
recovery rules are in [decision 0004](../decisions/0004-native-vault-integration.md).

## Deterministic evidence

Run the locked Rust checks for the default and `native-test` features. The
vault, alias, creation, and storage contracts use in-memory providers and
synthetic SQLite records. They exercise lookup precedence, ambiguous and
failed requests, preservation of ciphertext, and explicit retry. The creation
contract records the non-replacing flag and the exact identity used for the
recheck. Target feature trees, inventory, notices, and unfiltered advisory
scans cover the dependency change. [Decision 0017](../decisions/0017-keyring-zbus-advisory-applicability.md)
records the retired advisories.

Run `pnpm verify` and `pnpm verify --all` at the committed head. On Linux the
desktop checks use an isolated 1280×800×24 Xvfb display, a private D-Bus
session and XDG directories, `umask 022`, and the existing Playwright cache.
Browser flows exercise the mock transport. The native WebDriver build uses a
synthetic vault failure and an owned synthetic Kubernetes endpoint. The build
and test results belong on the issue with the exact source and base revisions.

## Process-restart contract pending

The planned ignored `native_vault_process_restart` harness needs a separate
executable contract on #23 before implementation. The historical ignored
database-reopen probe runs in one process and provides no cross-version
restart evidence. Keep both probes out of deterministic runs.

The restart contract needs independently built phases from the recorded
Keyring 3.6.3 base and the candidate. A writer persists a synthetic kubeconfig
and handle in a disposable SQLite database, then exits. A fresh reader must
open the same vault entry, decrypt the original envelope, and resolve the
original handle offline. The reader must fail if the entry is missing or
unusable. Run the same writer-to-reader sequence with two fresh candidate
processes and a second empty disposable profile. Prove the reader cannot
pass by creating a key, using a process cache, or replacing the ciphertext.

Require a run-specific synthetic service and account that cannot equal
production identifiers. Check for collisions before any write. Every phase
must use the same synthetic identity within its run. Generate all secret
material inside the harness. Keep secrets out of arguments, environment
variables, stdout, stderr, retained evidence, and issue records. Use one
child at a time with a 60-second phase deadline and zero automatic retries.
Reap children on timeout. Clean up only the exact test-owned vault entry
and database, and verify cleanup on success and failure. If ownership or
cleanup is uncertain, stop and record the result.

## Hardware boundary

Hardware qualification requires separately authorized disposable desktop
profiles with the native store available. Current verification stops before
live store and restart runs.

| Platform   | Native store                  | Required qualification                                                             |
| ---------- | ----------------------------- | ---------------------------------------------------------------------------------- |
| Linux      | Secret Service, including KDE | Upgrade and fresh process restart, locked, denied, unavailable, retry, and cleanup |
| macOS      | Login Keychain                | Upgrade and fresh process restart, locked, denied, unavailable, retry, and cleanup |
| Windows 11 | Credential Manager            | Upgrade and fresh process restart, locked, denied, unavailable, retry, and cleanup |

For each platform start with a cold vault failure. Confirm that the shell
opens, storage reports the failure, and a user can explicitly choose
session-only storage. Restore access and retry. Confirm that new imports
persist, the earlier session values remain available only until exit, and the
original persistent handle reopens after restart. Record the OS, architecture,
build pair, provider, mode transitions, counts, outcome, and cleanup status.
Installed-package checks remain with TP10.
