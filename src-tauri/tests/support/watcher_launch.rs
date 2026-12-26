//! Fillable test-only boundary for launching an owned descendant watcher.

use super::watcher_contract::{Failure, Launch, LaunchError, Stage};
use std::{io, path::Path};

/// Launches a watcher within the peer's fixture, retaining safe failure causes.
///
/// The caller owns the returned child and must wait for it and confirm holder exit.
pub(crate) fn launch(
    _peer: &Path,
    _watcher: &Path,
    _before_copy: &mut dyn FnMut() -> io::Result<()>,
    _spawn: &mut dyn FnMut(&Path) -> io::Result<tokio::process::Child>,
) -> Result<Launch, LaunchError> {
    Err(LaunchError {
        attempts: 0,
        failures: vec![Failure {
            stage: Stage::InitialSpawn,
            kind: io::ErrorKind::Unsupported,
            code: None,
        }],
    })
}
