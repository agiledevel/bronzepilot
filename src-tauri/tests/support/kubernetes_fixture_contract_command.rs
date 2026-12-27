//! Check 12: bounded socket commands. Stubs are `/bin/sh` scripts and injected
//! fakes; neither `sudo` nor `ss` is ever started. The reader watch is the real
//! product watch against the loopback synthetic API server.

use std::{
    cell::{Cell, RefCell},
    io,
    os::unix::process::ExitStatusExt,
    path::Path,
    pin::Pin,
    process::ExitStatus,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bronzepilot::{
    kubernetes::{
        KubernetesSessionStore, PodWatchChange, PodWatchEnd, PodWatchReceiver,
        synthetic::{SyntheticApiserver, SyntheticResponse},
    },
    storage::{StorageRuntime, validate_kubeconfig},
};
use secrecy::SecretBox;
use tokio::{
    io::{AsyncRead, AsyncReadExt, ReadBuf},
    process::Command,
    sync::watch,
};

use super::super::command::{
    ChildProcess, CommandLimits, CommandOutcome, ReaderCutoff, ReaderWatch, run_command, supervise,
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

/// A finite synthetic pipe that counts what was taken from it, at most 8 KiB
/// per read.
struct Source {
    left: usize,
    taken: Arc<AtomicUsize>,
}

impl AsyncRead for Source {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let count = self.left.min(buffer.remaining()).min(8 * 1024);
        buffer.put_slice(&vec![b'x'; count]);
        self.left -= count;
        self.taken.fetch_add(count, Ordering::SeqCst);
        Poll::Ready(Ok(()))
    }
}

/// A child that exits with status zero and offers these many bytes per pipe.
struct Producer {
    pipes: Vec<usize>,
    taken: Arc<AtomicUsize>,
}

impl ChildProcess for Producer {
    fn take_output(&mut self) -> Vec<Box<dyn AsyncRead + Unpin>> {
        self.pipes
            .iter()
            .map(|&left| {
                let taken = Arc::clone(&self.taken);
                Box::new(Source { left, taken }) as Box<dyn AsyncRead + Unpin>
            })
            .collect()
    }

    async fn wait(&mut self) -> io::Result<ExitStatus> {
        Ok(ExitStatus::from_raw(0))
    }

    fn start_kill(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Far more than the bound, small enough to be harmless if all of it is read.
const OFFERED: usize = 4 * 1024 * 1024;

/// Passes without harness code: reading to the end takes everything, so the
/// count below tells a bounded read from a check made after buffering.
#[tokio::test]
async fn control_reading_to_the_end_takes_every_offered_byte() {
    let taken = Arc::new(AtomicUsize::new(0));
    let mut source = Source {
        left: OFFERED,
        taken: Arc::clone(&taken),
    };
    let mut all = Vec::new();
    assert!(source.read_to_end(&mut all).await.is_ok());
    assert_eq!(taken.load(Ordering::SeqCst), OFFERED);
}

#[tokio::test]
async fn output_is_bounded_while_it_is_read() {
    let limit = quick().output;
    for pipes in [vec![OFFERED], vec![0, OFFERED], vec![OFFERED, OFFERED]] {
        let taken = Arc::new(AtomicUsize::new(0));
        let child = Producer {
            pipes: pipes.clone(),
            taken: Arc::clone(&taken),
        };
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            supervise(Ok(child), quick(), || {}),
        )
        .await
        .unwrap_or_else(|_| panic!("the producer is finite"));
        assert!(
            matches!(result, CommandOutcome::Failed | CommandOutcome::Uncertain),
            "{pipes:?}"
        );
        // The aggregate bound, plus one read per pipe to notice the excess.
        let taken = taken.load(Ordering::SeqCst);
        assert!(taken <= limit + 16 * 1024, "{pipes:?}: took {taken} bytes");
    }
    // Control: output below the bound is returned whole.
    let child = Producer {
        pipes: vec![32 * 1024],
        taken: Arc::default(),
    };
    let result = supervise(Ok(child), quick(), || {}).await;
    assert_eq!(result, CommandOutcome::Completed(vec![b'x'; 32 * 1024]));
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
        latched: &|_| {},
        overdue: &|_| {},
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

#[test]
fn socket_count_contract_is_wired_into_the_existing_entry_point() {
    let source = include_str!("kubernetes_fixture_ownership.rs");
    let entry = source
        .split("pub(super) async fn interrupt_sockets(")
        .nth(1)
        .and_then(|part| {
            part.split("pub(super) async fn interrupt_sockets_recording(")
                .next()
        })
        .unwrap_or_else(|| panic!("both socket entry points must exist"));
    assert!(
        entry.contains(".interrupt_sockets_recording("),
        "the existing entry point must use the tested reporting boundary"
    );
}

fn countable_reset_marker(marker: &Path) -> String {
    format!("printf x >> '{}'", marker.display())
}

fn reset_count(marker: &Path) -> usize {
    match std::fs::read(marker) {
        Ok(bytes) => bytes.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => panic!("cannot read synthetic reset marker: {error}"),
    }
}

#[tokio::test]
async fn countable_reset_marker_distinguishes_duplicate_invocations() {
    let directory = scratch();
    let marker = directory.path().join("reset-ran");
    let script = countable_reset_marker(&marker);
    assert_eq!(reset_count(&marker), 0);
    for expected in [1, 2] {
        let status = sh(&script).status().await;
        assert!(matches!(status, Ok(status) if status.success()));
        assert_eq!(reset_count(&marker), expected);
    }
}

async fn check_socket_count(
    rows: usize,
    report_fails: bool,
    expected: &str,
    resets: bool,
    header: bool,
) {
    let directory = scratch();
    let marker = directory.path().join("reset-ran");
    let prefix = if header {
        "printf 'Netid State\\n\\n'; "
    } else {
        ""
    };
    let row = if header {
        "tcp ESTAB synthetic"
    } else {
        "ESTAB 0 0 10.79.0.2:40000 10.79.0.1:6443"
    };
    let inspect =
        format!("{prefix}i=0; while [ $i -lt {rows} ]; do printf '{row}\\n'; i=$((i+1)); done");
    let reset = countable_reset_marker(&marker);
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let mut observed = Vec::new();
    let result = owned(&api, limits(), async |fixture| {
        let mut report = |count: &str| {
            assert!(!marker.exists(), "report must precede reset");
            observed.push(count.to_owned());
            if report_fails { Err(()) } else { Ok(()) }
        };
        fixture
            .interrupt_sockets_recording(
                sh(&inspect),
                sh(&reset),
                quick(),
                no_reader(&sessions),
                &mut report,
            )
            .await
    })
    .await;
    assert_eq!(observed, [expected]);
    assert_eq!(marker.exists(), resets);
    assert_eq!(
        reset_count(&marker),
        usize::from(resets),
        "exactly one reset is allowed"
    );
    assert_eq!(result.is_ok(), resets);
    assert_eq!(api.object_count(), 0);
}

#[tokio::test]
async fn socket_count_zero_is_reported_without_reset() {
    check_socket_count(0, false, "0", false, true).await;
}

#[tokio::test]
async fn socket_count_one_is_reported_before_reset() {
    check_socket_count(1, false, "1", true, true).await;
}

#[tokio::test]
async fn socket_count_multiple_is_reported_as_exact_decimal_before_reset() {
    check_socket_count(12, false, "12", true, true).await;
}

#[tokio::test]
async fn socket_count_headerless_output_is_reported_before_one_reset() {
    check_socket_count(2, false, "2", true, false).await;
}

#[tokio::test]
async fn socket_count_reporting_failure_prevents_reset() {
    check_socket_count(1, true, "1", false, true).await;
}

#[tokio::test]
async fn invalid_inspection_neither_reports_nor_resets() {
    for inspect in ["exit 3", "printf '\\377'"] {
        let directory = scratch();
        let marker = directory.path().join("reset-ran");
        let api = Api::new();
        let sessions = KubernetesSessionStore::new();
        let mut reports = 0;
        let result = owned(&api, limits(), async |fixture| {
            let mut report = |_: &str| {
                reports += 1;
                Ok(())
            };
            fixture
                .interrupt_sockets_recording(
                    sh(inspect),
                    sh(marker_script(&marker)),
                    quick(),
                    no_reader(&sessions),
                    &mut report,
                )
                .await
        })
        .await;
        assert!(result.is_err());
        assert_eq!(reports, 0);
        assert!(!marker.exists());
    }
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
    fn watch<'a>(&'a self, latched: &'a dyn Fn(ReaderCutoff)) -> ReaderWatch<'a> {
        ReaderWatch {
            sessions: &self.sessions,
            session_id: &self.session_id,
            subscription_id: &self.subscription_id,
            latched,
            overdue: &|_| {},
        }
    }

    fn watch_requests(&self) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|request| request.path.contains("watch=true"))
            .count()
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

    /// Whether the replacement stream's event arrives within `within`.
    async fn resumed(&mut self, within: Duration) -> bool {
        tokio::time::timeout(within, async {
            while let Some(message) = self.receiver.messages.recv().await {
                if matches!(&message.change, PodWatchChange::Upsert(pod) if pod.name == "resumed") {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false)
    }

    /// Brings the reader to one verified idle state after its first stream.
    async fn settle(&mut self, state: Reconnect) {
        self.reaches(1).await;
        match state {
            Reconnect::Established => {
                assert!(self.resumed(Duration::from_secs(10)).await);
            }
            Reconnect::InFlight => {
                self.server
                    .set_response(SyntheticResponse::StallWatchResponse);
                self.reaches(2).await;
                assert!(!self.resumed(Duration::from_millis(300)).await, "held");
                assert_eq!(self.server.active_connections(), 1, "held");
            }
            Reconnect::BackingOff => {
                // An answer without an early watch branch, so that 503 applies.
                self.server.set_response(SyntheticResponse::EmptyList);
                self.server.set_transient_failures(32);
                self.reaches(2).await;
                let first = Instant::now();
                self.reaches(3).await;
                assert!(
                    first.elapsed() >= Duration::from_millis(450),
                    "the first 503 was followed by the watcher's 500 ms delay"
                );
                // The second 503 is written and read; the 1 s delay has begun.
                tokio::time::timeout(Duration::from_secs(10), async {
                    while self.server.active_connections() > 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap_or_else(|_| panic!("the refused connection must close"));
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert_eq!(self.watch_requests(), 3);
            }
        }
        assert!(self.receiver.terminal.try_recv().is_err(), "still running");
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

/// Latches well inside the watcher's one second delay.
fn prompt() -> CommandLimits {
    CommandLimits {
        run: Duration::from_millis(200),
        ..quick()
    }
}

const STATES: [Reconnect; 3] = [
    Reconnect::Established,
    Reconnect::InFlight,
    Reconnect::BackingOff,
];

/// Passes without harness code: each state is really reached, and joining the
/// session ends the reader's traffic.
#[tokio::test]
async fn control_each_reconnect_state_is_reached_and_a_join_ends_it() {
    for state in STATES {
        let mut reader = reader().await;
        reader.settle(state).await;
        assert_eq!(reader.sessions.close(&reader.session_id).await, Ok(true));
        assert_eq!(
            reader.receiver.terminal.try_recv(),
            Ok(PodWatchEnd::Stopped),
            "{state:?}"
        );
        reader.quiet(&format!("{state:?}")).await;
        reader.server.stop().await;
    }
}

/// Both request logs are counted at the latch, at the return of the joined call
/// and again after a window. Proven only for a watcher that is idle at the
/// latch; a reconnect racing the signal is outside what the harness controls.
#[tokio::test]
async fn no_request_on_either_path_from_the_latch_on() {
    for state in STATES {
        let api = Api::new();
        let latches = Cell::new(0);
        let at_latch = Cell::new((0, 0));
        let mut server_end = 0;
        let mut admin_sent = 0;
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                // Started here, so that setup cannot outrun the chosen state.
                let mut reader = reader().await;
                reader.settle(state).await;
                let server = &reader.server;
                let latch = |_| {
                    latches.set(latches.get() + 1);
                    at_latch.set((api.requests().len(), server.requests().len()));
                };
                admin_sent = api.requests().len();
                let ended = fixture
                    .interrupt_sockets(sh(HANG), sh("exit 0"), prompt(), reader.watch(&latch))
                    .await;
                assert_eq!(latches.get(), 1, "{state:?}");
                // Already finished when the call returns: no wait, no yield.
                let end = reader.receiver.terminal.try_recv();
                assert_eq!(end, Ok(PodWatchEnd::Stopped), "{state:?}: not joined");
                let (admin, watched) = at_latch.get();
                assert_eq!(api.requests().len(), admin, "{state:?}: admin, joined");
                assert_eq!(reader.server.requests().len(), watched, "{state:?}: joined");
                assert_eq!(
                    reader.sessions.close(&reader.session_id).await,
                    Ok(false),
                    "{state:?}: the session is already closed"
                );
                reader.quiet(&format!("{state:?}")).await;
                assert_eq!(reader.server.requests().len(), watched, "{state:?}: later");
                server_end = watched;
                reader.server.stop().await;
                ended
            })
            .await,
        );
        assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
        assert_eq!(
            api.requests().len(),
            at_latch.get().0,
            "{state:?}: afterwards"
        );
        // Nor during the command itself, before the latch.
        assert_eq!(api.requests().len(), admin_sent, "{state:?}: during");
        assert!(server_end > 0, "{state:?}: the reader had sent requests");
    }
}

/// The delivery join outlasts both the setup limit and the five-second shutdown
/// limit. The call may not return before it completed, and the dispatch gate
/// stays closed meanwhile.
#[tokio::test]
async fn a_join_held_past_its_deadlines_is_retained_until_it_completes() {
    let api = Api::new();
    let latches = Cell::new(0);
    let at_latch = Cell::new((0, 0));
    let finished = Arc::new(AtomicBool::new(false));
    let mut admin_sent = 0;
    let short = Limits {
        setup: Duration::from_secs(3),
        ..limits()
    };
    let failure = failed(
        owned(&api, short, async |fixture| {
            let mut reader = reader().await;
            reader.settle(Reconnect::Established).await;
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
            let server = &reader.server;
            let latch = |_| {
                latches.set(latches.get() + 1);
                at_latch.set((api.requests().len(), server.requests().len()));
            };
            admin_sent = api.requests().len();
            let interrupted =
                fixture.interrupt_sockets(sh(HANG), sh("exit 0"), prompt(), reader.watch(&latch));
            let releaser = async {
                tokio::time::sleep(Duration::from_secs(7)).await;
                // Still held, after both limits: nothing was sent meanwhile.
                assert_eq!(latches.get(), 1);
                assert_eq!(
                    (api.requests().len(), server.requests().len()),
                    at_latch.get()
                );
                assert!(release.send(()).is_ok(), "the join was not dropped");
            };
            let returned = async {
                let ended = interrupted.await;
                assert!(
                    finished.load(Ordering::SeqCst),
                    "returned while a reader task was still running"
                );
                ended
            };
            let (ended, ()) = tokio::join!(returned, releaser);
            assert_eq!(
                reader.receiver.terminal.try_recv(),
                Ok(PodWatchEnd::Stopped)
            );
            assert_eq!(
                (api.requests().len(), reader.server.requests().len()),
                at_latch.get()
            );
            reader.server.stop().await;
            ended
        })
        .await,
    );
    assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
    assert_eq!(api.requests().len(), at_latch.get().0);
    assert_eq!(api.requests().len(), admin_sent);
}

/// The final shutdown limit of the live harness.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

/// Attaches a delivery task that ends only when released, and sets the flag.
fn held_delivery(reader: &Reader) -> (tokio::sync::oneshot::Sender<()>, Arc<AtomicBool>) {
    let (release, held) = tokio::sync::oneshot::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&finished);
    let mut delivery = Some(tokio::spawn(async move {
        let _ = held.await;
        flag.store(true, Ordering::SeqCst);
    }));
    reader
        .sessions
        .attach_watch_delivery(&reader.session_id, &reader.subscription_id, &mut delivery)
        .unwrap_or_else(|_| panic!("the delivery task must attach"));
    (release, finished)
}

/// Waits until a join of the reader's session has begun, seen in the product
/// registry: the entry is removed before its tasks are awaited. Signals
/// cancellation, so call it only once the watch is already cancelled.
async fn join_start(sessions: &KubernetesSessionStore, session: &str, watch: &str) -> Instant {
    tokio::time::timeout(Duration::from_secs(10), async {
        while sessions.cancel_pod_watch(session, watch).is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the join of the reader session must begin"));
    Instant::now()
}

/// Waits for the deadline report and checks that it came at the limit.
async fn reported_at_the_limit(reports: &RefCell<Vec<Failure>>, start: Instant) {
    tokio::time::timeout(SHUTDOWN_LIMIT + Duration::from_secs(3), async {
        while reports.borrow().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no report of the pending join at its deadline"));
    let after = start.elapsed();
    assert!(
        after >= SHUTDOWN_LIMIT - Duration::from_millis(100)
            && after <= SHUTDOWN_LIMIT + Duration::from_millis(1500),
        "reported after {after:?}"
    );
    assert_eq!(
        *reports.borrow(),
        [Failure {
            step: Step::SocketCommand,
            cause: Cause::Unresolved,
        }]
    );
}

/// Passes without harness code: the start and the deadline of a held join are
/// observable, and the same join completes after release. A join dropped at its
/// deadline cannot be taken up again through the registry.
#[tokio::test]
async fn control_a_held_join_is_observable_and_a_dropped_one_is_lost() {
    let reader_a = reader().await;
    let (release, finished) = held_delivery(&reader_a);
    let (sessions, session) = (&reader_a.sessions, reader_a.session_id.as_str());
    let watch = reader_a.subscription_id.as_str();
    assert_eq!(sessions.cancel_pod_watch(session, watch), Ok(true));
    let reports = RefCell::new(Vec::new());
    let retained = async {
        let mut join = std::pin::pin!(sessions.close(session));
        assert!(
            tokio::time::timeout(SHUTDOWN_LIMIT, &mut join)
                .await
                .is_err()
        );
        reports.borrow_mut().push(Failure {
            step: Step::SocketCommand,
            cause: Cause::Unresolved,
        });
        assert_eq!(join.await, Ok(true));
        assert!(finished.load(Ordering::SeqCst));
    };
    let observer = async {
        let start = join_start(sessions, session, watch).await;
        reported_at_the_limit(&reports, start).await;
        assert!(release.send(()).is_ok());
    };
    tokio::join!(retained, observer);
    reader_a.server.stop().await;

    let reader_b = reader().await;
    let (release, finished) = held_delivery(&reader_b);
    let join = reader_b.sessions.close(&reader_b.session_id);
    assert!(
        tokio::time::timeout(Duration::from_millis(200), join)
            .await
            .is_err()
    );
    assert_eq!(
        reader_b.sessions.close(&reader_b.session_id).await,
        Ok(false)
    );
    assert!(!finished.load(Ordering::SeqCst), "detached, still running");
    assert!(release.send(()).is_ok());
    reader_b.server.stop().await;
}

/// The delivery gate stays closed from the observed start of the join until
/// after the five-second report. The watchdog is separate from that limit.
#[tokio::test]
async fn a_join_pending_at_the_shutdown_limit_is_reported_unresolved_and_retained() {
    let directory = scratch();
    let reset_marker = directory.path().join("reset-ran");
    let again_marker = directory.path().join("again");
    let api = Api::new();
    let latches = Cell::new(0);
    let at_latch = Cell::new((0, 0));
    let reports = RefCell::new(Vec::new());
    let returned = Cell::new(false);
    let run = owned(&api, limits(), async |fixture| {
        fixture.create_watch_pod(WatchPod::Primary).await?;
        let mut reader = reader().await;
        reader.settle(Reconnect::Established).await;
        let (release, finished) = held_delivery(&reader);
        let server = &reader.server;
        let latch = |_| {
            latches.set(latches.get() + 1);
            at_latch.set((api.requests().len(), server.requests().len()));
        };
        let overdue = |failure: &Failure| {
            reports.borrow_mut().push(*failure);
        };
        let admin_sent = api.requests().len();
        let interrupted = async {
            let watch = ReaderWatch {
                overdue: &overdue,
                ..reader.watch(&latch)
            };
            let ended = fixture
                .interrupt_sockets(sh(HANG), sh(marker_script(&reset_marker)), prompt(), watch)
                .await;
            returned.set(true);
            assert!(
                finished.load(Ordering::SeqCst),
                "returned while a reader task was still running"
            );
            ended
        };
        let gate = async {
            while latches.get() == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let start = join_start(
                &reader.sessions,
                &reader.session_id,
                &reader.subscription_id,
            )
            .await;
            reported_at_the_limit(&reports, start).await;
            // Past the report: still pending, and nothing further was started.
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(!returned.get(), "the join was given up at its deadline");
            assert_eq!(latches.get(), 1);
            assert_eq!(reports.borrow().len(), 1);
            assert_eq!(api.requests().len(), admin_sent, "no further API call");
            assert_eq!(
                (api.requests().len(), server.requests().len()),
                at_latch.get()
            );
            assert!(!reset_marker.exists(), "no second command");
            assert!(release.send(()).is_ok());
        };
        let (ended, ()) = tokio::join!(interrupted, gate);
        assert!(ended.is_err());
        assert_eq!(
            reader.receiver.terminal.try_recv(),
            Ok(PodWatchEnd::Stopped)
        );
        // The completed join reopens nothing.
        assert!(
            fixture
                .mark_watch_pod_running(WatchPod::Primary)
                .await
                .is_err()
        );
        assert!(fixture.delete_watch_pod(WatchPod::Primary).await.is_err());
        assert!(fixture.create_watch_pod(WatchPod::Resumed).await.is_err());
        assert!(fixture.remove_list_pods().await.is_err());
        let again = fixture
            .interrupt_sockets(
                sh(marker_script(&again_marker)),
                sh("exit 0"),
                quick(),
                no_reader(&reader.sessions),
            )
            .await;
        assert!(again.is_err());
        reader.server.stop().await;
        ended
    });
    let failure = failed(
        tokio::time::timeout(Duration::from_secs(40), run)
            .await
            .unwrap_or_else(|_| panic!("watchdog: the released join did not end the run")),
    );
    assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
    assert_eq!(api.requests().len(), at_latch.get().0);
    assert!(!reset_marker.exists() && !again_marker.exists());
}

#[tokio::test]
async fn a_successful_command_leaves_the_reader_running() {
    let mut reader = reader().await;
    reader.settle(Reconnect::Established).await;
    let api = Api::new();
    let latches = Cell::new(0);
    let latch = |_| latches.set(latches.get() + 1);
    succeeded(
        owned(&api, limits(), async |fixture| {
            fixture
                .interrupt_sockets(sh(ACTIVE), sh("exit 0"), quick(), reader.watch(&latch))
                .await
        })
        .await,
    );
    assert_eq!(latches.get(), 0, "a certain end never latches");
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

// ---------------------------------------------------------------------------
// Integrated check 12: the reader's dispatch cutoff
// ---------------------------------------------------------------------------

/// The reader is opened with the product's attempt observer and reaches the
/// synthetic server only through a relay that can cut and hold.
///
/// The cut is the gate closure inside `cancel_pod_watch`. The log entry `Cut`
/// is written later, inside the latch, so the interval between the harness's
/// own stop and the closure is not shown to be quiet.
mod cutoff {
    use std::{future::Future, panic::AssertUnwindSafe, pin::pin, task::Waker};

    use bronzepilot::kubernetes::{
        KubernetesError,
        dispatch_observer::{DispatchProbe, ObserverEvent, ObserverLog},
    };
    use futures_util::FutureExt;
    use tokio::{
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream},
        sync::{oneshot, watch as signal},
        task::{JoinHandle, JoinSet},
    };

    use super::*;

    const RELAY_CONNECTIONS: usize = 32;
    const RELAY_HELD_BYTES: usize = 64 * 1024;
    /// Longer than the watcher's 500 ms and 1 s retry delays.
    const BLOCK: Duration = Duration::from_millis(1500);

    #[derive(Clone)]
    struct Controls {
        hold: Arc<AtomicBool>,
        held: Arc<AtomicUsize>,
        cut: signal::Sender<u64>,
        release: signal::Sender<bool>,
    }

    /// A loopback byte relay between the reader and the server.
    struct Relay {
        endpoint: String,
        controls: Controls,
        stop: oneshot::Sender<()>,
        task: JoinHandle<()>,
    }

    impl Relay {
        async fn start(upstream: String) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap_or_else(|_| panic!("the relay must bind"));
            let port = listener
                .local_addr()
                .unwrap_or_else(|_| panic!("the relay needs an address"))
                .port();
            let controls = Controls {
                hold: Arc::default(),
                held: Arc::default(),
                cut: signal::channel(0).0,
                release: signal::channel(false).0,
            };
            let shared = controls.clone();
            let (stop, mut stopped) = oneshot::channel();
            let task = tokio::spawn(async move {
                let mut connections = JoinSet::new();
                for _ in 0..RELAY_CONNECTIONS {
                    let accepted = tokio::select! {
                        _ = &mut stopped => break,
                        accepted = listener.accept() => accepted,
                    };
                    let Ok((client, _)) = accepted else { break };
                    let held = shared.hold.load(Ordering::SeqCst);
                    let cut = shared.cut.subscribe();
                    let release = shared.release.subscribe();
                    let count = Arc::clone(&shared.held);
                    connections.spawn(relay(client, upstream.clone(), held, count, cut, release));
                }
                connections.shutdown().await;
            });
            Self {
                endpoint: format!("https://127.0.0.1:{port}"),
                controls,
                stop,
                task,
            }
        }

        /// Drops every open connection.
        fn cut(&self) {
            self.controls.cut.send_modify(|generation| *generation += 1);
        }

        async fn stop(self) {
            let _ = self.stop.send(());
            self.task
                .await
                .unwrap_or_else(|_| panic!("the relay must not panic"));
        }
    }

    /// Copies both ways. A holding connection keeps back whatever the reader
    /// sends once the server has spoken, until release, even if the reader has
    /// closed by then.
    async fn relay(
        mut client: TcpStream,
        upstream: String,
        mut holding: bool,
        count: Arc<AtomicUsize>,
        mut cut: signal::Receiver<u64>,
        mut release: signal::Receiver<bool>,
    ) {
        let Ok(mut server) = TcpStream::connect(upstream).await else {
            return;
        };
        let (mut from_client, mut to_client) = client.split();
        let (mut from_server, mut to_server) = server.split();
        let (mut up, mut down) = ([0; 4096], [0; 4096]);
        let mut held = Vec::new();
        let (mut spoken, mut client_open) = (false, true);
        loop {
            tokio::select! {
                _ = cut.changed() => break,
                _ = async { release.wait_for(|released| *released).await.is_ok() }, if holding => {
                    holding = false;
                    if to_server.write_all(&held).await.is_err() {
                        break;
                    }
                }
                read = from_client.read(&mut up), if client_open => match read {
                    Ok(0) | Err(_) => {
                        client_open = false;
                        if !holding {
                            let _ = to_server.shutdown().await;
                        }
                    }
                    Ok(size) if holding && spoken => {
                        if held.len() + size > RELAY_HELD_BYTES {
                            break;
                        }
                        held.extend_from_slice(&up[..size]);
                        count.fetch_add(size, Ordering::SeqCst);
                    }
                    Ok(size) => {
                        if to_server.write_all(&up[..size]).await.is_err() {
                            break;
                        }
                    }
                },
                read = from_server.read(&mut down) => match read {
                    Ok(0) | Err(_) => break,
                    Ok(size) => {
                        spoken = true;
                        // A closed reader must not end a held connection.
                        if client_open && to_client.write_all(&down[..size]).await.is_err() {
                            client_open = false;
                        }
                    }
                },
            }
        }
    }

    /// The watch attempt numbers the server received. Every request has one.
    fn received(server: &SyntheticApiserver) -> Vec<u64> {
        server
            .requests()
            .iter()
            .map(|request| {
                request
                    .path
                    .split(['?', '&'])
                    .find_map(|part| part.strip_prefix("attempt="))
                    .and_then(|number| number.parse().ok())
                    .unwrap_or_else(|| panic!("a reader request without an attempt number"))
            })
            .collect()
    }

    /// The success rule of one cut, judged on attempt numbers, never on time or
    /// totals.
    fn rules(
        events: &[ObserverEvent],
        probe: DispatchProbe,
        received: &[u64],
    ) -> Result<(), &'static str> {
        let cuts = events.iter().filter(|e| **e == ObserverEvent::Cut).count();
        if cuts != 1 {
            return Err("not exactly one cut");
        }
        if !probe.closed {
            return Err("the gate was open at the latch");
        }
        let cut = events
            .iter()
            .position(|e| *e == ObserverEvent::Cut)
            .unwrap_or_default();
        if events[cut..]
            .iter()
            .any(|e| matches!(e, ObserverEvent::Call(_) | ObserverEvent::Poll(_)))
        {
            return Err("a call or poll after the cut");
        }
        let mut unmatched = Vec::new();
        for event in &events[..cut] {
            if let ObserverEvent::Call(number) = event {
                if unmatched.contains(number) {
                    return Err("an attempt number used twice");
                }
                unmatched.push(*number);
            }
        }
        if probe.attempts_started != unmatched.len() as u64 {
            return Err("the gate and the log count different attempts");
        }
        for number in received {
            let Some(index) = unmatched.iter().position(|call| call == number) else {
                return Err("a received request without its own call");
            };
            unmatched.swap_remove(index);
        }
        Ok(())
    }

    #[test]
    fn a_the_rules_refuse_each_handwritten_violation() {
        use ObserverEvent::{Call, Cut, Headers, Poll};
        let probe = |closed, attempts_started| DispatchProbe {
            closed,
            attempts_started,
        };
        let clean = [Call(1), Poll(1), Headers(1), Call(2), Poll(2), Cut];
        assert_eq!(rules(&clean, probe(true, 2), &[1, 2]), Ok(()));
        // A call that never arrived is allowed.
        assert_eq!(rules(&clean, probe(true, 2), &[1]), Ok(()));
        for (case, events, probe, received) in [
            (
                "call after",
                vec![Call(1), Cut, Call(2)],
                probe(true, 2),
                vec![1],
            ),
            (
                "poll after",
                vec![Call(1), Cut, Poll(1)],
                probe(true, 1),
                vec![1],
            ),
            ("no call", vec![Call(1), Cut], probe(true, 1), vec![2]),
            (
                "twice",
                vec![Call(1), Call(2), Cut],
                probe(true, 2),
                vec![1, 1],
            ),
            (
                "same number",
                vec![Call(1), Call(1), Cut],
                probe(true, 2),
                vec![1],
            ),
            ("count", vec![Call(1), Cut], probe(true, 2), vec![1]),
            ("open gate", vec![Call(1), Cut], probe(false, 1), vec![1]),
            ("no cut", vec![Call(1)], probe(true, 1), vec![1]),
            ("two cuts", vec![Call(1), Cut, Cut], probe(true, 1), vec![1]),
        ] {
            assert!(rules(&events, probe, &received).is_err(), "{case}");
        }
    }

    struct Observed {
        reader: Reader,
        relay: Relay,
        log: ObserverLog,
    }

    impl Observed {
        fn probe(&self) -> Option<DispatchProbe> {
            self.reader
                .sessions
                .dispatch_probe(&self.reader.session_id, &self.reader.subscription_id)
                .ok()
        }

        async fn stop(self) {
            self.reader.server.stop().await;
            self.relay.stop().await;
        }
    }

    /// `reader()`, observed and behind the relay.
    async fn observed() -> Observed {
        observed_from(false).await
    }

    /// A reader refused twice with 503, now inside the watcher's 1 s delay. The
    /// server refuses from the start: on two workers the reconnect after a first
    /// stream can overtake a later change of its answers.
    async fn backing_off() -> Observed {
        let observed = observed_from(true).await;
        let server = &observed.reader.server;
        let sent = async |count| {
            tokio::time::timeout(Duration::from_secs(10), async {
                while server.requests().len() < count {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("the reader must have sent {count} requests"));
        };
        sent(1).await;
        let first = Instant::now();
        sent(2).await;
        assert!(
            first.elapsed() >= Duration::from_millis(450),
            "500 ms delay"
        );
        tokio::time::timeout(Duration::from_secs(10), async {
            while server.active_connections() > 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the refused connection must close"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(server.requests().len(), 2);
        observed
    }

    async fn observed_from(refusing: bool) -> Observed {
        let server = SyntheticApiserver::start()
            .await
            .unwrap_or_else(|_| panic!("the loopback server must start"));
        if refusing {
            server.set_response(SyntheticResponse::EmptyList);
            server.set_transient_failures(32);
        } else {
            server.set_response(SyntheticResponse::ClosingWatch);
        }
        let upstream = server.endpoint().trim_start_matches("https://").to_owned();
        let relay = Relay::start(upstream).await;
        let kubeconfig = server
            .kubeconfig("synthetic", "synthetic")
            .replace(server.endpoint(), &relay.endpoint)
            .into_bytes();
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
        let log = ObserverLog::new();
        let sessions = KubernetesSessionStore::new();
        let session_id = sessions
            .open_observed(&credential, log.clone())
            .unwrap_or_else(|_| panic!("the observed session must open"))
            .session_id;
        let subscription_id = sessions
            .start_pod_watch(&session_id, "workloads", None, None)
            .await
            .unwrap_or_else(|_| panic!("the watch must start"));
        let receiver = sessions
            .take_pod_watch_receiver(&session_id, &subscription_id)
            .unwrap_or_else(|_| panic!("the receiver must be available"));
        let reader = Reader {
            server,
            sessions,
            session_id,
            subscription_id,
            receiver,
        };
        Observed { reader, relay, log }
    }

    /// Why cancellation cannot succeed.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Broken {
        Nothing,
        UnknownWatch,
        ClosedSession,
        Registry,
    }

    /// `start_pod_watch` spawns under the registry lock, so polling it once
    /// without a runtime panics there and poisons the registry.
    fn poison(sessions: &KubernetesSessionStore, session: &str) {
        let outcome = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut start =
                        pin!(sessions.start_pod_watch(session, "workloads", None, None));
                    let _ = start.as_mut().poll(&mut Context::from_waker(Waker::noop()));
                })
                .join()
        });
        assert!(outcome.is_err(), "the start must panic");
    }

    /// Test teardown where no join is possible: drops the actual receiver while
    /// the transports are still up and waits for the producer's end report.
    ///
    /// The report is not a join. It shows that the producer reached its end, not
    /// that the task, its delivery or its connections are gone; those are left
    /// to the test runtime.
    ///
    /// The reader must be settled first. A producer that still has an event to
    /// queue can find the queue closed and end with `QueueOverflow`.
    async fn retire(observed: Observed) {
        let Observed { reader, relay, log } = observed;
        let Reader {
            server,
            sessions,
            mut receiver,
            ..
        } = reader;
        let mut terminal = std::mem::replace(&mut receiver.terminal, oneshot::channel().1);
        assert_eq!(
            terminal.try_recv(),
            Err(oneshot::error::TryRecvError::Empty),
            "the producer still runs while the receiver is held"
        );
        drop(receiver);
        let end = tokio::time::timeout(Duration::from_secs(5), terminal)
            .await
            .unwrap_or_else(|_| panic!("the producer must end once its receiver is dropped"));
        assert_eq!(end, Ok(PodWatchEnd::Stopped));
        let calls = |log: &ObserverLog| {
            log.events()
                .iter()
                .filter(|e| matches!(e, ObserverEvent::Call(_) | ObserverEvent::Poll(_)))
                .count()
        };
        let ended = calls(&log);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(calls(&log), ended, "no call or poll after the end");
        server.stop().await;
        relay.stop().await;
        drop(sessions);
    }

    fn assert_unresolved(api: &Api, failure: &RunFailure, admin_sent: usize) {
        assert_eq!(failure.run.map(|f| f.cause), Some(Cause::Unresolved));
        assert_eq!(failure.cleanup.map(|f| f.cause), Some(Cause::Unresolved));
        assert!(
            failure
                .remaining
                .iter()
                .any(|entry| entry == "Namespace/bronzepilot-list-probe"),
            "{failure}"
        );
        assert_eq!(api.requests().len(), admin_sent, "no further API request");
        assert!(api.exists("/api/v1/namespaces/bronzepilot-list-probe"));
    }

    struct Ran {
        cutoffs: Vec<ReaderCutoff>,
        probe: Option<DispatchProbe>,
        events: Vec<ObserverEvent>,
        received: Vec<u64>,
        /// The watch's end, read as soon as the call returned.
        end: Option<PodWatchEnd>,
    }

    impl Ran {
        fn called_after_cut(&self) -> bool {
            self.events
                .iter()
                .skip_while(|e| **e != ObserverEvent::Cut)
                .any(|e| matches!(e, ObserverEvent::Call(_)))
        }

        fn assert_closed(&self, case: &str) {
            assert_eq!(self.cutoffs, [ReaderCutoff::Closed], "{case}");
            let probe = self.probe.unwrap_or_else(|| panic!("{case}: no probe"));
            assert_eq!(rules(&self.events, probe, &self.received), Ok(()), "{case}");
            assert_eq!(self.end, Some(PodWatchEnd::Stopped), "{case}: not joined");
        }
    }

    /// One uncertain command. Inside the latch the cut is logged, the gate is
    /// probed, the stream is cut and the harness thread blocks past the retry.
    async fn latched_run(state: Reconnect, second: bool, broken: Broken) -> Ran {
        let case = format!("{state:?}, second {second}, {broken:?}");
        let mut observed = if matches!(state, Reconnect::BackingOff) {
            backing_off().await
        } else {
            let mut observed = observed().await;
            observed.reader.settle(state).await;
            observed
        };
        match broken {
            Broken::ClosedSession => {
                let id = &observed.reader.session_id;
                assert_eq!(observed.reader.sessions.close(id).await, Ok(true));
            }
            Broken::Registry => poison(&observed.reader.sessions, &observed.reader.session_id),
            Broken::Nothing | Broken::UnknownWatch => {}
        }
        let directory = scratch();
        let marker = directory.path().join("reset-ran");
        let again = directory.path().join("again");
        let (inspect, reset) = if second {
            (
                ACTIVE.to_owned(),
                format!("{}; {HANG}", marker_script(&marker)),
            )
        } else {
            (HANG.to_owned(), marker_script(&marker))
        };
        let api = Api::new();
        let cutoffs = RefCell::new(Vec::new());
        let probe = Cell::new(None);
        let admin_sent = Cell::new(0);
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                let latch = |cutoff| {
                    cutoffs.borrow_mut().push(cutoff);
                    observed.log.cut();
                    probe.set(observed.probe());
                    observed.relay.cut();
                    std::thread::sleep(BLOCK);
                };
                let mut reader = observed.reader.watch(&latch);
                if broken == Broken::UnknownWatch {
                    reader.subscription_id = "kube-watch-unknown";
                }
                admin_sent.set(api.requests().len());
                let ended = fixture
                    .interrupt_sockets(sh(&inspect), sh(&reset), prompt(), reader)
                    .await;
                assert!(ended.is_err(), "{case}");
                let refused = fixture
                    .interrupt_sockets(
                        sh(marker_script(&again)),
                        sh("exit 0"),
                        quick(),
                        no_reader(&observed.reader.sessions),
                    )
                    .await;
                assert!(refused.is_err(), "{case}");
                ended
            })
            .await,
        );
        let end = observed.reader.receiver.terminal.try_recv().ok();
        assert_eq!(marker.exists(), second, "{case}");
        assert!(!again.exists(), "{case}");
        assert_unresolved(&api, &failure, admin_sent.get());
        match broken {
            Broken::Nothing | Broken::UnknownWatch => {
                assert!(end.is_some(), "{case}: not joined");
                let id = &observed.reader.session_id;
                assert_eq!(
                    observed.reader.sessions.close(id).await,
                    Ok(false),
                    "{case}"
                );
            }
            Broken::ClosedSession => {}
            // No join is possible. `retire` ends the producer below.
            Broken::Registry => {
                assert_eq!(
                    observed
                        .reader
                        .sessions
                        .cancel_pod_watch(&observed.reader.session_id, "any"),
                    Err(KubernetesError::RegistryUnavailable)
                );
                assert_eq!(end, None, "no join, so no end at the return");
            }
        }
        // Every request that was sent has arrived.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let ran = Ran {
            cutoffs: cutoffs.into_inner(),
            probe: probe.get(),
            events: observed.log.events(),
            received: received(&observed.reader.server),
            end,
        };
        if broken == Broken::Registry {
            retire(observed).await;
        } else {
            observed.stop().await;
        }
        ran
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn b_a_stream_cut_inside_the_latch_brings_no_new_call() {
        for second in [false, true] {
            latched_run(Reconnect::Established, second, Broken::Nothing)
                .await
                .assert_closed(&format!("second command: {second}"));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn c_a_retry_due_inside_the_latch_is_not_sent() {
        latched_run(Reconnect::BackingOff, false, Broken::Nothing)
            .await
            .assert_closed("backoff");
    }

    /// The control for b and c: without the cut the same setup does send.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn control_f_without_a_cancel_the_same_cut_brings_a_new_call() {
        for state in [Reconnect::Established, Reconnect::BackingOff] {
            let ran = latched_run(state, false, Broken::UnknownWatch).await;
            assert!(ran.called_after_cut(), "{state:?}: {:?}", ran.events);
            let probe = ran.probe.unwrap_or_else(|| panic!("the watch still ran"));
            assert!(!probe.closed, "{state:?}");
            assert!(
                rules(&ran.events, probe, &ran.received).is_err(),
                "{state:?}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn f_an_unknown_watch_is_reported_unproved_and_stays_unresolved() {
        let ran = latched_run(Reconnect::Established, false, Broken::UnknownWatch).await;
        assert_eq!(ran.cutoffs, [ReaderCutoff::Unproved]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn f_a_closed_session_is_reported_unproved() {
        // `latched_run` needs a running watcher to settle, then closes it.
        let ran = latched_run(Reconnect::Established, false, Broken::ClosedSession).await;
        assert_eq!(ran.cutoffs, [ReaderCutoff::Unproved]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn control_f_a_poisoned_registry_refuses_cancel_and_join() {
        let mut observed = observed().await;
        observed.reader.settle(Reconnect::Established).await;
        let reader = &observed.reader;
        poison(&reader.sessions, &reader.session_id);
        assert_eq!(
            reader
                .sessions
                .cancel_pod_watch(&reader.session_id, &reader.subscription_id),
            Err(KubernetesError::RegistryUnavailable)
        );
        assert_eq!(
            reader.sessions.close(&reader.session_id).await,
            Err(KubernetesError::RegistryUnavailable)
        );
        retire(observed).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn f_an_unavailable_registry_is_reported_unproved() {
        let ran = latched_run(Reconnect::Established, false, Broken::Registry).await;
        assert_eq!(ran.cutoffs, [ReaderCutoff::Unproved]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn d_a_request_sent_before_the_cut_and_delivered_late_is_accepted() {
        let mut observed = observed().await;
        observed.reader.settle(Reconnect::Established).await;
        let before = observed.probe().map(|p| p.attempts_started);
        observed.relay.controls.hold.store(true, Ordering::SeqCst);
        observed.relay.cut();
        // Handshake records are under 100 bytes; more means the request.
        tokio::time::timeout(Duration::from_secs(5), async {
            while observed.relay.controls.held.load(Ordering::SeqCst) < 200 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the reader must send a request that is held"));
        let held = observed.probe().map(|p| p.attempts_started);
        assert!(held > before, "a new attempt was made");
        let api = Api::new();
        let cutoffs = RefCell::new(Vec::new());
        let probe = Cell::new(None);
        let admin_sent = Cell::new(0);
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                let latch = |cutoff| {
                    cutoffs.borrow_mut().push(cutoff);
                    observed.log.cut();
                    probe.set(observed.probe());
                };
                admin_sent.set(api.requests().len());
                fixture
                    .interrupt_sockets(
                        sh(HANG),
                        sh("exit 0"),
                        prompt(),
                        observed.reader.watch(&latch),
                    )
                    .await
            })
            .await,
        );
        assert_unresolved(&api, &failure, admin_sent.get());
        let at_return = received(&observed.reader.server);
        assert!(observed.relay.controls.release.send(true).is_ok());
        tokio::time::timeout(Duration::from_secs(5), async {
            while received(&observed.reader.server).len() == at_return.len() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the held request must arrive after release"));
        let ran = Ran {
            cutoffs: cutoffs.into_inner(),
            probe: probe.get(),
            events: observed.log.events(),
            received: received(&observed.reader.server),
            end: observed.reader.receiver.terminal.try_recv().ok(),
        };
        // Its arrival is after the call returned; only its number clears it.
        assert_eq!(ran.received.len(), at_return.len() + 1);
        ran.assert_closed("late arrival");
        observed.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn e_an_overdue_join_stays_pending_and_nothing_is_sent() {
        let mut observed = observed().await;
        observed.reader.settle(Reconnect::Established).await;
        let (release, finished) = held_delivery(&observed.reader);
        let api = Api::new();
        let cutoffs = RefCell::new(Vec::new());
        let probe = Cell::new(None);
        let reports = RefCell::new(Vec::new());
        let admin_sent = Cell::new(0);
        let returned = Cell::new(false);
        let failure = failed(
            owned(&api, limits(), async |fixture| {
                let latch = |cutoff| {
                    cutoffs.borrow_mut().push(cutoff);
                    observed.log.cut();
                    probe.set(observed.probe());
                };
                let overdue = |failure: &Failure| reports.borrow_mut().push(*failure);
                admin_sent.set(api.requests().len());
                let interrupted = async {
                    let reader = ReaderWatch {
                        overdue: &overdue,
                        ..observed.reader.watch(&latch)
                    };
                    let ended = fixture
                        .interrupt_sockets(sh(HANG), sh("exit 0"), prompt(), reader)
                        .await;
                    returned.set(true);
                    assert!(finished.load(Ordering::SeqCst), "returned before the join");
                    ended
                };
                let gate = async {
                    tokio::time::timeout(Duration::from_secs(10), async {
                        while reports.borrow().is_empty() {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    })
                    .await
                    .unwrap_or_else(|_| panic!("no overdue report"));
                    observed.relay.cut();
                    tokio::time::sleep(BLOCK).await;
                    assert!(!returned.get(), "the join was given up");
                    assert!(release.send(()).is_ok());
                };
                tokio::join!(interrupted, gate).0
            })
            .await,
        );
        assert_unresolved(&api, &failure, admin_sent.get());
        assert_eq!(reports.borrow().len(), 1);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let ran = Ran {
            cutoffs: cutoffs.into_inner(),
            probe: probe.get(),
            events: observed.log.events(),
            received: received(&observed.reader.server),
            end: observed.reader.receiver.terminal.try_recv().ok(),
        };
        ran.assert_closed("overdue join");
        observed.stop().await;
    }

    /// What the operating system says about a process ID.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Process {
        /// Running, or ended and not yet reaped.
        Exists,
        /// No such process: it was reaped.
        Gone,
        /// The question could not be answered. Never counts as reaped.
        Unknown,
    }

    /// POSIX `kill -0`, which signals nothing.
    fn process(pid: u32) -> Process {
        let asked = std::process::Command::new("/bin/sh")
            .args(["-c", "kill -0 \"$1\"", "sh", &pid.to_string()])
            .env_clear()
            .env("LC_ALL", "C")
            .output();
        match asked {
            Ok(output) if output.status.success() => Process::Exists,
            Ok(output) if String::from_utf8_lossy(&output.stderr).contains("No such process") => {
                Process::Gone
            }
            _ => Process::Unknown,
        }
    }

    /// The probe on children this test owns: it must see an unreaped one, or it
    /// proves nothing about reaping.
    #[test]
    fn control_the_process_probe_tells_running_unreaped_and_reaped_apart() {
        use std::{io::Read, process::Stdio};
        let spawn = |script| {
            std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap_or_else(|_| panic!("a control child must start"))
        };
        let mut running = spawn("read line");
        assert_eq!(process(running.id()), Process::Exists);
        drop(running.stdin.take());
        assert!(running.wait().is_ok());
        assert_eq!(process(running.id()), Process::Gone);

        let mut ended = spawn("exit 0");
        let mut output = Vec::new();
        let read = ended.stdout.take().map(|mut o| o.read_to_end(&mut output));
        assert!(matches!(read, Some(Ok(_))));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(process(ended.id()), Process::Exists, "ended, not reaped");
        assert!(ended.wait().is_ok());
        assert_eq!(process(ended.id()), Process::Gone);
    }

    /// A command that runs while its directory exists, for 20 s at most. No
    /// cleanup sends a signal: removing the directory ends a left-over one.
    struct Stub(tempfile::TempDir);

    impl Stub {
        fn new() -> Self {
            let directory = scratch();
            std::fs::write(directory.path().join("alive"), [])
                .unwrap_or_else(|_| panic!("the stub needs its run file"));
            Self(directory)
        }

        fn script(&self) -> String {
            format!(
                "cd '{}' || exit 1; echo $$ > pid; i=0; \
                 while [ -e alive ] && [ $i -lt 200 ]; do /bin/sleep 0.1; i=$((i+1)); done",
                self.0.path().display()
            )
        }

        fn process(&self) -> Process {
            std::fs::read_to_string(self.0.path().join("pid"))
                .ok()
                .and_then(|text| text.trim().parse().ok())
                .map_or(Process::Unknown, process)
        }
    }

    const PANIC: &str = "synthetic latch panic";

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn g_a_panic_in_the_latch_still_reaps_and_joins_before_it_comes_through() {
        let mut observed = observed().await;
        observed.reader.settle(Reconnect::Established).await;
        let (release, finished) = held_delivery(&observed.reader);
        let stub = Stub::new();
        let directory = scratch();
        let marker = directory.path().join("reset-ran");
        let inspect = stub.script();
        let at_latch = Cell::new(Process::Unknown);
        let api = Api::new();
        let latched = AtomicBool::new(false);
        let probe = Cell::new(None);
        let admin_sent = Cell::new(0);
        let run = owned(&api, limits(), async |fixture| {
            let latch = |_| {
                observed.log.cut();
                probe.set(observed.probe());
                at_latch.set(stub.process());
                latched.store(true, Ordering::SeqCst);
                panic!("{PANIC}");
            };
            admin_sent.set(api.requests().len());
            fixture
                .interrupt_sockets(
                    sh(&inspect),
                    sh(marker_script(&marker)),
                    quick(),
                    observed.reader.watch(&latch),
                )
                .await
        });
        let caught = async {
            let outcome = AssertUnwindSafe(run).catch_unwind().await;
            (outcome, finished.load(Ordering::SeqCst), stub.process())
        };
        let releaser = async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !latched.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("the latch must run"));
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _ = release.send(());
        };
        let ((outcome, joined, at_panic), ()) = tokio::join!(caught, releaser);
        let payload = match outcome {
            Ok(_) => panic!("the panic must come through"),
            Err(payload) => payload,
        };
        assert_eq!(
            payload.downcast_ref::<String>().map(String::as_str),
            Some(PANIC)
        );
        assert_eq!(at_latch.get(), Process::Exists, "the stub ran at the latch");
        assert_eq!(
            at_panic,
            Process::Gone,
            "the command was not ended and reaped"
        );
        assert!(joined, "the panic came through before the reader join");
        assert_eq!(
            observed.reader.receiver.terminal.try_recv(),
            Ok(PodWatchEnd::Stopped)
        );
        assert!(!marker.exists());
        assert_eq!(api.requests().len(), admin_sent.get(), "no cleanup request");
        assert!(api.exists("/api/v1/namespaces/bronzepilot-list-probe"));
        let probe = probe.get().unwrap_or_else(|| panic!("no probe"));
        let events = observed.log.events();
        assert_eq!(
            rules(&events, probe, &received(&observed.reader.server)),
            Ok(())
        );
        observed.stop().await;
    }
}
