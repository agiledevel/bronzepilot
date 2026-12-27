//! Check 12: bounded socket commands. Stubs are `/bin/sh` scripts and injected
//! fakes; neither `sudo` nor `ss` is ever started. The reader watch is the real
//! product watch against the loopback synthetic API server.

use std::{
    cell::RefCell,
    io,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::ExitStatus,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use bronzepilot::{
    kubernetes::{
        KubernetesSessionStore, PodWatchEnd, PodWatchReceiver,
        synthetic::{SyntheticApiserver, SyntheticResponse},
    },
    storage::{StorageRuntime, validate_kubeconfig},
};
use secrecy::SecretBox;
use tokio::{io::AsyncRead, process::Command, sync::watch};

use super::super::command::{
    ChildProcess, CommandLimits, CommandOutcome, ReaderWatch, run_command, supervise,
};
use super::super::ownership::{Cause, Failure, Limits, OwnedFixture, RunFailure, Step, WatchPod};
use super::{Api, failed, limits, run_with, succeeded};

/// Prints what a socket inspection with one active socket prints.
const ACTIVE: &str = "printf 'Netid State\\ntcp ESTAB synthetic\\n'";
const IDLE: &str = "printf 'Netid State\\n'";
/// `exec`, so that ending the child ends the sleeper too.
const HANG: &str = "exec /bin/sleep 30";
const FLOOD: &str = "exec /usr/bin/head -c 131072 /dev/zero";

fn sh(script: impl AsRef<str>) -> Command {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(script.as_ref()).env_clear();
    command
}

fn marker_script(marker: &Path) -> String {
    format!(": > '{}'", marker.display())
}

fn quick() -> CommandLimits {
    CommandLimits {
        run: Duration::from_secs(1),
        reap: Duration::from_secs(2),
        output: 64 * 1024,
    }
}

/// Passes without harness code: the stubs do what the cases below assume.
#[tokio::test]
async fn control_stub_scripts_behave_as_described() {
    use tokio::io::AsyncReadExt;

    let piped = |script: &str| {
        let mut command = sh(script);
        command
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap_or_else(|_| panic!("the stub must start"))
    };
    // The child exits at once while its own child still holds the pipe.
    let mut child = piped("/bin/sleep 2 & exit 0");
    let status = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
    assert!(matches!(status, Ok(Ok(status)) if status.success()));
    let mut output = child
        .stdout
        .take()
        .unwrap_or_else(|| panic!("the pipe must be captured"));
    let mut bytes = Vec::new();
    let end = tokio::time::timeout(Duration::from_millis(300), output.read_to_end(&mut bytes));
    assert!(end.await.is_err(), "the pipe stays open");
    assert!(output.read_to_end(&mut bytes).await.is_ok());

    let signalled = piped("kill -9 $$").wait().await;
    assert!(matches!(signalled, Ok(status) if status.signal() == Some(9)));
    let flood = piped(FLOOD).wait_with_output().await;
    assert!(matches!(flood, Ok(output) if output.stdout.len() == 131_072));
    let active = piped(ACTIVE).wait_with_output().await;
    assert!(matches!(active, Ok(output) if output.stdout.split(|b| *b == b'\n').count() == 3));
}

/// Runs one command and counts the uncertain-end signals.
async fn outcome(command: Command, limits: CommandLimits) -> (CommandOutcome, usize) {
    let mut signals = 0;
    let started = Instant::now();
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        run_command(command, limits, || signals += 1),
    )
    .await
    .unwrap_or_else(|_| panic!("the command must end within its limits"));
    assert!(started.elapsed() < limits.run + limits.reap + Duration::from_secs(2));
    (outcome, signals)
}

#[test]
fn live_command_limits_are_the_planned_ones() {
    assert_eq!(CommandLimits::LIVE.run, Duration::from_secs(10));
    assert_eq!(CommandLimits::LIVE.reap, Duration::from_secs(5));
    assert_eq!(CommandLimits::LIVE.output, 64 * 1024);
}

#[tokio::test]
async fn certain_ends_are_reported_without_the_signal() {
    let (success, signals) = outcome(sh("echo done"), quick()).await;
    assert_eq!(success, CommandOutcome::Completed(b"done\n".to_vec()));
    assert_eq!(signals, 0);
    for command in [sh("exit 3"), Command::new("/nonexistent/bronzepilot-stub")] {
        assert_eq!(outcome(command, quick()).await, (CommandOutcome::Failed, 0));
    }
}

