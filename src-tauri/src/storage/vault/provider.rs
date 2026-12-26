//! Selects the vault provider and resolves the application's credential identity.

use std::borrow::Cow;

use keyring_core::Entry;

use super::VaultError;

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
    let target = match platform {
        Platform::Linux => Some(Cow::Borrowed("default")),
        Platform::MacOs => None,
        Platform::Windows => Some(Cow::Owned(format!("{account}.{service}"))),
    };
    let identity = Identity {
        platform,
        service,
        account,
        target,
    };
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
    // TP14 connects native stores after the candidate-connected contract is locked.
    entry_with(platform, service, account, |_| -> Result<NativeStore, _> {
        Err(VaultError::Unavailable)
    })
}

enum NativeStore {}

impl Store for NativeStore {
    type Handle = Entry;

    fn specifier(&self, _identity: &Identity<'_>) -> Result<Entry, VaultError> {
        match *self {}
    }

    fn visit_linux(
        &self,
        _identity: &Identity<'_>,
        _scope: LinuxScope,
        _visit: impl FnMut(LinuxCandidate<'_, Entry>) -> Result<(), VaultError>,
    ) -> Result<(), VaultError> {
        match *self {}
    }
}
