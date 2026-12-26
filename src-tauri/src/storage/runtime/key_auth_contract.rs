//! Synthetic contract for authenticating a persistent key against stored rows.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use rusqlite::{Connection, OpenFlags, params};
use secrecy::{ExposeSecret, SecretBox};
use tempfile::tempdir;

use super::{CredentialBackend, CredentialStorageMode, StorageRuntime};
use crate::storage::{Database, EncryptionKey, KubeconfigMetadata, MasterKeyVault, VaultError};

const SOURCE: &[u8] = b"synthetic-auth-contract";
const RIGHT_KEY: u8 = 67;
const WRONG_KEY: u8 = 68;

type EnvelopeRow = (String, i64, Vec<u8>, Vec<u8>);

struct SyntheticVault(Mutex<u8>);

impl SyntheticVault {
    fn set_key(&self, byte: u8) {
        *self
            .0
            .lock()
            .unwrap_or_else(|_| panic!("synthetic vault must be available")) = byte;
    }
}

fn key(byte: u8) -> EncryptionKey {
    EncryptionKey::from_secret(SecretBox::new(Box::new([byte; 32])))
}

impl MasterKeyVault for SyntheticVault {
    fn load_or_create_key(&self) -> Result<EncryptionKey, VaultError> {
        self.load_key()
    }

    fn load_key(&self) -> Result<EncryptionKey, VaultError> {
        Ok(key(*self.0.lock().map_err(|_| VaultError::Unavailable)?))
    }
}

fn metadata() -> KubeconfigMetadata {
    KubeconfigMetadata {
        context_name: "synthetic-auth-context".to_owned(),
    }
}

fn source() -> SecretBox<[u8]> {
    SecretBox::new(SOURCE.to_vec().into_boxed_slice())
}

fn runtime(
    path: &Path,
    vault: Arc<SyntheticVault>,
    credentials: CredentialBackend,
) -> StorageRuntime {
    StorageRuntime {
        database: Database::open(path).unwrap_or_else(|_| panic!("synthetic database must open")),
        vault,
        credentials,
    }
}

fn seed(path: &Path) -> String {
    let vault = Arc::new(SyntheticVault(Mutex::new(RIGHT_KEY)));
    let mut runtime = runtime(
        path,
        vault,
        CredentialBackend::Persistent {
            key: key(RIGHT_KEY),
            retained_session: None,
        },
    );
    runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("synthetic row must persist"))
        .handle
}

fn snapshot(path: &Path) -> Vec<EnvelopeRow> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|_| panic!("synthetic database must open read-only"));
    let mut query = connection.prepare("SELECT reference_id, envelope_version, nonce, ciphertext FROM encrypted_values ORDER BY reference_id")
        .unwrap_or_else(|_| panic!("synthetic query must prepare"));
    let rows = query
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap_or_else(|_| panic!("synthetic query must run"));
    rows.collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|_| panic!("synthetic rows must be readable"))
}

fn overwrite_ciphertexts(path: &Path) {
    let connection =
        Connection::open(path).unwrap_or_else(|_| panic!("synthetic database must open"));
    connection
        .execute(
            "UPDATE encrypted_values SET ciphertext = zeroblob(length(ciphertext))",
            [],
        )
        .unwrap_or_else(|_| panic!("synthetic corruption must succeed"));
}

fn restore_ciphertexts(path: &Path, rows: &[EnvelopeRow]) {
    let mut connection =
        Connection::open(path).unwrap_or_else(|_| panic!("synthetic database must open"));
    let tx = connection
        .transaction()
        .unwrap_or_else(|_| panic!("synthetic transaction must open"));
    for (reference, version, nonce, ciphertext) in rows {
        assert_eq!(tx.execute("UPDATE encrypted_values SET envelope_version = ?1, nonce = ?2, ciphertext = ?3 WHERE reference_id = ?4", params![version, nonce, ciphertext, reference])
            .unwrap_or_else(|_| panic!("synthetic row must restore")), 1);
    }
    tx.commit()
        .unwrap_or_else(|_| panic!("synthetic transaction must commit"));
}