#[tokio::test]
async fn standard_input_is_closed() {
    let mut command = sh("read -r line || echo closed");
    // Would block for ever if the harness left it open.
    command.stdin(std::process::Stdio::piped());
    let (result, _) = outcome(command, quick()).await;
    assert_eq!(result, CommandOutcome::Completed(b"closed\n".to_vec()));
}

#[tokio::test]
async fn a_hang_a_signal_and_an_inherited_pipe_are_uncertain() {
    for script in [
        HANG,
        "kill -9 $$",
        // The child exits at once; its own child keeps both pipes open.
        "/bin/sleep 4 & exit 0",
    ] {
        let (result, signals) = outcome(sh(script), quick()).await;
        assert_eq!(result, CommandOutcome::Uncertain, "{script}");
        assert_eq!(signals, 1, "{script}");
    }
}

#[tokio::test]
async fn output_beyond_the_aggregate_bound_is_never_accepted() {
    let both = "/usr/bin/head -c 40960 /dev/zero; /usr/bin/head -c 40960 /dev/zero >&2";
    for script in [FLOOD, both] {
        let (result, _) = outcome(sh(script), quick()).await;
        assert!(
            matches!(result, CommandOutcome::Failed | CommandOutcome::Uncertain),
            "{script}"
        );
    }
}

/// Which process operation fails.
#[derive(Clone, Copy)]
enum Broken {
    Wait,
    Reap,
}

struct Fake<'a> {
    broken: Broken,
    events: &'a RefCell<Vec<&'static str>>,
}

impl ChildProcess for Fake<'_> {
    fn take_output(&mut self) -> Vec<Box<dyn AsyncRead + Unpin>> {
        Vec::new()
    }

    async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.events.borrow_mut().push("wait");
        match self.broken {
            Broken::Wait => Err(io::Error::other("synthetic wait failure")),
            Broken::Reap => std::future::pending().await,
        }
    }

    fn start_kill(&mut self) -> io::Result<()> {
        self.events.borrow_mut().push("kill");
        Err(io::Error::other("synthetic kill failure"))
    }
}

#[tokio::test]
async fn a_failed_wait_or_reap_is_uncertain_and_signalled_first() {
    for broken in [Broken::Wait, Broken::Reap] {
        let events = RefCell::new(Vec::new());
        let child = Fake {
            broken,
            events: &events,
        };
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            supervise(Ok(child), quick(), || events.borrow_mut().push("signal")),
        )
        .await
        .unwrap_or_else(|_| panic!("the reap attempt is bounded"));
        assert_eq!(result, CommandOutcome::Uncertain);
        let events = events.borrow();
        let signal = events.iter().position(|event| *event == "signal");
        let kill = events.iter().position(|event| *event == "kill");
        assert!(
            signal.is_some() && kill.is_some() && signal < kill,
            "{events:?}"
        );
        assert_eq!(events.iter().filter(|event| **event == "signal").count(), 1);
        assert_eq!(events.iter().filter(|event| **event == "kill").count(), 1);
    }
}

#[tokio::test]
async fn a_child_that_reports_a_signal_is_uncertain() {
    struct Signalled;
    impl ChildProcess for Signalled {
        fn take_output(&mut self) -> Vec<Box<dyn AsyncRead + Unpin>> {
            Vec::new()
        }
        async fn wait(&mut self) -> io::Result<ExitStatus> {
            Ok(ExitStatus::from_raw(9))
        }
        fn start_kill(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut signals = 0;
    let result = supervise(Ok(Signalled), quick(), || signals += 1).await;
    assert_eq!((result, signals), (CommandOutcome::Uncertain, 1));
}

// ---------------------------------------------------------------------------
// In the owned run
// ---------------------------------------------------------------------------

/// A reader that owns no watch.
fn no_reader(sessions: &KubernetesSessionStore) -> ReaderWatch<'_> {
    ReaderWatch {
        sessions,
        session_id: "none",
        subscription_id: "none",
    }
}

async fn owned<C>(api: &Api, limits: Limits, check: C) -> Result<(), RunFailure>
where
    C: AsyncFnOnce(&mut OwnedFixture) -> Result<(), Failure>,
{
    let (_sender, receiver) = watch::channel(false);
    run_with(api, limits, receiver, check).await
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|_| panic!("a scratch directory is required"))
}

