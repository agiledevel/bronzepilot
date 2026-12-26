//! Fillable bridge to the production default-alias collection classifier.
//!
//! The implementation must delegate to the same alias/path boundary used by
//! the Linux native adapter. The synthetic resolver in the contract does not
//! exercise native alias resolution: that adapter also needs an injectable
//! resolution boundary. This placeholder never contacts a native store.

use super::VaultError;

pub(super) fn is_default_collection(
    _resolved_alias: &str,
    _collection: &str,
) -> Result<bool, VaultError> {
    Err(VaultError::Unavailable)
}
