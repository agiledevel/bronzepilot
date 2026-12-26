//! Fillable test-only boundary for launching an owned descendant watcher.

use super::watcher_contract::{Failure, Launch, LaunchError, Stage};
use std::{
    fs::{self, OpenOptions},
    io,
    path::Path,
};

fn failure(stage: Stage, error: &io::Error) -> Failure {
    Failure {
        stage,
        kind: error.kind(),
        code: error.raw_os_error(),
    }
}

/// Launches a watcher within the peer's fixture, retaining safe failure causes.
///
/// The caller owns the returned child and must wait for it and confirm holder exit.
/// The fixture owns the registration and any recovery executable, including on unwind.
pub(crate) fn launch(
    peer: &Path,
    watcher: &Path,
    before_copy: &mut dyn FnMut() -> io::Result<()>,
    spawn: &mut dyn FnMut(&Path) -> io::Result<tokio::process::Child>,
) -> Result<Launch, LaunchError> {
    launch_with_diagnostics(peer, watcher, before_copy, spawn, &mut |message| {
        eprintln!("{message}");
    })
}

fn launch_with_diagnostics(
    peer: &Path,
    watcher: &Path,
    before_copy: &mut dyn FnMut() -> io::Result<()>,
    spawn: &mut dyn FnMut(&Path) -> io::Result<tokio::process::Child>,
    report: &mut dyn FnMut(String),
) -> Result<Launch, LaunchError> {
    let fixture = watcher
        .parent()
        .filter(|directory| !directory.as_os_str().is_empty() && peer.parent() == Some(*directory))
        .filter(|_| peer != watcher)
        .ok_or_else(|| LaunchError {
            attempts: 0,
            failures: vec![failure(
                Stage::InitialSpawn,
                &io::ErrorKind::InvalidInput.into(),
            )],
        })?;
    let marker = fixture.join("watcher-started");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .map_err(|error| LaunchError {
            attempts: 0,
            failures: vec![failure(Stage::InitialSpawn, &error)],
        })?;

    let initial_error = match spawn(watcher) {
        Ok(child) => {
            return Ok(Launch {
                child,
                executable: watcher.to_owned(),
                attempts: 1,
                initial_busy: false,
            });
        }
        Err(error) => error,
    };
    let initial = failure(Stage::InitialSpawn, &initial_error);
    #[cfg(target_os = "linux")]
    if initial.kind == io::ErrorKind::ExecutableFileBusy {
        let recovery = fixture.join("watcher-recovery");
        if let Err(error) = before_copy().and_then(|()| copy_executable(peer, &recovery)) {
            return Err(launch_error(
                &marker,
                1,
                vec![initial, failure(Stage::RecoveryPreparation, &error)],
                true,
                report,
            ));
        }
        return match spawn(&recovery) {
            Ok(child) => Ok(Launch {
                child,
                executable: recovery,
                attempts: 2,
                initial_busy: true,
            }),
            Err(error) => Err(launch_error(
                &marker,
                2,
                vec![initial, failure(Stage::RecoverySpawn, &error)],
                no_child_started(&error),
                report,
            )),
        };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = before_copy;

    Err(launch_error(
        &marker,
        1,
        vec![initial],
        no_child_started(&initial_error),
        report,
    ))
}

fn no_child_started(error: &io::Error) -> bool {
    // The watcher inherits stdio. Windows has no post-spawn pipe setup here.
    // On Unix, Tokio may fail while registering the already-started child with
    // its reaper. Roll back only for errors specific to starting the executable.
    cfg!(windows)
        || matches!(
            error.kind(),
            io::ErrorKind::NotFound
                | io::ErrorKind::NotADirectory
                | io::ErrorKind::ArgumentListTooLong
                | io::ErrorKind::ExecutableFileBusy
        )
}

fn launch_error(
    marker: &Path,
    attempts: usize,
    failures: Vec<Failure>,
    no_child: bool,
    report: &mut dyn FnMut(String),
) -> LaunchError {
    if !no_child {
        if let Some(cause) = failures.last() {
            report(format!(
                "watcher cleanup uncertain at {:?} (spawn attempt {attempts}, OS kind {:?}, code {:?}); registration kept and fixture may be retained if holder exit cannot be confirmed",
                cause.stage, cause.kind, cause.code,
            ));
        }
    } else if let Err(error) = fs::remove_file(marker) {
        #[cfg(target_os = "linux")]
        if failures.len() == 1 {
            let mut failures = failures;
            failures.push(failure(Stage::RegistrationRollback, &error));
            return LaunchError { attempts, failures };
        }
        // The locked result holds at most two launch causes and has a rollback
        // stage on Linux only. Report extra cleanup errors without dropping a cause.
        report(format!(
            "watcher registration rollback after {attempts} spawn attempt(s): OS kind {:?}, code {:?}",
            error.kind(),
            error.raw_os_error()
        ));
    }
    LaunchError { attempts, failures }
}

#[cfg(target_os = "linux")]
fn copy_executable(peer: &Path, recovery: &Path) -> io::Result<()> {
    use std::io::{BufRead, BufReader, Read, Write};

    let source = fs::File::open(peer)?;
    let metadata = source.metadata()?;
    let mut source = BufReader::with_capacity(16 * 1024, source.take(metadata.len()));
    // Even a partial copy belongs to the existing fixture cleanup path.
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(recovery)?;
    loop {
        let bytes = source.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        destination.write_all(bytes)?;
        let count = bytes.len();
        source.consume(count);
    }
    if source.get_ref().limit() != 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    destination.set_permissions(metadata.permissions())?;
    destination.sync_all()?;
    // Returning closes the sole writer before the caller can execute the copy.
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn uncertain_spawn_reports_possible_retention_without_private_details() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let peer = fixture.path().join("peer");
        let watcher = fixture.path().join("watcher");
        let marker = fixture.path().join("watcher-started");
        let mut diagnostics = Vec::new();
        let Err(error) = launch_with_diagnostics(
            &peer,
            &watcher,
            &mut || panic!("uncertain spawn must not prepare a retry"),
            &mut |path| {
                assert_eq!(path, watcher);
                assert!(marker.is_file());
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "synthetic private spawn details",
                ))
            },
            &mut |message| diagnostics.push(message),
        ) else {
            panic!("uncertain spawn must fail");
        };

        assert_eq!(error.attempts, 1);
        assert_eq!(error.failures.len(), 1);
        assert_eq!(error.failures[0].kind, io::ErrorKind::PermissionDenied);
        assert!(marker.is_file());
        assert_eq!(
            diagnostics,
            [
                "watcher cleanup uncertain at InitialSpawn (spawn attempt 1, OS kind PermissionDenied, code None); registration kept and fixture may be retained if holder exit cannot be confirmed"
            ]
        );
        Ok(())
    }
}