#[tokio::test]
async fn certain_ends_lead_to_normal_cleanup() {
    for (case, inspect, reset, succeeds, reset_runs) in [
        ("success", ACTIVE, "exit 0", true, true),
        ("inspection fails", "exit 3", "exit 0", false, false),
        ("no active socket", IDLE, "exit 0", false, false),
        ("reset fails", ACTIVE, "exit 3", false, true),
    ] {
        let directory = scratch();
        let marker = directory.path().join("reset-ran");
        let reset = format!("{}; {reset}", marker_script(&marker));
        let api = Api::new();
        let sessions = KubernetesSessionStore::new();
        let result = owned(&api, limits(), async |fixture| {
            fixture
                .interrupt_sockets(sh(inspect), sh(&reset), quick(), no_reader(&sessions))
                .await
        })
        .await;
        assert_eq!(marker.exists(), reset_runs, "{case}");
        assert_eq!(api.object_count(), 0, "{case}");
        if succeeds {
            succeeded(result);
        } else {
            let failure = failed(result);
            let expected = Failure {
                step: Step::SocketCommand,
                cause: Cause::Failed,
            };
            assert_eq!(failure.run, Some(expected), "{case}");
            assert_eq!(failure.cleanup, None, "{case}");
        }
    }
}

#[tokio::test]
async fn a_command_that_cannot_start_leads_to_normal_cleanup() {
    for inspect_missing in [true, false] {
        let directory = scratch();
        let marker = directory.path().join("inspect-ran");
        let api = Api::new();
        let sessions = KubernetesSessionStore::new();
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                let missing = Command::new("/nonexistent/bronzepilot-stub");
                let (inspect, reset) = if inspect_missing {
                    (missing, sh(marker_script(&marker)))
                } else {
                    let inspect = format!("{}; {ACTIVE}", marker_script(&marker));
                    (sh(inspect), missing)
                };
                fixture
                    .interrupt_sockets(inspect, reset, quick(), no_reader(&sessions))
                    .await
            })
            .await,
        );
        assert_eq!(marker.exists(), !inspect_missing);
        assert_eq!(failure.run.map(|f| f.cause), Some(Cause::Failed));
        assert_eq!(failure.cleanup, None);
        assert_eq!(api.object_count(), 0);
    }
}

#[tokio::test]
async fn after_an_uncertain_end_no_request_and_no_second_command() {
    for inspect_hangs in [true, false] {
        let directory = scratch();
        let marker = directory.path().join("reset-ran");
        let (inspect, reset) = if inspect_hangs {
            (HANG.to_owned(), marker_script(&marker))
        } else {
            let reset = format!("{}; {HANG}", marker_script(&marker));
            (ACTIVE.to_owned(), reset)
        };
        let api = Api::new();
        let sessions = KubernetesSessionStore::new();
        let mut sent = 0;
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                fixture.create_watch_pod(WatchPod::Primary).await?;
                sent = api.requests().len();
                let ended = fixture
                    .interrupt_sockets(sh(&inspect), sh(&reset), quick(), no_reader(&sessions))
                    .await;
                assert!(ended.is_err());
                // A check that carries on still reaches nothing.
                assert!(
                    fixture
                        .mark_watch_pod_running(WatchPod::Primary)
                        .await
                        .is_err()
                );
                assert!(fixture.delete_watch_pod(WatchPod::Primary).await.is_err());
                assert!(fixture.create_watch_pod(WatchPod::Resumed).await.is_err());
                assert!(fixture.remove_list_pods().await.is_err());
                let second = sh(marker_script(&directory.path().join("again")));
                let again = fixture
                    .interrupt_sockets(second, sh("exit 0"), quick(), no_reader(&sessions))
                    .await;
                assert!(again.is_err());
                Ok(())
            })
            .await,
        );
        assert_eq!(api.requests().len(), sent, "{failure}");
        assert_eq!(marker.exists(), !inspect_hangs);
        assert!(!directory.path().join("again").exists());
        assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
        for name in [
            "Namespace/bronzepilot-list-probe",
            "Pod/watch-probe-primary",
        ] {
            assert!(
                failure.remaining.iter().any(|entry| entry == name),
                "{name}"
            );
        }
    }
}

#[tokio::test]
async fn excessive_output_is_not_counted_at_either_position() {
    for inspect_floods in [true, false] {
        let directory = scratch();
        let marker = directory.path().join("reset-ran");
        let (inspect, reset) = if inspect_floods {
            (format!("{ACTIVE}; {FLOOD}"), marker_script(&marker))
        } else {
            let reset = format!("{}; {FLOOD}", marker_script(&marker));
            (ACTIVE.to_owned(), reset)
        };
        let api = Api::new();
        let sessions = KubernetesSessionStore::new();
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                fixture
                    .interrupt_sockets(sh(&inspect), sh(&reset), quick(), no_reader(&sessions))
                    .await
            })
            .await,
        );
        assert!(failure.run.is_some());
        // Only a complete, bounded inspection may start the reset.
        assert_eq!(marker.exists(), !inspect_floods);
    }
}

