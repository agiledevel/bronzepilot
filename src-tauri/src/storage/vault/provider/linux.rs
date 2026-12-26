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
    Identity, LinuxCandidate, LinuxScope, Store, create_linux_with, is_default_collection,
    resolve_default_alias,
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
        let readback = Entry::new_in_store_with_modifiers(
            &store,
            identity.service,
            identity.account,
            &modifiers,
        )
        .map_err(|_| VaultError::Unavailable)?;
        Ok(Entry::new_with_credential(Arc::new(CreationItem {
            service: Arc::clone(&self.0),
            service_name: identity.service.to_owned(),
            account: identity.account.to_owned(),
            readback,
        })))
    }

    fn visit_linux(
        &self,
        identity: &Identity<'_>,
        scope: LinuxScope,
        mut visit: impl FnMut(LinuxCandidate<'_, Entry>) -> Result<(), VaultError>,
    ) -> Result<(), VaultError> {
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
                // Include locked matches before deciding whether there is a unique item to unlock.
                for item in exact_items(&service, identity)? {
                    visit_item(item, Some(target), false)?;
                }
            }
            LinuxScope::DefaultCollection => {
                let collection = default_collection(&service)?;
                for item in legacy_items(&collection, identity)? {
                    visit_item(item, None, true)?;
                }
            }
        }
        Ok(())
    }
}

fn attributes<'a>(identity: &'a Identity<'_>) -> HashMap<&'static str, &'a str> {
    HashMap::from([
        ("service", identity.service),
        ("username", identity.account),
    ])
}

fn exact_attributes<'a>(
    identity: &'a Identity<'_>,
) -> Result<HashMap<&'static str, &'a str>, VaultError> {
    let target = identity.target.as_deref().ok_or(VaultError::Unavailable)?;
    let mut attributes = attributes(identity);
    attributes.insert("target", target);
    Ok(attributes)
}

fn exact_items<'a>(
    service: &'a SecretService,
    identity: &Identity<'_>,
) -> Result<impl Iterator<Item = Item<'a>>, VaultError> {
    let matches = service
        .search_items(exact_attributes(identity)?)
        .map_err(|_| VaultError::Unavailable)?;
    Ok(matches.unlocked.into_iter().chain(matches.locked))
}

fn default_collection(service: &SecretService) -> Result<Collection<'_>, VaultError> {
    let alias = resolve_default_alias(|name| read_alias(service, name))?;
    let path = Path::new(alias.as_str())
        .map_err(|_| VaultError::Unavailable)?
        .into_static();
    Ok(Collection::new(service, path))
}

fn legacy_items<'a>(
    collection: &'a Collection<'_>,
    identity: &Identity<'_>,
) -> Result<Vec<Item<'a>>, VaultError> {
    let items = collection
        .search_items(attributes(identity))
        .map_err(|_| VaultError::Unavailable)?;
    for item in &items {
        verify_item_collection(item, collection)?;
    }
    Ok(items)
}

fn verify_item_collection(item: &Item<'_>, collection: &Collection<'_>) -> Result<(), VaultError> {
    let (parent, _) = item.path.rsplit_once('/').ok_or(VaultError::Unavailable)?;
    if !is_default_collection(&collection.path, parent)? {
        return Err(VaultError::Unavailable);
    }
    Ok(())
}

fn read_alias(service: &SecretService, name: &str) -> Result<String, VaultError> {
    match service.get_collection_by_alias(name) {
        Ok(collection) => Ok(collection.path.to_string()),
        // The library represents the raw root-path reply as NoResult.
        Err(ServiceError::NoResult) => Ok("/".to_owned()),
        Err(_) => Err(VaultError::Unavailable),
    }
}

// The split-store specifier can read back a key for the exact target. Writes
// go through the Secret Service collection API to control replacement.
struct CreationItem {
    service: Arc<Mutex<SecretService>>,
    service_name: String,
    account: String,
    readback: Entry,
}

impl CreationItem {
    fn create(&self, encoded_key: &str) -> Result<(), VaultError> {
        let service = self.service.lock().map_err(|_| VaultError::Unavailable)?;
        let collection = default_collection(&service)?;
        collection
            .ensure_unlocked()
            .map_err(|_| VaultError::Unavailable)?;
        create_linux_with(
            &self.service_name,
            &self.account,
            encoded_key,
            |identity, password, replace| {
                if default_collection(&service)?.path != collection.path
                    || exact_items(&service, identity)?.next().is_some()
                    || !legacy_items(&collection, identity)?.is_empty()
                {
                    return Err(VaultError::Unavailable);
                }
                let label = format!("keyring:{}@{}", identity.account, identity.service);
                let item = collection
                    .create_item(
                        &label,
                        exact_attributes(identity)?,
                        password.as_bytes(),
                        replace,
                        "text/plain",
                    )
                    .map_err(|_| VaultError::Unavailable)?;
                verify_item_collection(&item, &collection)?;
                Ok(item.path)
            },
            |identity| {
                if default_collection(&service)?.path != collection.path {
                    return Err(VaultError::Unavailable);
                }
                Ok(exact_items(&service, identity)?
                    .map(|item| item.path)
                    .collect())
            },
        )
    }
}

impl CredentialApi for CreationItem {
    fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
        let encoded_key = std::str::from_utf8(secret).map_err(|_| unavailable())?;
        self.create(encoded_key).map_err(|_| unavailable())
    }

    fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
        self.readback.get_secret()
    }

    fn delete_credential(&self) -> keyring_core::Result<()> {
        self.readback.delete_credential()
    }

    fn get_credential(&self) -> keyring_core::Result<Option<Arc<Credential>>> {
        Ok(None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        self.readback.get_specifiers()
    }

    fn as_any(&self) -> &dyn Any {
        self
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
