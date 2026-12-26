//! Runs recovery copies in a child that never spawns while it owns a writer.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread,
    time::{Duration, Instant},
};

const COPIER_CASE: &str = "watcher_launch::watcher_copy::copier_entry";
const REPLY_ENV: &str = "BRONZEPILOT_TEST_WATCHER_COPY_REPLY";
const SOURCE_ENV: &str = "BRONZEPILOT_TEST_WATCHER_COPY_SOURCE";
const DESTINATION_ENV: &str = "BRONZEPILOT_TEST_WATCHER_COPY_DESTINATION";
const COPY_TIMEOUT: Duration = Duration::from_secs(3);
const TERMINATION_RESERVE: Duration = Duration::from_millis(250);
const REAP_POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Debug)]
pub(super) struct CopyFailure {
    pub(super) cause: io::Error,
    pub(super) exit_unconfirmed: bool,
}

impl From<io::Error> for CopyFailure {
    fn from(cause: io::Error) -> Self {
        Self {
            cause,
            exit_unconfirmed: false,
        }
    }
}

enum CopyEvent {
    Failed(io::Error),
    CleanupError(&'static str, io::Error),
    Finished(io::Result<()>),
}

/// Copies outside the test process within a single caller deadline.
/// On uncertain exit the worker retains the child and the caller retains the fixture.
pub(super) fn copy_executable(
    source: &Path,
    destination: &Path,
    report: &mut dyn FnMut(String),
) -> Result<(), CopyFailure> {
    copy_with_case(source, destination, COPIER_CASE, report)
}

fn copy_with_case(
    source: &Path,
    destination: &Path,
    case: &'static str,
    report: &mut dyn FnMut(String),
) -> Result<(), CopyFailure> {
    let source = source.to_owned();
    let destination = destination.to_owned();
    supervise_copy(COPY_TIMEOUT, report, move |copy_deadline, events| {
        copy_in_worker(&source, &destination, case, copy_deadline, events)
    })
}

fn supervise_copy(
    timeout: Duration,
    report: &mut dyn FnMut(String),
    work: impl FnOnce(Instant, &SyncSender<CopyEvent>) -> io::Result<()> + Send + 'static,
) -> Result<(), CopyFailure> {
    let started = Instant::now();
    let deadline = started + timeout;
    let copy_deadline = started + timeout.saturating_sub(TERMINATION_RESERVE);
    // At most the original error, kill error, reap error and completion.
    let (events, receiver) = mpsc::sync_channel(4);
    thread::Builder::new().spawn(move || {
        let result = work(copy_deadline, &events);
        publish(&events, CopyEvent::Finished(result));
    })?;
    receive_copy_result(&receiver, deadline, report)
}

fn receive_copy_result(
    receiver: &Receiver<CopyEvent>,
    deadline: Instant,
    report: &mut dyn FnMut(String),
) -> Result<(), CopyFailure> {
    let mut cause = None;
    loop {
        match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(CopyEvent::Failed(error)) => cause = Some(error),
            Ok(CopyEvent::CleanupError(action, error)) => report(diagnostic(action, &error)),
            Ok(CopyEvent::Finished(result)) => {
                return cause.map_or(result, Err).map_err(Into::into);
            }
            Err(error) => {
                let kind = match error {
                    RecvTimeoutError::Timeout => io::ErrorKind::TimedOut,
                    RecvTimeoutError::Disconnected => io::ErrorKind::BrokenPipe,
                };
                if cause.is_some() {
                    report(diagnostic("confirmation", &kind.into()));
                }
                return Err(CopyFailure {
                    cause: cause.unwrap_or_else(|| kind.into()),
                    exit_unconfirmed: true,
                });
            }
        }
    }
}

fn diagnostic(action: &str, error: &io::Error) -> String {
    format!(
        "watcher copier {action} failed: OS kind {:?}, code {:?}",
        error.kind(),
        error.raw_os_error()
    )
}

fn publish(events: &SyncSender<CopyEvent>, event: CopyEvent) {
    // The caller may have already returned. Keep late failures in the test log
    // while continuing to own the child until reaped.
    if let Err(mpsc::SendError(event)) = events.send(event) {
        let message = match event {
            CopyEvent::Failed(error) => diagnostic("execution", &error),
            CopyEvent::CleanupError(action, error) => diagnostic(action, &error),
            CopyEvent::Finished(Err(error)) => diagnostic("completion", &error),
            CopyEvent::Finished(Ok(())) => return,
        };
        let _ = writeln!(io::stderr().lock(), "{message}");
    }
}