#[tokio::test]
async fn neither_the_time_limit_nor_cancellation_drops_a_command() {
    for cancels in [true, false] {
        let directory = scratch();
        let marker = directory.path().join("finished");
        let slow = format!("/bin/sleep 4; {}; {ACTIVE}", marker_script(&marker));
        let api = Api::new();
        let sessions = KubernetesSessionStore::new();
        let (sender, receiver) = watch::channel(false);
        let limits = Limits {
            setup: Duration::from_secs(if cancels { 20 } else { 3 }),
            ..limits()
        };
        let command = CommandLimits {
            run: Duration::from_secs(10),
            ..quick()
        };
        let failure = failed(
            run_with(&api, limits, receiver, async |fixture| {
                let canceller = async {
                    if cancels {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        let _ = sender.send(true);
                    }
                };
                let interrupted = fixture.interrupt_sockets(
                    sh(&slow),
                    sh("exit 0"),
                    command,
                    no_reader(&sessions),
                );
                tokio::join!(canceller, interrupted).1
            })
            .await,
        );
        let expected = if cancels {
            Cause::Cancelled
        } else {
            Cause::DeadlineExpired
        };
        assert!(marker.exists(), "the command ran to its own end");
        assert_eq!(failure.run.map(|f| f.cause), Some(expected), "{failure}");
        assert_eq!(failure.cleanup, None, "{failure}");
        assert_eq!(api.object_count(), 0);
    }
}

// ---------------------------------------------------------------------------
// The active reader
// ---------------------------------------------------------------------------

struct Reader {
    server: SyntheticApiserver,
    sessions: KubernetesSessionStore,
    session_id: String,
    subscription_id: String,
    receiver: PodWatchReceiver,
}

impl Reader {
    fn watch(&self) -> ReaderWatch<'_> {
        ReaderWatch {
            sessions: &self.sessions,
            session_id: &self.session_id,
            subscription_id: &self.subscription_id,
        }
    }

    fn watch_requests(&self) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|request| request.path.contains("watch=true"))
            .count()
    }

    /// Chooses what the watcher meets when it reconnects.
    fn prepare(&self, reconnect: Reconnect) {
        match reconnect {
            Reconnect::Established => {}
            Reconnect::InFlight => self
                .server
                .set_response(SyntheticResponse::StallWatchResponse),
            Reconnect::BackingOff => self.server.set_transient_failures(32),
        }
    }

    /// No request after now, and every connection closes.
    async fn quiet(&self, case: &str) {
        let sent = self.server.requests().len();
        // Absence needs a window: longer than the watcher's longest retry delay.
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(self.server.requests().len(), sent, "{case}");
        assert_eq!(self.server.active_connections(), 0, "{case}");
    }

    async fn reaches(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.watch_requests() < count {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the reader must have sent {count} watch requests"));
    }
}

/// A real product watch whose first stream the server closes.
async fn reader() -> Reader {
    let server = SyntheticApiserver::start()
        .await
        .unwrap_or_else(|_| panic!("the loopback server must start"));
    server.set_response(SyntheticResponse::ClosingWatch);
    let kubeconfig = server.kubeconfig("synthetic", "synthetic").into_bytes();
    let mut runtime = StorageRuntime::open_native_test()
        .unwrap_or_else(|_| panic!("in-memory storage must open"));
    let metadata = validate_kubeconfig(&kubeconfig)
        .unwrap_or_else(|_| panic!("the synthetic kubeconfig must import"));
    let handle = runtime
        .store_kubeconfig(&metadata, SecretBox::new(kubeconfig.into_boxed_slice()))
        .unwrap_or_else(|_| panic!("the credential must store"))
        .handle;
    let credential = runtime
        .resolve_kubeconfig_credential(&handle)
        .unwrap_or_else(|_| panic!("the credential must resolve"));
    let sessions = KubernetesSessionStore::new();
    let session_id = sessions
        .open(&credential)
        .unwrap_or_else(|_| panic!("the reader session must open"))
        .session_id;
    let subscription_id = sessions
        .start_pod_watch(&session_id, "workloads", None, None)
        .await
        .unwrap_or_else(|_| panic!("the watch must start"));
    let receiver = sessions
        .take_pod_watch_receiver(&session_id, &subscription_id)
        .unwrap_or_else(|_| panic!("the receiver must be available"));
    Reader {
        server,
        sessions,
        session_id,
        subscription_id,
        receiver,
    }
}

