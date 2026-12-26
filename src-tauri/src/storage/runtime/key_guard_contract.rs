//! Synthetic contract for retaining encrypted rows when the vault key is missing.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use rusqlite::{Connection, OpenFlags};
use secrecy::{ExposeSecret, SecretBox};
use tempfile::tempdir;

use super::{CredentialBackend, CredentialStorageMode, StorageRuntime};
use crate::storage::{
    Database, EncryptionKey, KubeconfigMetadata, MasterKeyVault, ProfileMetadata, VaultError,
};

const SYNTHETIC_SOURCE: &[u8] = b"synthetic-only-kubeconfig";

#[derive(Default)]
struct State {
    available: bool,
    creates: usize,
}

#[derive(Default)]
struct SyntheticVault(Mutex<State>);

fn key() -> EncryptionKey {
    EncryptionKey::from_secret(SecretBox::new(Box::new([67; 32])))
}

impl MasterKeyVault for SyntheticVault {
    fn load_or_create_key(&self) -> Result<EncryptionKey, VaultError> {
        let mut state = self.0.lock().map_err(|_| VaultError::Unavailable)?;
        if !state.available {
            state.creates += 1;
            state.available = true;
        }
        Ok(key())
    }

    fn load_key(&self) -> Result<EncryptionKey, VaultError> {
        let state = self.0.lock().map_err(|_| VaultError::Unavailable)?;
        if state.available {
            Ok(key())
        } else {
            Err(VaultError::Unavailable)
        }
    }
}

fn metadata() -> KubeconfigMetadata {
    KubeconfigMetadata {
        context_name: "synthetic-context".to_owned(),
    }
}

fn source() -> SecretBox<[u8]> {
    SecretBox::new(SYNTHETIC_SOURCE.to_vec().into_boxed_slice())
}

fn open_runtime(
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
    let mut runtime = open_runtime(
        path,
        Arc::new(SyntheticVault::default()),
        CredentialBackend::Persistent {
            key: key(),
            retained_session: None,
        },
    );
    runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("synthetic ciphertext must persist"))
        .handle
}

fn ciphertext_snapshot(path: &Path) -> Vec<(String, i64, Vec<u8>, Vec<u8>)> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|_| panic!("synthetic database must be readable"));
    let mut statement = connection.prepare(
        "SELECT reference_id, envelope_version, nonce, ciphertext FROM encrypted_values ORDER BY reference_id",
    ).unwrap_or_else(|_| panic!("synthetic ciphertext query must prepare"));
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap_or_else(|_| panic!("synthetic ciphertext query must execute"));
    rows.collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|_| panic!("synthetic ciphertext must be readable"))
}

fn create_count(vault: &SyntheticVault) -> usize {
    vault
        .0
        .lock()
        .unwrap_or_else(|_| panic!("synthetic store must be available"))
        .creates
}

#[test]
fn missing_key_with_ciphertext_blocks_first_import_without_replacement() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("guard.sqlite");
    let handle = seed(&path);
    let before = ciphertext_snapshot(&path);
    assert!(!before.is_empty());
    let vault = Arc::new(SyntheticVault::default());
    let mut runtime = open_runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultNotChecked,
    );

    assert!(runtime.store_kubeconfig(&metadata(), source()).is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::VaultUnavailable
    );
    assert_eq!(create_count(&vault), 0);
    assert!(ciphertext_snapshot(&path) == before);
    assert!(runtime.resolve_kubeconfig_credential(&handle).is_err());
}

