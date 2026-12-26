//! Synthetic credential adapter for exercising the real entry operations.
//!
//! This bridge creates entries from an in-memory credential, never a native
//! store. It may be adapted when the provider API changes.

use std::{
    any::Any,
    cell::RefCell,
    sync::{Arc, Mutex},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use keyring_core::{Credential, Entry, Error, Result as KeyringResult, api::CredentialApi};

use super::{KEY, ReadOutcome, Store, VaultError};
use crate::storage::EncryptionKey;

struct MockCredential(Arc<Mutex<Store>>);

fn unavailable() -> Error {
    Error::NoStorageAccess(Box::new(std::io::Error::other(
        "synthetic provider failure",
    )))
}

impl CredentialApi for MockCredential {
    fn set_secret(&self, secret: &[u8]) -> KeyringResult<()> {
        let mut store = self.0.lock().map_err(|_| unavailable())?;
        let value = String::from_utf8(secret.to_vec())
            .map_err(|error| Error::BadEncoding(error.into_bytes()))?;
        store.writes.push(value);
        if store.write_fails {
            Err(unavailable())
        } else {
            Ok(())
        }
    }

    fn get_secret(&self) -> KeyringResult<Vec<u8>> {
        let mut store = self.0.lock().map_err(|_| unavailable())?;
        store.reads += 1;
        match store.outcome {
            ReadOutcome::Present => Ok(STANDARD.encode(KEY).into_bytes()),
            ReadOutcome::Missing => Err(Error::NoEntry),
            ReadOutcome::Denied => Err(unavailable()),
            ReadOutcome::Ambiguous => Err(Error::Ambiguous(Vec::new())),
            ReadOutcome::Malformed => Ok(vec![b'!'; 44]),
            ReadOutcome::WrongLength => Ok(STANDARD.encode([41_u8; 31]).into_bytes()),
        }
    }

    fn delete_credential(&self) -> KeyringResult<()> {
        Err(unavailable())
    }

    fn get_credential(&self) -> KeyringResult<Option<Arc<Credential>>> {
        Ok(None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Arc<Mutex<Store>>>> = const { RefCell::new(None) };
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        ACTIVE.with(|active| *active.borrow_mut() = None);
    }
}

pub(in crate::storage::vault) fn entry_override() -> Option<Result<Entry, VaultError>> {
    ACTIVE.with(|active| {
        let state = active.borrow().as_ref()?.clone();
        let setup_fails = match state.lock() {
            Ok(store) => store.setup_fails,
            Err(_) => return Some(Err(VaultError::Unavailable)),
        };
        if setup_fails {
            Some(Err(VaultError::Unavailable))
        } else {
            Some(Ok(Entry::new_with_credential(Arc::new(MockCredential(
                state,
            )))))
        }
    })
}

pub(in crate::storage::vault) fn entropy_failure() -> bool {
    ACTIVE.with(|active| {
        active
            .borrow()
            .as_ref()
            .is_some_and(|state| state.lock().map_or(true, |store| store.entropy_fails))
    })
}

fn run(store: &mut Store, create: bool) -> Result<EncryptionKey, VaultError> {
    use super::super::{MasterKeyVault, PlatformVault};

    let state = Arc::new(Mutex::new(store.clone()));
    ACTIVE.with(|active| {
        assert!(
            active.borrow().is_none(),
            "synthetic vault cannot be nested"
        );
        *active.borrow_mut() = Some(Arc::clone(&state));
    });
    let _reset = Reset;
    let vault = PlatformVault::new();
    let result = if create {
        vault.load_or_create_key()
    } else {
        vault.load_key()
    };
    *store = state.lock().map_err(|_| VaultError::Unavailable)?.clone();
    result
}

pub(super) fn read(store: &mut Store) -> Result<EncryptionKey, VaultError> {
    run(store, false)
}

pub(super) fn read_or_create(store: &mut Store) -> Result<EncryptionKey, VaultError> {
    run(store, true)
}

// The store forwards the same fixture set for both scopes, so the production
// boundary, rather than the test double, must perform all identity filtering.
struct FixtureStore<'a> {
    items: &'a [super::LinuxItem],
    fail_scope: Option<super::super::provider::LinuxScope>,
}

impl super::super::provider::Store for FixtureStore<'_> {
    type Handle = Option<usize>;

    fn specifier(
        &self,
        _identity: &super::super::provider::Identity<'_>,
    ) -> Result<Self::Handle, VaultError> {
        Ok(None)
    }

    fn visit_linux(
        &self,
        _identity: &super::super::provider::Identity<'_>,
        scope: super::super::provider::LinuxScope,
        mut visit: impl FnMut(
            super::super::provider::LinuxCandidate<'_, Self::Handle>,
        ) -> Result<(), VaultError>,
    ) -> Result<(), VaultError> {
        if self.fail_scope == Some(scope) {
            return Err(VaultError::Unavailable);
        }
        for (index, item) in self.items.iter().enumerate() {
            visit(super::super::provider::LinuxCandidate {
                service: item.service,
                account: item.account,
                target: item.target,
                default_collection: item.default_collection,
                handle: Some(index),
            })?;
        }
        Ok(())
    }
}

pub(super) fn linux_lookup(items: &[super::LinuxItem]) -> Result<Option<usize>, VaultError> {
    linux_lookup_with_failure(items, None)
}

pub(super) fn linux_lookup_with_failure(
    items: &[super::LinuxItem],
    fail_scope: Option<super::super::provider::LinuxScope>,
) -> Result<Option<usize>, VaultError> {
    use super::super::{ACCOUNT_NAME, SERVICE_NAME, provider};

    provider::entry_with(
        provider::Platform::Linux,
        SERVICE_NAME,
        ACCOUNT_NAME,
        |_| Ok(FixtureStore { items, fail_scope }),
    )
}

pub(super) fn identity(platform: super::Platform) -> Option<super::Identity> {
    use super::super::{ACCOUNT_NAME, SERVICE_NAME, provider};

    let platform = match platform {
        super::Platform::Linux => provider::Platform::Linux,
        super::Platform::MacOs => provider::Platform::MacOs,
        super::Platform::Windows => provider::Platform::Windows,
    };
    let mut observed = None;
    let result = provider::entry_with(platform, SERVICE_NAME, ACCOUNT_NAME, |identity| {
        let service = match identity.service {
            SERVICE_NAME => SERVICE_NAME,
            _ => return Err(VaultError::Unavailable),
        };
        let account = match identity.account {
            ACCOUNT_NAME => ACCOUNT_NAME,
            _ => return Err(VaultError::Unavailable),
        };
        let target = match identity.target.as_deref() {
            None => None,
            Some("default") => Some("default"),
            Some("default.dev.bronzepilot.encryption-key") => {
                Some("default.dev.bronzepilot.encryption-key")
            }
            _ => return Err(VaultError::Unavailable),
        };
        // The boundary exposes the selected platform, not native provider scope.
        let scope = match identity.platform {
            provider::Platform::Linux => "secret-service",
            provider::Platform::MacOs => "generic-password",
            provider::Platform::Windows => "generic-credential",
        };
        observed = Some(super::Identity {
            service,
            account,
            target,
            scope,
        });
        Ok(FixtureStore {
            items: &[],
            fail_scope: None,
        })
    });
    if result.is_err() { None } else { observed }
}