#[derive(Clone, Copy, Debug)]
enum Reconnect {
    /// The replacement stream is established.
    Established,
    /// The replacement request waits for its response headers.
    InFlight,
    /// The watcher waits between failed attempts.
    BackingOff,
}

/// Passes without harness code: the three reconnect states are reachable, and
/// joining the session really ends the reader's traffic.
#[tokio::test]
async fn control_each_reconnect_state_is_reached_and_a_join_ends_it() {
    for reconnect in [
        Reconnect::Established,
        Reconnect::InFlight,
        Reconnect::BackingOff,
    ] {
        let mut reader = reader().await;
        reader.reaches(1).await;
        reader.prepare(reconnect);
        reader.reaches(2).await;
        assert!(
            reader.receiver.terminal.try_recv().is_err(),
            "{reconnect:?}"
        );
        assert_eq!(reader.sessions.close(&reader.session_id).await, Ok(true));
        assert!(reader.receiver.terminal.try_recv().is_ok(), "{reconnect:?}");
        reader.quiet(&format!("{reconnect:?}")).await;
        reader.server.stop().await;
    }
}

#[tokio::test]
async fn an_uncertain_end_joins_the_competing_reconnect_before_returning() {
    for reconnect in [
        Reconnect::Established,
        Reconnect::InFlight,
        Reconnect::BackingOff,
    ] {
        let mut reader = reader().await;
        reader.reaches(1).await;
        reader.prepare(reconnect);
        let api = Api::new();
        let mut admin_sent = 0;
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                if !matches!(reconnect, Reconnect::BackingOff) {
                    reader.reaches(2).await;
                }
                admin_sent = api.requests().len();
                let ended = fixture
                    .interrupt_sockets(sh(HANG), sh("exit 0"), quick(), reader.watch())
                    .await;
                // Already finished when the call returns: no wait, no yield.
                let end: Result<PodWatchEnd, _> = reader.receiver.terminal.try_recv();
                assert!(end.is_ok(), "{reconnect:?}: the watch task was not joined");
                ended
            })
            .await,
        );
        assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
        assert_eq!(api.requests().len(), admin_sent, "{reconnect:?}");
        assert_eq!(
            reader.sessions.close(&reader.session_id).await,
            Ok(false),
            "{reconnect:?}: the session is already closed"
        );
        reader.quiet(&format!("{reconnect:?}")).await;
        reader.server.stop().await;
    }
}

#[tokio::test]
async fn a_slow_join_is_retained_until_it_completes() {
    let mut reader = reader().await;
    reader.reaches(2).await;
    let finished = Arc::new(AtomicBool::new(false));
    let (release, held) = tokio::sync::oneshot::channel::<()>();
    let flag = Arc::clone(&finished);
    let mut delivery = Some(tokio::spawn(async move {
        let _ = held.await;
        flag.store(true, Ordering::SeqCst);
    }));
    reader
        .sessions
        .attach_watch_delivery(&reader.session_id, &reader.subscription_id, &mut delivery)
        .unwrap_or_else(|_| panic!("the delivery task must attach"));
    let releaser = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let _ = release.send(());
    });
    let api = Api::new();
    let failure = failed(
        owned(&api, limits(), async |fixture| {
            let ended = fixture
                .interrupt_sockets(sh(HANG), sh("exit 0"), quick(), reader.watch())
                .await;
            assert!(
                finished.load(Ordering::SeqCst),
                "returned while a reader task was still running"
            );
            assert!(reader.receiver.terminal.try_recv().is_ok());
            ended
        })
        .await,
    );
    assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
    assert!(releaser.await.is_ok());
    reader.server.stop().await;
}

#[tokio::test]
async fn a_successful_command_leaves_the_reader_running() {
    let mut reader = reader().await;
    reader.reaches(2).await;
    let api = Api::new();
    succeeded(
        owned(&api, limits(), async |fixture| {
            fixture
                .interrupt_sockets(sh(ACTIVE), sh("exit 0"), quick(), reader.watch())
                .await
        })
        .await,
    );
    assert!(reader.receiver.terminal.try_recv().is_err());
    assert_eq!(
        reader.sessions.close(&reader.session_id).await,
        Ok(true),
        "control: an open session closes and joins"
    );
    assert!(reader.receiver.terminal.try_recv().is_ok());
    assert_eq!(api.object_count(), 0);
    reader.server.stop().await;
}