fn copy_in_worker(
    source: &Path,
    destination: &Path,
    case: &str,
    copy_deadline: Instant,
    events: &SyncSender<CopyEvent>,
) -> io::Result<()> {
    let reply_dir = tempfile::tempdir()?;
    let reply = reply_dir.path().join("result");
    if Instant::now() >= copy_deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut child = Command::new(env::current_exe()?)
        .args(["--exact", case, "--test-threads=1"])
        .env(REPLY_ENV, &reply)
        .env(SOURCE_ENV, source)
        .env(DESTINATION_ENV, destination)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let Some(status) = wait_for_exit(&mut child, copy_deadline, events) else {
        return Ok(());
    };

    // Libtest can exit successfully for a filter that matches no tests.
    // Require a reply from the copier as well as a successful exit.
    let mut reply = File::open(reply).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => io::ErrorKind::InvalidData.into(),
        _ => error,
    })?;
    let mut code = [0; 4];
    reply.read_exact(&mut code)?;
    match i32::from_le_bytes(code) {
        0 if status.success() => Ok(()),
        0 => Err(io::ErrorKind::InvalidData.into()),
        -1 => Err(io::ErrorKind::UnexpectedEof.into()),
        -2 => Err(io::ErrorKind::WriteZero.into()),
        -3 => Err(io::ErrorKind::Other.into()),
        code if code > 0 => Err(io::Error::from_raw_os_error(code)),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

trait CopierChild {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;
    fn kill(&mut self) -> io::Result<()>;
}

impl CopierChild for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }

    fn kill(&mut self) -> io::Result<()> {
        Child::kill(self)
    }
}

fn wait_for_exit(
    child: &mut impl CopierChild,
    deadline: Instant,
    events: &SyncSender<CopyEvent>,
) -> Option<ExitStatus> {
    let failure = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => thread::park_timeout(REAP_POLL_INTERVAL),
            Ok(None) => break io::ErrorKind::TimedOut.into(),
            Err(error) => break error,
        }
    };
    publish(events, CopyEvent::Failed(failure));
    if let Err(error) = child.kill() {
        publish(events, CopyEvent::CleanupError("kill", error));
    }
    let mut reported_wait_error = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return None,
            Err(error) if !reported_wait_error => {
                reported_wait_error = true;
                publish(events, CopyEvent::CleanupError("reap", error));
            }
            _ => {}
        }
        thread::park_timeout(REAP_POLL_INTERVAL);
    }
}

fn copy_contents(source: &Path, destination: &Path) -> io::Result<()> {
    let source = File::open(source)?;
    let metadata = source.metadata()?;
    let mut source = BufReader::with_capacity(16 * 1024, source.take(metadata.len()));
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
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
    destination.sync_all()
}

fn copier_path(key: &str) -> io::Result<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

fn test_copy_result(
    fixture: &mut tempfile::TempDir,
    result: Result<(), CopyFailure>,
) -> io::Result<()> {
    result.map_err(|failure| {
        if failure.exit_unconfirmed {
            fixture.disable_cleanup(true);
        }
        failure.cause
    })
}

#[test]
fn copier_entry() -> io::Result<()> {
    if let Some(reply) = env::var_os(REPLY_ENV) {
        let result = copy_contents(&copier_path(SOURCE_ENV)?, &copier_path(DESTINATION_ENV)?);
        let code = result.as_ref().err().map_or(0, |error| {
            error.raw_os_error().unwrap_or(match error.kind() {
                io::ErrorKind::UnexpectedEof => -1,
                io::ErrorKind::WriteZero => -2,
                _ => -3,
            })
        });
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(reply)?
            .write_all(&code.to_le_bytes())?;
        return result;
    }

    use std::os::unix::fs::PermissionsExt;
    let mut fixture = tempfile::tempdir()?;
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    let bytes = vec![b'x'; 32 * 1024 + 1];
    fs::write(&source, &bytes)?;
    fs::set_permissions(&source, fs::Permissions::from_mode(0o751))?;
    let copied = copy_executable(&source, &destination, &mut |_| {});
    test_copy_result(&mut fixture, copied)?;
    assert_eq!(fs::read(&destination)?, bytes);
    assert_eq!(
        fs::metadata(&destination)?.permissions().mode() & 0o777,
        0o751
    );
    let collision = copy_executable(&source, &destination, &mut |_| {});
    assert_eq!(
        test_copy_result(&mut fixture, collision)
            .err()
            .and_then(|e| e.raw_os_error()),
        Some(17)
    );
    assert_eq!(fs::read(&destination)?, bytes);
    Ok(())
}

#[test]
fn copier_rejects_success_without_a_reply() -> io::Result<()> {
    let mut fixture = tempfile::tempdir()?;
    let destination = fixture.path().join("destination");
    let result = copy_with_case(
        &fixture.path().join("source"),
        &destination,
        "no_such_copier",
        &mut |_| {},
    );
    assert_eq!(
        test_copy_result(&mut fixture, result)
            .err()
            .map(|error| error.kind()),
        Some(io::ErrorKind::InvalidData)
    );
    assert!(!destination.exists());
    Ok(())
}