#[test]
fn wrong_well_formed_key_blocks_initial_persistence_and_session_recovers() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("auth.sqlite");
    let persistent = seed(&path);
    let before = snapshot(&path);
    assert!(!before.is_empty());
    let vault = Arc::new(SyntheticVault(Mutex::new(WRONG_KEY)));
    let mut runtime = runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultNotChecked,
    );

    assert!(runtime.store_kubeconfig(&metadata(), source()).is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::VaultUnavailable
    );
    assert!(snapshot(&path) == before);
    runtime
        .use_session_only()
        .unwrap_or_else(|_| panic!("session-only recovery must be available"));
    let session = runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("session import must succeed"));
    assert_eq!(session.storage_mode, CredentialStorageMode::SessionOnly);
    assert!(runtime.retry_persistent().is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::SessionOnly
    );
    assert!(snapshot(&path) == before);
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session must remain accessible"))
            .source
            .expose_secret(),
        SOURCE
    );

    vault.set_key(RIGHT_KEY);
    runtime
        .retry_persistent()
        .unwrap_or_else(|_| panic!("restored key must permit retry"));
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::PersistentWithSessionOnly
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&persistent)
            .unwrap_or_else(|_| panic!("original ciphertext must decrypt"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session must survive retry"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert!(snapshot(&path) == before);
}

#[test]
fn wrong_well_formed_key_cannot_be_accepted_on_retry() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("auth.sqlite");
    let persistent = seed(&path);
    let before = snapshot(&path);
    let vault = Arc::new(SyntheticVault(Mutex::new(WRONG_KEY)));
    let mut runtime = runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultUnavailable,
    );
    runtime
        .use_session_only()
        .unwrap_or_else(|_| panic!("session-only choice must succeed"));
    let session = runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("session import must succeed"));
    assert!(runtime.retry_persistent().is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::SessionOnly
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session must remain accessible"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert!(snapshot(&path) == before);
    vault.set_key(RIGHT_KEY);
    runtime
        .retry_persistent()
        .unwrap_or_else(|_| panic!("restored key must permit retry"));
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::PersistentWithSessionOnly
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&persistent)
            .unwrap_or_else(|_| panic!("original ciphertext must decrypt"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session must survive retry"))
            .source
            .expose_secret(),
        SOURCE
    );
}

#[test]
fn corrupt_ciphertext_blocks_persistence_until_restored_without_losing_session() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("auth.sqlite");
    let persistent = seed(&path);
    let original = snapshot(&path);
    assert!(!original.is_empty());
    overwrite_ciphertexts(&path);
    let corrupt = snapshot(&path);
    assert!(corrupt != original);
    let vault = Arc::new(SyntheticVault(Mutex::new(RIGHT_KEY)));
    let mut runtime = runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultNotChecked,
    );

    assert!(runtime.store_kubeconfig(&metadata(), source()).is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::VaultUnavailable
    );
    assert!(snapshot(&path) == corrupt);
    runtime
        .use_session_only()
        .unwrap_or_else(|_| panic!("session-only recovery must be available"));
    let session = runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("session import must succeed"));
    assert!(runtime.retry_persistent().is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::SessionOnly
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session must remain accessible"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert!(snapshot(&path) == corrupt);
    restore_ciphertexts(&path, &original);
    runtime
        .retry_persistent()
        .unwrap_or_else(|_| panic!("restored ciphertext must permit retry"));
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::PersistentWithSessionOnly
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&persistent)
            .unwrap_or_else(|_| panic!("restored ciphertext must decrypt"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session must survive retry"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert!(snapshot(&path) == original);
}

#[test]
fn authentic_existing_key_allows_retry_and_persistent_import() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("auth.sqlite");
    let persistent = seed(&path);
    let before = snapshot(&path);
    let vault = Arc::new(SyntheticVault(Mutex::new(RIGHT_KEY)));
    let mut runtime = runtime(&path, vault, CredentialBackend::VaultNotChecked);
    runtime
        .retry_persistent()
        .unwrap_or_else(|_| panic!("matching key must be accepted"));
    assert_eq!(runtime.credential_mode(), CredentialStorageMode::Persistent);
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&persistent)
            .unwrap_or_else(|_| panic!("original ciphertext must decrypt"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert!(snapshot(&path) == before);
    assert_eq!(
        runtime
            .store_kubeconfig(&metadata(), source())
            .unwrap_or_else(|_| panic!("persistent import must succeed"))
            .storage_mode,
        CredentialStorageMode::Persistent
    );
}

#[test]
fn authentic_existing_key_allows_first_import_without_prior_retry() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("auth.sqlite");
    let original_handle = seed(&path);
    let before = snapshot(&path);
    assert!(!before.is_empty());
    let vault = Arc::new(SyntheticVault(Mutex::new(RIGHT_KEY)));
    let mut runtime = runtime(&path, vault, CredentialBackend::VaultNotChecked);

    let imported = runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("first import with the original key must succeed"));
    assert_eq!(imported.storage_mode, CredentialStorageMode::Persistent);
    assert_eq!(runtime.credential_mode(), CredentialStorageMode::Persistent);
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&original_handle)
            .unwrap_or_else(|_| panic!("original ciphertext must decrypt"))
            .source
            .expose_secret(),
        SOURCE
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&imported.handle)
            .unwrap_or_else(|_| panic!("new ciphertext must decrypt"))
            .source
            .expose_secret(),
        SOURCE
    );
    let after = snapshot(&path);
    assert!(after.len() > before.len());
    assert!(before.iter().all(|row| after.contains(row)));
}
