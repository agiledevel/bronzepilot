//! Secret Service lookup with the legacy default-collection fallback.

use std::{
    any::Any,
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use dbus_secret_service::{
    Collection, EncryptionType, Error as ServiceError, Item, Path, SecretService,
};
use keyring_core::{Credential, CredentialStore, Entry, Error as KeyringError, api::CredentialApi};

use super::{
    Identity, LinuxCandidate, LinuxScope, Store, is_default_collection, resolve_default_alias,
};
use crate::storage::VaultError;

pub(super) struct LinuxStore(Arc<Mutex<SecretService>>);

pub(super) fn open() -> Result<LinuxStore, VaultError> {
    let service =
        SecretService::connect_with_connection_timeout(EncryptionType::Dh, Duration::from_secs(5))
            .map_err(|_| VaultError::Unavailable)?;
    Ok(LinuxStore(Arc::new(Mutex::new(service))))
}

impl Store for LinuxStore {
    type Handle = Entry;

    fn specifier(&self, identity: &Identity<'_>) -> Result<Entry, VaultError> {
        let target = identity.target.as_deref().ok_or(VaultError::Unavailable)?;
        let config = HashMap::from([("connect-timeout", "5")]);
        let store: Arc<CredentialStore> =
            dbus_secret_service_keyring_store::Store::new_with_configuration(&config)
                .map_err(|_| VaultError::Unavailable)?;
        let modifiers = HashMap::from([("target", target)]);
        Entry::new_in_store_with_modifiers(&store, identity.service, identity.account, &modifiers)
            .map_err(|_| VaultError::Unavailable)
    }

    fn visit_linux(
        &self,
        identity: &Identity<'_>,
        scope: LinuxScope,
        mut visit: impl FnMut(LinuxCandidate<'_, Entry>) -> Result<(), VaultError>,
    ) -> Result<(), VaultError> {
        let mut attributes = HashMap::from([
            ("service", identity.service),
            ("username", identity.account),
        ]);
        let service = self.0.lock().map_err(|_| VaultError::Unavailable)?;
        let mut visit_item = |item: Item<'_>, target, default_collection| {
            visit(LinuxCandidate {
                service: identity.service,
                account: identity.account,
                target,
                default_collection,
                handle: Entry::new_with_credential(Arc::new(LocatedItem {
                    service: Arc::clone(&self.0),
                    path: item.path,
                })),
            })
        };
        match scope {
            LinuxScope::ExactTarget => {
                let target = identity.target.as_deref().ok_or(VaultError::Unavailable)?;
                attributes.insert("target", target);
                let matches = service
                    .search_items(attributes)
                    .map_err(|_| VaultError::Unavailable)?;
                // Include locked matches before deciding whether there is a unique item to unlock.
                for item in matches.unlocked.into_iter().chain(matches.locked) {
                    visit_item(item, Some(target), false)?;
                }
            }
            LinuxScope::DefaultCollection => {
                let alias = resolve_default_alias(|name| read_alias(&service, name))?;
                let path = Path::new(alias.as_str())
                    .map_err(|_| VaultError::Unavailable)?
                    .into_static();
                let collection = Collection::new(&service, path);
                let matches = collection
                    .search_items(attributes)
                    .map_err(|_| VaultError::Unavailable)?;
                for item in matches {
                    let (parent, _) = item.path.rsplit_once('/').ok_or(VaultError::Unavailable)?;
                    let default_collection = is_default_collection(&alias, parent)?;
                    if !default_collection {
                        return Err(VaultError::Unavailable);
                    }
                    visit_item(item, None, default_collection)?;
                }
            }
        }
        Ok(())
    }
}

fn read_alias(service: &SecretService, name: &str) -> Result<String, VaultError> {
    match service.get_collection_by_alias(name) {
        Ok(collection) => Ok(collection.path.to_string()),
        // The library represents the raw root-path reply as NoResult.
        Err(ServiceError::NoResult) => Ok("/".to_owned()),
        Err(_) => Err(VaultError::Unavailable),
    }
}

// A selected item stays bound to its path. If it disappears or cannot be read,
// resolving it again as a write-capable specifier could replace a vault key.
struct LocatedItem {
    service: Arc<Mutex<SecretService>>,
    path: Path<'static>,
}

impl CredentialApi for LocatedItem {
    fn set_secret(&self, _secret: &[u8]) -> keyring_core::Result<()> {
        Err(unavailable())
    }

    fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
        let service = self.service.lock().map_err(|_| unavailable())?;
        let item = Item::new(&service, self.path.clone());
        item.ensure_unlocked().map_err(|_| unavailable())?;
        item.get_secret().map_err(|_| unavailable())
    }

    fn delete_credential(&self) -> keyring_core::Result<()> {
        Err(unavailable())
    }

    fn get_credential(&self) -> keyring_core::Result<Option<Arc<Credential>>> {
        Ok(None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn unavailable() -> KeyringError {
    KeyringError::PlatformFailure(Box::new(VaultError::Unavailable))
}