#[test]
fn missing_key_retry_keeps_session_values_and_recovers_after_restore() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("guard.sqlite");
    let persistent_handle = seed(&path);
    let before = ciphertext_snapshot(&path);
    assert!(!before.is_empty());
    let vault = Arc::new(SyntheticVault::default());
    let mut runtime = open_runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultUnavailable,
    );
    runtime
        .use_session_only()
        .unwrap_or_else(|_| panic!("session-only choice must succeed"));
    let session = runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("session-only import must succeed"));
    assert_eq!(session.storage_mode, CredentialStorageMode::SessionOnly);

    assert!(runtime.retry_persistent().is_err());
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::SessionOnly
    );
    assert_eq!(create_count(&vault), 0);
    assert!(ciphertext_snapshot(&path) == before);
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session value must remain available"))
            .source
            .expose_secret(),
        SYNTHETIC_SOURCE
    );
    assert!(
        runtime
            .resolve_kubeconfig_credential(&persistent_handle)
            .is_err()
    );

    vault
        .0
        .lock()
        .unwrap_or_else(|_| panic!("synthetic store must be available"))
        .available = true;
    runtime
        .retry_persistent()
        .unwrap_or_else(|_| panic!("restored key retry must succeed"));
    assert_eq!(
        runtime.credential_mode(),
        CredentialStorageMode::PersistentWithSessionOnly
    );
    assert_eq!(create_count(&vault), 0);
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&persistent_handle)
            .unwrap_or_else(|_| panic!("original ciphertext must decrypt"))
            .source
            .expose_secret(),
        SYNTHETIC_SOURCE
    );
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&session.handle)
            .unwrap_or_else(|_| panic!("session value must remain available after retry"))
            .source
            .expose_secret(),
        SYNTHETIC_SOURCE
    );
    assert!(ciphertext_snapshot(&path) == before);
    drop(runtime);
    let mut reopened = open_runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultNotChecked,
    );
    assert!(
        reopened
            .resolve_kubeconfig_credential(&session.handle)
            .is_err()
    );
    assert_eq!(
        reopened
            .resolve_kubeconfig_credential(&persistent_handle)
            .unwrap_or_else(|_| panic!("original ciphertext must survive restart"))
            .source
            .expose_secret(),
        SYNTHETIC_SOURCE
    );
}

#[test]
fn missing_key_without_ciphertext_allows_initial_creation() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("guard.sqlite");
    let vault = Arc::new(SyntheticVault::default());
    let mut runtime = open_runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultNotChecked,
    );
    runtime
        .database
        .insert_profile(&ProfileMetadata {
            profile_id: "synthetic-metadata-only".into(),
            display_name: "synthetic".into(),
            created_at_unix: 1,
        })
        .unwrap_or_else(|_| panic!("synthetic metadata must persist"));
    assert!(ciphertext_snapshot(&path).is_empty());
    let saved = runtime
        .store_kubeconfig(&metadata(), source())
        .unwrap_or_else(|_| panic!("empty ciphertext store permits creation"));
    assert_eq!(saved.storage_mode, CredentialStorageMode::Persistent);
    assert_eq!(create_count(&vault), 1);
    assert!(!ciphertext_snapshot(&path).is_empty());
}

#[test]
fn existing_key_with_ciphertext_allows_persistent_retry() {
    let directory = tempdir().unwrap_or_else(|_| panic!("temporary directory must open"));
    let path = directory.path().join("guard.sqlite");
    let handle = seed(&path);
    let before = ciphertext_snapshot(&path);
    let vault = Arc::new(SyntheticVault::default());
    vault
        .0
        .lock()
        .unwrap_or_else(|_| panic!("synthetic store must be available"))
        .available = true;
    let mut runtime = open_runtime(
        &path,
        Arc::clone(&vault),
        CredentialBackend::VaultNotChecked,
    );
    runtime
        .retry_persistent()
        .unwrap_or_else(|_| panic!("existing key retry must succeed"));
    assert_eq!(runtime.credential_mode(), CredentialStorageMode::Persistent);
    assert_eq!(create_count(&vault), 0);
    assert_eq!(
        runtime
            .resolve_kubeconfig_credential(&handle)
            .unwrap_or_else(|_| panic!("original ciphertext must decrypt"))
            .source
            .expose_secret(),
        SYNTHETIC_SOURCE
    );
    assert!(ciphertext_snapshot(&path) == before);
}
