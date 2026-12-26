//! Fillable bridge to the shared production default-alias boundary.
//!
//! The native Linux adapter and this seam must use the same production
//! functions. The synthetic transport returns raw replies only; it must not
//! interpret alias names, the root path, or collection membership.

use super::{VaultError, provider};

/// Resolve `default` once, rejecting the root path and transport errors.
/// The implementation must delegate to the production alias resolver.
pub(super) fn resolve_default_alias(
    read_alias: impl FnOnce(&str) -> Result<String, VaultError>,
) -> Result<String, VaultError> {
    provider::resolve_default_alias(read_alias)
}

/// Compare the resolved alias with a candidate's exact collection path.
/// The implementation must delegate to the production collection classifier.
pub(super) fn is_default_collection(
    resolved_alias: &str,
    collection: &str,
) -> Result<bool, VaultError> {
    provider::is_default_collection(resolved_alias, collection)
}
