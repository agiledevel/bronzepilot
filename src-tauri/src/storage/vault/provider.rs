//! Selects the vault provider and resolves the application's credential identity.

use std::borrow::Cow;

use keyring_core::Entry;

use super::VaultError;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::open as open_native;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Platform {
    Linux,
    MacOs,
    Windows,
}

pub(super) struct Identity<'a> {
    pub(super) platform: Platform,
    pub(super) service: &'a str,
    pub(super) account: &'a str,
    pub(super) target: Option<Cow<'a, str>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LinuxScope {
    ExactTarget,
    DefaultCollection,
}

pub(super) struct LinuxCandidate<'a, Handle> {
    pub(super) service: &'a str,
    pub(super) account: &'a str,
    pub(super) target: Option<&'a str>,
    pub(super) default_collection: bool,
    pub(super) handle: Handle,
}

pub(super) trait Store {
    type Handle;

    /// Builds a handle for the supplied identity without reading or writing a key.
    fn specifier(&self, identity: &Identity<'_>) -> Result<Self::Handle, VaultError>;

    /// Visits candidate metadata and handles without reading secrets. The scope
    /// selects either an exact target across collections or the service's default
    /// collection. An incomplete search or a visitor error must propagate.
    fn visit_linux(
        &self,
        identity: &Identity<'_>,
        scope: LinuxScope,
        visit: impl FnMut(LinuxCandidate<'_, Self::Handle>) -> Result<(), VaultError>,
    ) -> Result<(), VaultError>;
}

pub(super) fn entry_with<S: Store>(
    platform: Platform,
    service: &str,
    account: &str,
    open: impl FnOnce(&Identity<'_>) -> Result<S, VaultError>,
) -> Result<S::Handle, VaultError> {
    let identity = identity_for(platform, service, account);
    let store = open(&identity)?;
    if identity.platform == Platform::Linux {
        for scope in [LinuxScope::ExactTarget, LinuxScope::DefaultCollection] {
            if let Some(handle) = find_linux(&store, &identity, scope)? {
                return Ok(handle);
            }
        }
    }
    store.specifier(&identity)
}

fn identity_for<'a>(platform: Platform, service: &'a str, account: &'a str) -> Identity<'a> {
    let target = match platform {
        Platform::Linux => Some(Cow::Borrowed("default")),
        Platform::MacOs => None,
        Platform::Windows => Some(Cow::Owned(format!("{account}.{service}"))),
    };
    Identity {
        platform,
        service,
        account,
        target,
    }
}

/// Dispatches a Linux create request followed by an exact identity lookup.
/// The lookup transport reports matching item IDs, including locked matches,
/// without choosing a winner or reading a secret.
#[allow(
    dead_code,
    reason = "TP14 locks confirmation before connecting the native creation path"
)]
pub(super) fn create_linux_with<ItemId: Eq>(
    service: &str,
    account: &str,
    encoded_key: &str,
    create_item: impl FnOnce(&Identity<'_>, &str, bool) -> Result<ItemId, VaultError>,
    recheck_identity: impl FnOnce(&Identity<'_>) -> Result<Vec<ItemId>, VaultError>,
) -> Result<(), VaultError> {
    let identity = identity_for(Platform::Linux, service, account);
    let _created = create_item(&identity, encoded_key, false)?;
    let _observed = recheck_identity(&identity)?;
    // TP14 connects the native transport after locking how these IDs confirm creation.
    Err(VaultError::Unavailable)
}

fn find_linux<S: Store>(
    store: &S,
    identity: &Identity<'_>,
    scope: LinuxScope,
) -> Result<Option<S::Handle>, VaultError> {
    let mut found = None;
    store.visit_linux(identity, scope, |candidate| {
        let matches_scope = match scope {
            LinuxScope::ExactTarget => candidate.target == identity.target.as_deref(),
            // The old fallback searched only the default collection and ignored target.
            LinuxScope::DefaultCollection => candidate.default_collection,
        };
        if matches_scope
            && candidate.service == identity.service
            && candidate.account == identity.account
        {
            if found.is_some() {
                return Err(VaultError::Unavailable);
            }
            found = Some(candidate.handle);
        }
        Ok(())
    })?;
    Ok(found)
}

pub(super) fn native_entry(service: &str, account: &str) -> Result<Entry, VaultError> {
    let platform = match std::env::consts::OS {
        "linux" => Platform::Linux,
        "macos" => Platform::MacOs,
        "windows" => Platform::Windows,
        _ => return Err(VaultError::Unavailable),
    };
    entry_with(platform, service, account, |_| open_native())
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn resolve_default_alias(
    read_alias: impl FnOnce(&str) -> Result<String, VaultError>,
) -> Result<String, VaultError> {
    let path = read_alias("default")?;
    if path == "/" || path.is_empty() {
        return Err(VaultError::Unavailable);
    }
    Ok(path)
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn is_default_collection(
    resolved_alias: &str,
    collection: &str,
) -> Result<bool, VaultError> {
    if collection == "/" || collection.is_empty() {
        return Err(VaultError::Unavailable);
    }
    Ok(resolved_alias == collection)
}

#[cfg(not(target_os = "linux"))]
struct NativeStore(std::sync::Arc<keyring_core::CredentialStore>);

#[cfg(target_os = "macos")]
fn open_native() -> Result<NativeStore, VaultError> {
    let store =
        apple_native_keyring_store::keychain::Store::new().map_err(|_| VaultError::Unavailable)?;
    Ok(NativeStore(store))
}

#[cfg(target_os = "windows")]
fn open_native() -> Result<NativeStore, VaultError> {
    let store = windows_native_keyring_store::Store::new().map_err(|_| VaultError::Unavailable)?;
    Ok(NativeStore(store))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn open_native() -> Result<NativeStore, VaultError> {
    Err(VaultError::Unavailable)
}

#[cfg(not(target_os = "linux"))]
impl Store for NativeStore {
    type Handle = Entry;

    fn specifier(&self, identity: &Identity<'_>) -> Result<Entry, VaultError> {
        // The Windows default builder derives the legacy target and retains the
        // account in the credential. An explicit target modifier omits it.
        Entry::new_in_store(&self.0, identity.service, identity.account)
            .map_err(|_| VaultError::Unavailable)
    }

    fn visit_linux(
        &self,
        _identity: &Identity<'_>,
        _scope: LinuxScope,
        _visit: impl FnMut(LinuxCandidate<'_, Entry>) -> Result<(), VaultError>,
    ) -> Result<(), VaultError> {
        Err(VaultError::Unavailable)
    }
}
