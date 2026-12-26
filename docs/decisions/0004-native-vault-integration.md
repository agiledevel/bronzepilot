# Decision 0004: Native credential vault providers

Date: 2026-10-08

## Context

C3.1 introduced an authenticated SQLite envelope with an injected master key.
C3.2 needs a real key provider for database restart and a deliberate
session-only path when native vault access is unavailable. The renderer must
not receive the key, and a vault failure must not trigger plaintext fallback.

## Decision

Use `keyring` 3.6.3 with default features disabled and explicit target feature
sets: Linux Secret Service (`sync-secret-service`, `crypto-rust`), macOS
Keychain (`apple-native`), and Windows Credential Manager (`windows-native`).
The library uses its OS providers only when explicitly enabled and otherwise
falls back to its mock provider, so the feature selection is security
significant. Linux links to system `libdbus-1`; OpenSSL and the crate's
vendored feature are excluded.

Store one 32-byte random master key as a base64-encoded UTF-8 password in the
native vault. Some Secret Service implementations, including KDE Wallet, only
support UTF-8 values through this interface; base64 preserves the key bytes.
The encoded string is zeroized after provider calls. Decoded key bytes are
placed directly into a zeroizing `SecretBox` and exposed only to the AEAD and
vault adapters.

`PlatformVault` maps provider failures to static error categories. It never
logs or returns provider diagnostics, and it does not select session-only
operation. That choice is represented by constructing `SessionOnlyStore`,
which retains at most 256 values and 64 MiB of payload only in zeroizing
process memory and has no database handle. A caller that requires persistence
must stop on a vault failure and ask for the explicit session-only choice in
the later UI packet. The app does not access the vault at startup; the first
import or explicit retry triggers key creation under an immediate SQLite
transaction, so app instances sharing a database serialize their vault access.
When the vault becomes available while session values remain, the backend
keeps those values in memory, persists future imports, and reports the combined
state until shutdown.

## Alternatives considered

- `keyring` 4.2's new ecosystem recommends `keyring-core` plus separate store
  crates for applications that select providers. That is the forward API, but
  3.6.3 offers a stable single API across all three chosen native stores and
  lets this foundation packet qualify the actual Linux provider with a small
  dependency surface. Revisit before a major keyring API upgrade.
- `keyring` 3.6.3 default features: rejected because it can choose a mock store
  when a target provider is not selected.
- Linux keyutils: rejected as the primary store because its lifecycle is
  kernel-session scoped rather than a desktop user's persistent Secret Service
  collection.
- Application-managed key files or environment variables: rejected because
  they weaken the OS-vault boundary and complicate explicit locked/unavailable
  recovery.

## Consequences

- Linux runtime requires an active Secret Service and system `libdbus-1`; locked
  or unavailable vaults fail closed and leave session-only selection to the
  caller.
- macOS and Windows providers compile only for their target OS. Their actual
  vault behavior remains a C8 platform check.
- The Linux integration test creates a uniquely named synthetic credential,
  encrypts a temporary database value, reopens both, proves decryption, and
  removes the synthetic vault credential.
- The in-memory session store is not backed by SQLite and its retained values
  disappear when the owner drops it or the process exits.

## Verification

On openSUSE Tumbleweed Linux x86_64, dependency compilation and tests pass.
The ignored native integration test was explicitly run against the active KDE
Secret Service endpoint: it created the synthetic vault key, persisted and
reopened the SQLite envelope, decrypted with the retrieved key, and deleted the
synthetic vault entry. macOS Keychain and Windows Credential Manager have not
been run in this environment.

Primary references:

- [keyring 3.6.3 platform feature and fallback behavior](https://docs.rs/keyring/3.6.3/keyring/)
- [keyring 3.6.3 feature list](https://docs.rs/crate/keyring/3.6.3/features)
- [KDE Wallet UTF-8 Secret Service limitation](https://docs.rs/keyring/3.6.3/keyring/#caveats)
- [base64 0.22.1](https://docs.rs/base64/0.22.1/base64/)
- [zeroize 1.9.1](https://docs.rs/zeroize/1.9.1/zeroize/)

## TP14 amendment on 2026-12-26

Use the approved split Keyring API. `keyring-core` 1.1.1 uses an explicit
store per access, with `dbus-secret-service-keyring-store` 1.1.0 on Linux,
`apple-native-keyring-store` 1.0.3 on macOS, and
`windows-native-keyring-store` 1.1.0 on Windows. The Keychain uses its login
domain and the Windows store uses the legacy `account.service` target.

Linux searches for the exact target across collections before resolving the
default alias. The Linux-only `dbus-secret-service` 4.2.1 dependency uses the
same system D-Bus and Rust crypto path. It exposes the actual collection path
and collection-scoped search that the split store keeps private. The adapter
checks the exact parent of each returned item and unlocks only the selected
item. A missing alias, ambiguous result, or incomplete lookup fails closed.
The split store provides readback after an initial miss. Before creation, the
D-Bus adapter checks the current alias and repeats the exact and legacy
searches. It creates with replacement disabled, then checks the alias again
and requires exactly one exact match whose object path is the returned path.
A failed confirmation can leave the created item present. Retry starts again
with lookup. The D-Bus service has no transaction combining these calls.
A late legacy insertion can escape the pre-create search. An alias change
between checks, or a secret change at the same item path, can also escape
confirmation. The exact-path check establishes identity at the time of the
recheck. Cross-client uniqueness and atomicity remain outside that guarantee.

With existing ciphertext, persistent import and retry load the vault key
read-only and authenticate one stored envelope inside the immediate database
transaction. The authentication read uses the stored profile, reference,
and value kind. A wrong or missing key or a corrupt selected envelope blocks
persistence. The key check authenticates only the selected envelope. Every
other envelope is authenticated when read. The caller can still choose
session-only storage. Previously retained session values stay in memory if a
retry fails.

Synthetic checks cover platform identity, lookup order, the alias transport,
ambiguity, and failed retry with existing ciphertext. Native restart, upgrade,
and failure qualification remain open on all three platforms. The
[qualification procedure](../verification/tp14-vaults.md) records the separate
restart contract and machine authorization required for those checks.

- [Owner decision](https://github.com/agiledevel/bronzepilot/issues/23#issuecomment-8101657045)
- [Non-replacing creation and existing-record authentication approval](https://github.com/agiledevel/bronzepilot/issues/23#issuecomment-8103096825)
- [Secret Service object paths and collection search](https://specifications.freedesktop.org/secret-service/latest-single/)
