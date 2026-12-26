//! Fillable bridge to the shared production default-alias boundary.
//!
//! The native Linux adapter and this seam must use the same production
//! functions. The synthetic transport returns raw replies only; it must not
//! interpret alias names, the root path, or collection membership.

use super::VaultError;

/// Resolve `default` once, rejecting the root path and transport errors.
/// The implementation must delegate to the production alias resolver.
pub(super) fn resolve_default_alias(
    _read_alias: impl FnOnce(&str) -> Result<String, VaultError>,
) -> Result<String, VaultError> {
    Err(VaultError::Unavailable)
}

/// Compare the resolved alias with a candidate's exact collection path.
/// The implementation must delegate to the production collection classifier.
pub(super) fn is_default_collection(
    _resolved_alias: &str,
    _collection: &str,
) -> Result<bool, VaultError> {
    Err(VaultError::Unavailable)
}