#[test]
fn copier_timeout_kills_and_reaps_the_child() -> io::Result<()> {
    use std::os::unix::process::ExitStatusExt;
    let (observed, status) = mpsc::sync_channel(1);
    let Err(failure) = supervise_copy(COPY_TIMEOUT, &mut |_| {}, move |_, events| {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "read -r release"])
            .stdin(Stdio::piped())
            .spawn()?;
        let result = wait_for_exit(&mut child, Instant::now(), events);
        assert!(result.is_none());
        let signal = child.try_wait()?.and_then(|status| status.signal());
        assert!(observed.send(signal).is_ok());
        Ok(())
    }) else {
        panic!("the blocked child must time out");
    };
    assert_eq!(failure.cause.kind(), io::ErrorKind::TimedOut);
    assert!(!failure.exit_unconfirmed);
    assert_eq!(status.try_recv().ok().flatten(), Some(9));
    Ok(())
}

#[test]
fn caller_deadline_includes_blocked_launch() {
    let (release, blocked) = mpsc::sync_channel(1);
    let (observed, started) = mpsc::sync_channel(1);
    let Err(failure) = supervise_copy(Duration::from_millis(50), &mut |_| {}, move |_, _| {
        assert!(observed.send(()).is_ok());
        let _ = blocked.recv();
        Ok(())
    }) else {
        panic!("the caller must return before launch completes");
    };
    assert_eq!(failure.cause.kind(), io::ErrorKind::TimedOut);
    assert!(failure.exit_unconfirmed);
    assert!(started.recv_timeout(COPY_TIMEOUT).is_ok());
    assert!(release.send(()).is_ok());
}

#[test]
fn unsuccessful_kill_and_reap_preserve_the_first_error_and_keep_the_child() {
    use std::os::unix::process::ExitStatusExt;

    struct ControlledChild {
        polls: u8,
        release: Receiver<()>,
        waiting: SyncSender<()>,
    }

    impl CopierChild for ControlledChild {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.polls = self.polls.saturating_add(1);
            match self.polls {
                1 => Err(io::Error::from_raw_os_error(5)),
                2 => Err(io::Error::from_raw_os_error(10)),
                3 => {
                    assert!(self.waiting.send(()).is_ok());
                    Ok(None)
                }
                _ => Ok(match self.release.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => None,
                    _ => Some(ExitStatus::from_raw(0)),
                }),
            }
        }

        fn kill(&mut self) -> io::Result<()> {
            Err(io::Error::from_raw_os_error(1))
        }
    }

    let (events, receiver) = mpsc::sync_channel(4);
    let (release, held) = mpsc::sync_channel(1);
    let (waiting, started) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || {
        let mut child = ControlledChild {
            polls: 0,
            release: held,
            waiting,
        };
        assert!(wait_for_exit(&mut child, Instant::now(), &events).is_none());
        publish(&events, CopyEvent::Finished(Ok(())));
    });
    assert!(started.recv_timeout(COPY_TIMEOUT).is_ok());
    let mut diagnostics = Vec::new();
    let Err(failure) = receive_copy_result(&receiver, Instant::now(), &mut |message| {
        diagnostics.push(message);
    }) else {
        panic!("reap must remain unconfirmed until the child exits");
    };
    assert_eq!(failure.cause.raw_os_error(), Some(5));
    assert!(failure.exit_unconfirmed);
    assert!(!worker.is_finished());
    assert_eq!(
        diagnostics,
        [
            "watcher copier kill failed: OS kind PermissionDenied, code Some(1)",
            "watcher copier reap failed: OS kind Uncategorized, code Some(10)",
            "watcher copier confirmation failed: OS kind TimedOut, code None",
        ]
    );
    assert!(release.send(()).is_ok());
    assert!(matches!(
        receiver.recv_timeout(COPY_TIMEOUT),
        Ok(CopyEvent::Finished(Ok(())))
    ));
    assert!(worker.join().is_ok());
}

#[test]
fn inherited_writer_blocks_parent_copy_while_child_copy_runs() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut fixture = tempfile::tempdir()?;
    let source = fixture.path().join("source");
    let parent_copy = fixture.path().join("parent-copy");
    let child_copy = fixture.path().join("child-copy");
    fs::write(&source, b"#!/bin/sh\nexit 0\n")?;
    fs::set_permissions(&source, fs::Permissions::from_mode(0o700))?;
    copy_contents(&source, &parent_copy)?;
    let writer = OpenOptions::new().write(true).open(&parent_copy)?;
    let mut holder = Command::new("/bin/sh")
        .args(["-c", "read -r release"])
        .stdin(Stdio::piped())
        .stdout(Stdio::from(writer))
        .spawn()?;
    let blocked = Command::new(&parent_copy).status();
    let copied = copy_executable(&source, &child_copy, &mut |_| {});
    let copied =
        test_copy_result(&mut fixture, copied).and_then(|()| Command::new(&child_copy).status());
    let during_copy = holder.try_wait();
    drop(holder.stdin.take());
    let cleanup = supervise_copy(COPY_TIMEOUT, &mut |_| {}, move |deadline, events| {
        wait_for_exit(&mut holder, deadline, events);
        Ok(())
    });
    test_copy_result(&mut fixture, cleanup)?;

    assert_eq!(
        blocked.err().and_then(|error| error.raw_os_error()),
        Some(26)
    );
    assert!(copied?.success());
    assert!(during_copy?.is_none());
    assert!(Command::new(&parent_copy).status()?.success());
    Ok(())
}
