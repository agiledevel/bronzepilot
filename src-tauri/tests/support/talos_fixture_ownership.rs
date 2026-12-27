//! Actions, observations and reports of the live Talos stream cases (#40).
//!
//! The case runners act only through [`CaseWorld`]. The owner of cleanup duties
//! lives in this module, outside the driven future. Signatures and types are
//! the locked contract of `talos_stream_contract.rs`.
//!
//! The runner timestamps queue receipt during work waits. Before dispatching
//! CONT for recovery evidence, it checks both inputs after verifying the
//! stopped instance. The synchronous boundary relies on the current-thread
//! test runtime and synchronous signal delivery. Receipt establishes neither
//! helper-pipe arrival nor when the worker produced a projection.

use std::{
    collections::BTreeMap,
    future::{Future, pending},
    panic::{AssertUnwindSafe, catch_unwind},
    time::Duration,
};

use bronzepilot::contracts::{TalosProbeEventDto, TalosProbeState};
use futures_util::FutureExt;
use serde::Serialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout, timeout_at},
};

use super::evidence::{self, End, Ended, Judged, MAX_EVENTS, Received, Timeline, Verdict};

/// Prefix of the one report line each run prints.
pub const REPORT_PREFIX: &str = "talos-stream-report ";

/// Largest report payload after the prefix.
pub const MAX_REPORT_BYTES: usize = 1024;

/// The five live stream cases.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Case {
    /// Suspension held until exhaustion.
    StallExhaustion,
    /// Suspension resumed after the stale marker.
    StallResume,
    /// Undisturbed stream.
    Idle,
    /// Worker reboot.
    Reboot,
    /// Cancellation during reconnect.
    Cancellation,
}

/// Where a run was when it got its verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Before the first action.
    Preflight,
    /// While actions and observations ran.
    Work,
    /// While the evidence was judged.
    Judge,
    /// While cleanup ran.
    Cleanup,
}

/// Safe cause tokens. No server text, address or PID ever enters a report.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// Nothing to report.
    None,
    /// The work timer fired.
    WorkTimeout,
    /// The driven work panicked.
    WorkPanicked,
    /// An action reported failure.
    ActionFailed,
    /// No stale marker arrived in time.
    MarkerMissing,
    /// The stream result contradicts the criterion.
    BadResult,
    /// No attempt observation exists.
    AttemptsUnobserved,
    /// The outage supports no expectation.
    UnclearOutage,
    /// Zero or several matching worker processes.
    IdentityMismatch,
    /// The worker was stopped before the case began.
    AlreadyStopped,
    /// The recorded PID or start time no longer matches.
    IdentityChanged,
    /// A stop command never returned; it could still act.
    StopCommandPending,
    /// A resume command never returned.
    ResumeCommandPending,
    /// A resume command failed.
    ResumeFailed,
    /// The worker is still stopped after the resume.
    ResumeUnconfirmed,
    /// The reboot child was not observed to exit.
    RebootClientRunning,
    /// The reboot child reported failure.
    RebootFailed,
    /// The stream service did not shut down in time.
    StreamShutdownTimeout,
    /// A probe service did not shut down in time.
    ProbeShutdownTimeout,
    /// No probe started after the reboot child exited, or after the resume,
    /// saw the worker running.
    WorkerNotRunning,
    /// Signals cannot be bound to one process instance.
    SignalsUnbound,
}

/// Whether every cleanup duty was confirmed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupState {
    /// Every duty was confirmed.
    Resolved,
    /// At least one duty was not; no repeat and no later case may start.
    Unresolved,
}

/// Cleanup result with at most six failures.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Cleanup {
    /// Overall state.
    pub state: CleanupState,
    /// Every cleanup failure.
    pub failures: Vec<Cause>,
}

/// One run's report.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RunReport {
    /// Case that ran.
    pub case: Case,
    /// Run number starting at 1.
    pub run: u8,
    /// Verdict of this run.
    pub verdict: Verdict,
    /// Stage of the verdict.
    pub stage: Stage,
    /// First failure.
    pub cause: Cause,
    /// Cleanup result.
    pub cleanup: Cleanup,
    /// Whole milliseconds by name, including `scheduling_delay`.
    pub millis: BTreeMap<String, u64>,
}

/// Renders the prefixed, bounded JSON line.
pub fn report_line(report: &RunReport) -> String {
    let mut bounded = report.clone();
    bounded.cleanup.failures.truncate(6);
    bounded.millis.retain(|name, _| {
        matches!(
            name.as_str(),
            "marker" | "terminal" | "replacement" | "interrupt_to_marker" | "scheduling_delay"
        )
    });
    let payload = serde_json::to_string(&bounded)
        .unwrap_or_else(|_| panic!("the fixed report fields must serialize"));
    assert!(
        payload.len() <= MAX_REPORT_BYTES,
        "fixed report exceeds its bound"
    );
    format!("{REPORT_PREFIX}{payload}")
}

/// One process matching the fixture worker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkerProcess {
    /// Process identifier.
    pub pid: u32,
    /// Kernel start time, which tells a reused PID apart.
    pub start_time: u64,
    /// Whether the process is stopped.
    pub stopped: bool,
}

/// The fixed answers a preflight may depend on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capabilities {
    /// Reconnect attempts and backoffs can be observed.
    pub observes_attempts: bool,
    /// Signals can be bound to one process instance.
    pub binds_signals: bool,
}

/// Signals the harness may send.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Signal {
    /// SIGSTOP.
    Stop,
    /// SIGCONT.
    Continue,
}

/// A started reboot command. Its standard output is discarded.
pub struct RebootChild {
    /// Standard error, drained until the child exits.
    pub stderr: Box<dyn AsyncRead + Send + Unpin>,
    /// Resolves only when the exit is observed; `true` means success. `false`
    /// without a child means that none could be started. A failed wait drops
    /// the sender.
    pub exited: oneshot::Receiver<bool>,
}

/// Sends the exit that a wait observed: its success, or nothing when the wait
/// failed, which closes the channel.
pub fn report_exit(waited: std::io::Result<bool>, exited: oneshot::Sender<bool>) {
    if let Ok(success) = waited {
        let _ = exited.send(success);
    }
}

/// Waits for the reboot command through `wait` and reports it with
/// [`report_exit`]. Once the receiver of `exited` is gone, `wait` is dropped and
/// this returns. Dropping `wait` gives no authority to terminate the child.
pub async fn watch_exit(
    wait: impl Future<Output = std::io::Result<bool>>,
    mut exited: oneshot::Sender<bool>,
) {
    tokio::select! {
        biased;
        () = exited.closed() => {}
        waited = wait => report_exit(waited, exited),
    }
}

/// A started stream.
pub struct StreamHandle {
    /// Projections as delivered.
    pub events: mpsc::UnboundedReceiver<TalosProbeEventDto>,
    /// Resolves when the stream ends.
    pub end: oneshot::Receiver<End>,
}

/// Result of one independent probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Probe {
    /// A fresh snapshot was received.
    pub fresh: bool,
    /// That snapshot says the worker is running.
    pub running: bool,
}

/// An observation from inside the reconnect policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observed {
    /// An attempt was entered; times are earliest and latest bounds.
    AttemptStarted {
        /// Start bounds.
        started: (Instant, Instant),
        /// Deadline bounds, if known.
        deadline: Option<(Instant, Instant)>,
    },
    /// The latest attempt ended early in failure.
    AttemptFailed {
        /// Failure bounds.
        at: (Instant, Instant),
    },
    /// A backoff was entered.
    BackoffEntered,
    /// The backoff ended.
    BackoffLeft,
}

/// Every effect and observation of a case. Methods start work and return at
/// once, so the runner bounds each wait and nothing blocks a timer.
pub trait CaseWorld: Send + Sync + 'static {
    /// Session that owns the stream.
    fn session_id(&self) -> String;
    /// Processes matching the fixture worker now.
    fn worker_processes(&self) -> Vec<WorkerProcess>;
    /// Whether [`start_signal`](Self::start_signal) meets both conditions:
    /// delivery is bound to the matched instance with no gap in which another
    /// process can take its PID, and once the call has returned or was
    /// abandoned that signal can no longer land. Without it, the stall cases
    /// are `pending` before any action.
    fn binds_signals(&self) -> bool;
    /// Starts a signal command for the matched `target` instance. It delivers to
    /// exactly that instance or to nobody, and resolves `false` in the second
    /// case. Dropping the receiver abandons the command: a signal not yet
    /// delivered is then withdrawn. [`Signal::Continue`] is delivered or
    /// refused before this call returns, so a resume whose receiver is dropped
    /// at once still takes effect. A
    /// panic here leaves no command outstanding, although the signal may already
    /// have been delivered.
    fn start_signal(&self, target: WorkerProcess, signal: Signal) -> oneshot::Receiver<bool>;
    /// Starts the allowlisted reboot command.
    fn start_reboot(&self) -> RebootChild;
    /// Starts the stream under test.
    fn start_stream(&self) -> StreamHandle;
    /// Requests cancellation of the stream; false if it owns none.
    fn stop_stream(&self) -> bool;
    /// Shuts the stream service down.
    fn shutdown_stream(&self) -> oneshot::Receiver<()>;
    /// Starts one probe on its own service.
    fn start_probe(&self) -> oneshot::Receiver<Probe>;
    /// Shuts the latest probe service down.
    fn shutdown_probe(&self) -> oneshot::Receiver<()>;
    /// Holds the driven work. It is awaited once per run, inside that work: right
    /// after SIGSTOP or the reboot, or after the first projection when the case
    /// is idle. The work has no limit of its own for it and nothing else in the
    /// work proceeds before it resolves; only the work timer may abandon it.
    /// The live adapter resolves it at once.
    fn work_gate(&self) -> oneshot::Receiver<()>;
    /// Attempt and backoff observations, or `None` if nothing can observe them.
    fn observe_attempts(&self) -> Option<mpsc::UnboundedReceiver<Observed>>;
}

const SIGNAL_LIMIT: Duration = Duration::from_secs(2);
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy)]
enum ResumeDuty {
    None,
    Owed(WorkerProcess),
    Sent,
    Confirmed,
    Failed(Cause),
}

/// Holds duties outside the timed work, including any STOP that could still land.
struct CaseOwner<'a> {
    world: &'a dyn CaseWorld,
    stop: Option<oneshot::Receiver<bool>>,
    resume: ResumeDuty,
    stop_unconfirmed: bool,
    stream_started: bool,
    reboot: Option<OwnedReboot>,
    probe: ProbeDuty,
    last_probe_start: &'a mut Option<Instant>,
    release_failure: Option<Cause>,
    scheduling_delay: Duration,
}

impl CaseOwner<'_> {
    fn matching(&self, expected: WorkerProcess) -> Result<WorkerProcess, Cause> {
        match self.world.worker_processes().as_slice() {
            [current]
                if current.pid == expected.pid && current.start_time == expected.start_time =>
            {
                Ok(*current)
            }
            _ => Err(Cause::IdentityChanged),
        }
    }

    async fn suspend(&mut self) -> Result<(Instant, WorkerProcess), Cause> {
        let workers = self.world.worker_processes();
        let [worker] = workers.as_slice() else {
            return Err(Cause::IdentityMismatch);
        };
        let worker = self.matching(*worker)?;
        if worker.stopped {
            return Err(Cause::AlreadyStopped);
        }
        self.resume = ResumeDuty::Owed(worker);
        let at = Instant::now();
        let stop = self
            .stop
            .insert(self.world.start_signal(worker, Signal::Stop));
        let delivered = match timeout(SIGNAL_LIMIT, stop).await {
            Ok(reply) => {
                drop(self.stop.take());
                if reply.is_err() {
                    self.stop_unconfirmed = true;
                }
                reply.map_err(|_| Cause::StopCommandPending)?
            }
            Err(_) => return Err(Cause::StopCommandPending),
        };
        if !delivered {
            return Err(Cause::ActionFailed);
        }
        self.wait_for_state(worker, true, Cause::ActionFailed)
            .await?;
        Ok((at, worker))
    }

    async fn wait_for_state(
        &self,
        worker: WorkerProcess,
        stopped: bool,
        missed: Cause,
    ) -> Result<(), Cause> {
        let deadline = Instant::now() + SIGNAL_LIMIT;
        loop {
            let now = Instant::now();
            let matches = self.matching(worker)?.stopped == stopped;
            if matches && Instant::now() <= deadline {
                return Ok(());
            }
            if now >= deadline {
                return Err(missed);
            }
            sleep_until(deadline.min(now + Duration::from_millis(100))).await;
        }
    }

    async fn resume_worker(&mut self, mut stream: Option<&mut Capture>) -> Result<Instant, Cause> {
        let ResumeDuty::Owed(worker) = self.resume else {
            return Err(Cause::ResumeUnconfirmed);
        };
        let worker = self.matching(worker)?;
        if let Some(capture) = stream.as_mut() {
            if !worker.stopped {
                return Err(Cause::BadResult);
            }
            capture.check_resume_boundary()?;
        }
        // Keep identity validation, both queue checks and dispatch in one poll.
        self.resume = ResumeDuty::Sent;
        let at = Instant::now();
        let command = self.world.start_signal(worker, Signal::Continue);
        let confirmation = async {
            match timeout(SIGNAL_LIMIT, command).await {
                Ok(Ok(true)) => {
                    self.wait_for_state(worker, false, Cause::ResumeUnconfirmed)
                        .await
                }
                Ok(Ok(false)) => Err(Cause::ResumeFailed),
                _ => Err(Cause::ResumeCommandPending),
            }
        };
        let result = match stream {
            Some(capture) => capture.during(confirmation).await?,
            None => confirmation.await,
        };
        self.resume = match result {
            Ok(()) => ResumeDuty::Confirmed,
            Err(cause) => ResumeDuty::Failed(cause),
        };
        result.map(|()| at)
    }

    async fn recover_worker(&mut self, deadline: Instant) -> Vec<Cause> {
        let mut failures = Vec::new();
        if let Some(command) = self.stop.as_mut() {
            let settled = timeout_at(deadline - Duration::from_secs(30), command).await;
            // Withdraw any undelivered STOP before dispatching CONT.
            drop(self.stop.take());
            self.stop_unconfirmed = !matches!(settled, Ok(Ok(_)));
        }
        if self.stop_unconfirmed {
            failures.push(Cause::StopCommandPending);
        }
        if matches!(self.resume, ResumeDuty::Owed(_)) {
            let mut first_panic = true;
            loop {
                match AssertUnwindSafe(self.resume_worker(None))
                    .catch_unwind()
                    .await
                {
                    Ok(Ok(_)) => break,
                    Ok(Err(cause)) => {
                        self.resume = ResumeDuty::Failed(cause);
                        break;
                    }
                    Err(_) => {
                        if first_panic {
                            failures.push(Cause::ResumeUnconfirmed);
                            first_panic = false;
                            if matches!(self.resume, ResumeDuty::Owed(_)) {
                                continue;
                            }
                        }
                        // A check that still panics leaves the duty owed for Drop.
                        return failures;
                    }
                }
            }
        }
        match self.resume {
            ResumeDuty::Confirmed => {
                failures.extend(confirm_running(self.world, deadline, self.last_probe_start).await);
            }
            ResumeDuty::Failed(cause) => failures.push(cause),
            ResumeDuty::Sent => failures.push(Cause::ResumeUnconfirmed),
            ResumeDuty::None | ResumeDuty::Owed(_) => {}
        }
        failures
    }

    async fn cleanup(&mut self, deadline: Instant) -> Vec<Cause> {
        if let Some(reboot) = self.reboot.as_mut() {
            let world = self.world;
            let (mut failures, stream_closed) = tokio::join!(
                async {
                    let mut failures = self.probe.cleanup(world, deadline).await;
                    let reaped = reboot.reap(deadline, &mut failures).await;
                    if reaped
                        && failures
                            .iter()
                            .all(|cause| *cause != Cause::ProbeShutdownTimeout)
                    {
                        failures
                            .extend(confirm_running(world, deadline, self.last_probe_start).await);
                    }
                    failures
                },
                service_closed(deadline, || world.shutdown_stream()),
            );
            if !stream_closed {
                failures.push(Cause::StreamShutdownTimeout);
            }
            return failures;
        }
        let stream = if self.stream_started {
            Some(self.world)
        } else {
            None
        };
        let (mut failures, stream_closed) = tokio::join!(self.recover_worker(deadline), async {
            match stream {
                Some(world) => service_closed(deadline, || world.shutdown_stream()).await,
                None => true,
            }
        });
        if !stream_closed {
            failures.push(Cause::StreamShutdownTimeout);
        }
        failures
    }
}

impl Drop for CaseOwner<'_> {
    fn drop(&mut self) {
        // Withdrawing a pending STOP precedes every emergency CONT.
        drop(self.stop.take());
        if let ResumeDuty::Owed(worker) = self.resume {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if let Ok(worker) = self.matching(worker) {
                    self.resume = ResumeDuty::Sent;
                    drop(self.world.start_signal(worker, Signal::Continue));
                }
            }));
        }
    }
}

async fn service_closed(
    deadline: Instant,
    shutdown: impl FnOnce() -> oneshot::Receiver<()>,
) -> bool {
    let close =
        async { timeout_at(deadline.min(Instant::now() + SHUTDOWN_LIMIT), shutdown()).await };
    matches!(AssertUnwindSafe(close).catch_unwind().await, Ok(Ok(Ok(()))))
}

async fn confirm_running(
    world: &dyn CaseWorld,
    deadline: Instant,
    last_start: &mut Option<Instant>,
) -> Vec<Cause> {
    loop {
        if let Some(last) = *last_start {
            sleep_until(deadline.min(last + PROBE_INTERVAL)).await;
        }
        let started = Instant::now();
        if started >= deadline {
            return vec![Cause::WorkerNotRunning];
        }
        *last_start = Some(started);
        let probe = async {
            timeout_at(
                deadline.min(started + Duration::from_secs(4)),
                world.start_probe(),
            )
            .await
        };
        let result = AssertUnwindSafe(probe).catch_unwind().await;
        let running = matches!(result, Ok(Ok(Ok(probe))) if probe.fresh && probe.running);
        let closed = service_closed(deadline, || world.shutdown_probe()).await;
        if !closed {
            let mut failures = vec![Cause::ProbeShutdownTimeout];
            if !running {
                sleep_until(deadline).await;
                failures.push(Cause::WorkerNotRunning);
            }
            return failures;
        }
        if result.is_err() {
            return vec![Cause::WorkerNotRunning];
        }
        if running {
            return Vec::new();
        }
    }
}

struct Capture {
    handle: StreamHandle,
    origin: Instant,
    events: Vec<Received>,
    advanced: usize,
    end: Option<Ended>,
    projections_open: bool,
    reboot: bool,
    projection_cutoff: Option<Duration>,
}

impl Capture {
    fn timeline<'a>(&'a self, session_id: &'a str) -> Timeline<'a> {
        Timeline {
            session_id,
            events: &self.events,
            end: self.end.as_ref(),
        }
    }

    async fn receive(&mut self) -> Result<(), Cause> {
        loop {
            tokio::select! {
                biased;
                projected = self.handle.events.recv(), if self.projections_open => {
                    let Some(event) = projected else {
                        self.projections_open = false;
                        continue;
                    };
                    let at = self.origin.elapsed();
                    if self.projection_cutoff.is_some_and(|cutoff| at > cutoff) {
                        return Ok(());
                    }
                    if self.events.len() >= MAX_EVENTS {
                        return Err(Cause::BadResult);
                    }
                    if self.reboot && event.state == TalosProbeState::Stale {
                        self.projection_cutoff.get_or_insert(at + REBOOT_HORIZON);
                    }
                    self.events.push(Received { at, event });
                    return Ok(());
                }
                ended = &mut self.handle.end, if self.end.is_none() => {
                    self.end = Some(Ended {
                        at: self.origin.elapsed(),
                        end: ended.map_err(|_| Cause::BadResult)?,
                    });
                    return Ok(());
                }
                else => return pending().await,
            }
        }
    }

    async fn during<F: Future>(&mut self, work: F) -> Result<F::Output, Cause> {
        tokio::pin!(work);
        loop {
            tokio::select! {
                biased;
                result = self.receive() => result?,
                result = &mut work => return Ok(result),
            }
        }
    }

    async fn advance(&mut self, deadline: Instant, delay: &mut Duration) -> Result<bool, Cause> {
        loop {
            if self.advanced < self.events.len() {
                self.advanced += 1;
                return Ok(true);
            }
            if self.end.is_some() {
                return Ok(false);
            }
            tokio::select! {
                biased;
                result = self.receive() => result?,
                () = sleep_until(deadline) => {
                    *delay = (*delay).max(Instant::now().saturating_duration_since(deadline));
                    return Ok(false);
                }
            }
        }
    }

    fn check_resume_boundary(&mut self) -> Result<(), Cause> {
        let projection = self.handle.events.try_recv();
        let ended = self.end.is_some()
            || !matches!(
                self.handle.end.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            );
        if self.advanced != self.events.len()
            || !matches!(projection, Err(mpsc::error::TryRecvError::Empty))
            || ended
        {
            return Err(Cause::BadResult);
        }
        Ok(())
    }

    async fn release_reboot(&mut self, world: &dyn CaseWorld) -> Result<(), Cause> {
        // This receiver describes the actual stream, even after evidence freezes.
        if self.end.is_some()
            || !matches!(
                self.handle.end.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            )
        {
            return Err(Cause::ActionFailed);
        }
        let limit = Instant::now() + Duration::from_secs(5);
        if !world.stop_stream() {
            return Err(Cause::ActionFailed);
        }
        match timeout_at(limit + TICK, &mut self.handle.end).await {
            Ok(Ok(End::Clean | End::Cancelled)) if Instant::now() <= limit => Ok(()),
            _ => Err(Cause::BadResult),
        }
    }

    async fn stop(&mut self, owner: &mut CaseOwner<'_>) -> Result<(), Cause> {
        let requested = self.origin.elapsed();
        if !owner.world.stop_stream() {
            return Err(Cause::ActionFailed);
        }
        let limit = requested + Duration::from_secs(5);
        while self
            .advance(self.origin + limit, &mut owner.scheduling_delay)
            .await?
        {}
        match self.end.as_ref() {
            Some(Ended {
                at,
                end: End::Cancelled | End::Clean,
            }) if *at <= limit => Ok(()),
            _ => Err(Cause::BadResult),
        }
    }
}

async fn work(
    owner: &mut CaseOwner<'_>,
    case: Case,
    observations: Option<mpsc::UnboundedReceiver<Observed>>,
) -> Result<Judged, Cause> {
    let origin = Instant::now();
    let session_id = owner.world.session_id();
    owner.stream_started = true;
    let mut stream = Capture {
        handle: owner.world.start_stream(),
        origin,
        events: Vec::new(),
        advanced: 0,
        end: None,
        projections_open: true,
        reboot: case == Case::Reboot,
        projection_cutoff: None,
    };
    stream
        .advance(
            origin + Duration::from_secs(30),
            &mut owner.scheduling_delay,
        )
        .await?;
    let first = stream.events.first().ok_or(Cause::BadResult)?;
    if first.at > Duration::from_secs(30) || !evidence::initial(&first.event, &session_id) {
        return Err(Cause::BadResult);
    }
    if let Some(observations) = observations {
        return reboot_work(owner, &mut stream, &session_id, observations, case).await;
    }
    let mut current = first.at;
    if case == Case::Idle {
        stream
            .during(owner.world.work_gate())
            .await?
            .map_err(|_| Cause::ActionFailed)?;
        let until = current + Duration::from_secs(65);
        while stream
            .advance(origin + until, &mut owner.scheduling_delay)
            .await?
        {}
        let verdict = evidence::judge_idle(stream.timeline(&session_id), until);
        if verdict != Verdict::Failed {
            stream.stop(owner).await?;
        }
        return Ok(Judged {
            verdict,
            millis: BTreeMap::new(),
        });
    }

    let (interrupted, worker) = stream.during(owner.suspend()).await??;
    stream
        .during(owner.world.work_gate())
        .await?
        .map_err(|_| Cause::ActionFailed)?;
    loop {
        let limit = current + Duration::from_secs(50);
        if !stream
            .advance(origin + limit, &mut owner.scheduling_delay)
            .await?
        {
            return Err(if stream.end.is_some() {
                Cause::BadResult
            } else {
                Cause::MarkerMissing
            });
        }
        let event = &stream.events[stream.advanced - 1];
        if event.at > limit {
            return Err(Cause::MarkerMissing);
        }
        if event.event.state == TalosProbeState::Stale {
            break;
        }
        current = event.at;
    }
    if case == Case::StallResume {
        let resumed = owner.resume_worker(Some(&mut stream)).await?;
        stream
            .advance(
                resumed + Duration::from_secs(20),
                &mut owner.scheduling_delay,
            )
            .await?;
        let judged = evidence::judge_resume(
            stream.timeline(&session_id),
            interrupted - origin,
            resumed - origin,
        );
        if judged.verdict != Verdict::Failed {
            stream.stop(owner).await?;
        }
        Ok(judged)
    } else {
        let limit = origin + current + Duration::from_secs(97);
        while stream.advance(limit, &mut owner.scheduling_delay).await? {}
        if !owner.matching(worker)?.stopped {
            return Err(Cause::BadResult);
        }
        Ok(evidence::judge_exhaustion(
            stream.timeline(&session_id),
            interrupted - origin,
        ))
    }
}

/// Decides whether the evidence required by this case can be gathered.
pub(super) fn preflight(case: Case, capabilities: Capabilities) -> Option<RunReport> {
    let cause = match case {
        Case::StallExhaustion | Case::StallResume if !capabilities.binds_signals => {
            Cause::SignalsUnbound
        }
        Case::Reboot | Case::Cancellation if !capabilities.observes_attempts => {
            Cause::AttemptsUnobserved
        }
        _ => return None,
    };
    Some(RunReport {
        case,
        run: 1,
        verdict: Verdict::Pending,
        stage: Stage::Preflight,
        cause,
        cleanup: Cleanup {
            state: CleanupState::Resolved,
            failures: Vec::new(),
        },
        millis: BTreeMap::new(),
    })
}

/// Drives the approved synthetic cases with separate work and cleanup limits.
pub(super) async fn run(world: &dyn CaseWorld, case: Case, started: Instant) -> Vec<RunReport> {
    let mut reports: Vec<RunReport> = Vec::new();
    // Only the probe schedule crosses run boundaries. Evidence stays in its run.
    let mut last_probe_start = None;
    for number in 1..=3 {
        if started.elapsed() > Duration::from_secs(1_200) {
            if let Some(last) = reports.last_mut() {
                last.verdict = Verdict::Failed;
            } else {
                reports.push(RunReport {
                    case,
                    run: 1,
                    verdict: Verdict::Failed,
                    stage: Stage::Preflight,
                    cause: Cause::WorkTimeout,
                    cleanup: Cleanup {
                        state: CleanupState::Resolved,
                        failures: Vec::new(),
                    },
                    millis: BTreeMap::new(),
                });
            }
            break;
        }
        let mut report = run_once(world, case, &mut last_probe_start).await;
        report.run = number;
        let repeat =
            report.verdict == Verdict::Unclear && report.cleanup.state == CleanupState::Resolved;
        if repeat && number == 3 {
            report.verdict = Verdict::Failed;
        }
        reports.push(report);
        if !repeat {
            break;
        }
    }
    reports
}

async fn run_once(
    world: &dyn CaseWorld,
    case: Case,
    last_probe_start: &mut Option<Instant>,
) -> RunReport {
    let mut owner = CaseOwner {
        world,
        stop: None,
        resume: ResumeDuty::None,
        stop_unconfirmed: false,
        stream_started: false,
        reboot: None,
        probe: ProbeDuty::Idle,
        last_probe_start,
        release_failure: None,
        scheduling_delay: Duration::ZERO,
    };
    let (work_limit, cleanup_limit) = match case {
        Case::Idle => (105, 15),
        Case::Reboot | Case::Cancellation => (270, 330),
        _ => (140, 280),
    };
    let driven = AssertUnwindSafe(async {
        let observations = if matches!(case, Case::Reboot | Case::Cancellation) {
            world.observe_attempts()
        } else {
            None
        };
        let capabilities = Capabilities {
            observes_attempts: observations.is_some(),
            binds_signals: matches!(case, Case::StallExhaustion | Case::StallResume)
                && world.binds_signals(),
        };
        if let Some(report) = preflight(case, capabilities) {
            return Err(report);
        }
        Ok(timeout(
            Duration::from_secs(work_limit),
            work(&mut owner, case, observations),
        )
        .await)
    })
    .catch_unwind()
    .await;
    let (mut verdict, mut stage, mut cause, mut millis) = match driven {
        Ok(Err(report)) => return report,
        Ok(Ok(Ok(Ok(judged)))) => {
            let cause = match judged.verdict {
                Verdict::Failed => Cause::BadResult,
                Verdict::Unclear => Cause::UnclearOutage,
                Verdict::Pending => Cause::AttemptsUnobserved,
                Verdict::Pass | Verdict::Review => Cause::None,
            };
            (judged.verdict, Stage::Judge, cause, judged.millis)
        }
        Ok(Ok(Ok(Err(cause)))) => (Verdict::Failed, Stage::Work, cause, BTreeMap::new()),
        Ok(Ok(Err(_))) => (
            Verdict::Failed,
            Stage::Work,
            Cause::WorkTimeout,
            BTreeMap::new(),
        ),
        Err(_) => (
            Verdict::Failed,
            Stage::Work,
            Cause::WorkPanicked,
            BTreeMap::new(),
        ),
    };
    if let Some(failure) = owner.release_failure {
        verdict = Verdict::Failed;
        stage = Stage::Work;
        cause = failure;
    }
    evidence::measure(&mut millis, "scheduling_delay", owner.scheduling_delay);
    let failures = owner
        .cleanup(Instant::now() + Duration::from_secs(cleanup_limit))
        .await;
    let state = if let Some(&first) = failures.first() {
        if cause == Cause::None {
            stage = Stage::Cleanup;
            cause = first;
        }
        verdict = Verdict::Failed;
        CleanupState::Unresolved
    } else {
        CleanupState::Resolved
    };
    RunReport {
        case,
        run: 1,
        verdict,
        stage,
        cause,
        cleanup: Cleanup { state, failures },
        millis,
    }
}

const PROBE_INTERVAL: Duration = Duration::from_secs(1);
const REBOOT_HORIZON: Duration = Duration::from_secs(52);
const TICK: Duration = Duration::from_millis(1);

struct OwnedReboot {
    started: Instant,
    exit: oneshot::Receiver<(Instant, bool)>,
    observed_exit: Option<Result<(Instant, bool), ()>>,
    drain: tokio::task::JoinHandle<bool>,
}

impl OwnedReboot {
    fn start(world: &dyn CaseWorld) -> Self {
        let started = Instant::now();
        let RebootChild { mut stderr, exited } = world.start_reboot();
        let (observed, exit) = oneshot::channel();
        let drain = tokio::spawn(async move {
            let read = async {
                let mut retained = [0; 8192];
                let mut len = 0;
                let mut discard = [0; 4096];
                loop {
                    let count = if len < retained.len() {
                        let count = stderr.read(&mut retained[len..]).await?;
                        len += count;
                        count
                    } else {
                        stderr.read(&mut discard).await?
                    };
                    if count == 0 {
                        return std::io::Result::Ok(());
                    }
                }
            };
            tokio::pin!(read);
            let mut exited = exited;
            let (result, drained) = tokio::select! {
                biased;
                result = &mut exited => (result, None),
                drained = &mut read => (exited.await, Some(drained.is_ok())),
            };
            let Ok(success) = result else { return false };
            let exited_at = Instant::now();
            let drain_limit = exited_at + Duration::from_secs(1);
            let _ = observed.send((exited_at, success));
            match drained {
                Some(drained) => drained,
                None => matches!(timeout_at(drain_limit, read).await, Ok(Ok(()))),
            }
        });
        Self {
            started,
            exit,
            observed_exit: None,
            drain,
        }
    }

    fn running(&mut self) -> bool {
        if self.observed_exit.is_some() {
            return false;
        }
        match self.exit.try_recv() {
            Ok(exit) => {
                self.observed_exit = Some(Ok(exit));
                false
            }
            Err(oneshot::error::TryRecvError::Empty) => true,
            Err(oneshot::error::TryRecvError::Closed) => {
                self.observed_exit = Some(Err(()));
                false
            }
        }
    }

    async fn reap(&mut self, deadline: Instant, failures: &mut Vec<Cause>) -> bool {
        let limit = deadline.min(self.started + Duration::from_secs(300));
        let exited = match self.observed_exit {
            Some(result) => result.ok(),
            None => timeout_at(limit + TICK, &mut self.exit)
                .await
                .ok()
                .and_then(Result::ok),
        };
        let Some((_, success)) = exited.filter(|(at, _)| *at <= limit) else {
            failures.push(Cause::RebootClientRunning);
            return false;
        };
        let drained = matches!(timeout_at(deadline, &mut self.drain).await, Ok(Ok(true)));
        if !success || !drained {
            failures.push(Cause::RebootFailed);
        }
        true
    }
}

impl Drop for OwnedReboot {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

enum ProbeDuty {
    Idle,
    Active,
    Closing(oneshot::Receiver<()>, Instant),
    Unconfirmed,
}

impl ProbeDuty {
    async fn close(&mut self, world: &dyn CaseWorld, deadline: Instant) -> bool {
        if matches!(self, Self::Active) {
            // Publish the shutdown duty before polling its receipt.
            *self = Self::Unconfirmed;
            let limit = Instant::now() + SHUTDOWN_LIMIT;
            *self = Self::Closing(world.shutdown_probe(), limit);
        }
        let Self::Closing(receipt, limit) = self else {
            return false;
        };
        let limit = deadline.min(*limit);
        let confirmed =
            matches!(timeout_at(limit, receipt).await, Ok(Ok(()))) && Instant::now() <= limit;
        *self = if confirmed {
            Self::Idle
        } else {
            Self::Unconfirmed
        };
        confirmed
    }

    async fn cleanup(&mut self, world: &dyn CaseWorld, deadline: Instant) -> Vec<Cause> {
        if matches!(self, Self::Active | Self::Closing(..)) {
            let shutdown = AssertUnwindSafe(self.close(world, deadline))
                .catch_unwind()
                .await;
            if !matches!(shutdown, Ok(true)) {
                *self = Self::Unconfirmed;
            }
        }
        if matches!(self, Self::Unconfirmed) {
            vec![Cause::ProbeShutdownTimeout]
        } else {
            Vec::new()
        }
    }
}

async fn probe_work(
    world: &dyn CaseWorld,
    duty: &mut ProbeDuty,
    last_start: &mut Option<Instant>,
    log: &mut Vec<(Instant, Instant, bool)>,
) -> Result<(), Cause> {
    loop {
        if let Some(last) = *last_start {
            sleep_until(last + PROBE_INTERVAL).await;
        }
        let started = Instant::now();
        *last_start = Some(started);
        *duty = ProbeDuty::Active;
        let reply = timeout(Duration::from_secs(4), world.start_probe()).await;
        let received = Instant::now();
        log.push((
            started,
            received,
            matches!(reply, Ok(Ok(probe)) if probe.fresh),
        ));
        if !duty.close(world, received + SHUTDOWN_LIMIT).await {
            return Err(Cause::ProbeShutdownTimeout);
        }
    }
}

fn outage_spans(
    log: &[(Instant, Instant, bool)],
    origin: Instant,
    cutoff: Instant,
) -> Vec<evidence::Span> {
    let mut failed = None;
    let mut outages = Vec::new();
    for &(started, received, fresh) in log {
        if received > cutoff {
            continue;
        }
        if fresh {
            if let Some(last) = failed.take() {
                outages.push(evidence::Span {
                    from: last,
                    to: received - origin,
                });
            }
        } else {
            failed = Some(started - origin);
        }
    }
    if failed.is_some() {
        // An unfinished outage cannot establish recovery or exhaustion.
        outages.clear();
    }
    outages
}

async fn reboot_work(
    owner: &mut CaseOwner<'_>,
    stream: &mut Capture,
    session_id: &str,
    mut observations: mpsc::UnboundedReceiver<Observed>,
    case: Case,
) -> Result<Judged, Cause> {
    use evidence::{Attempt, Span};
    owner.reboot = Some(OwnedReboot::start(owner.world));
    let reboot_at = owner.reboot.as_ref().ok_or(Cause::ActionFailed)?.started;
    stream
        .during(owner.world.work_gate())
        .await?
        .map_err(|_| Cause::ActionFailed)?;
    let mut attempts: Vec<Attempt> = Vec::new();
    let mut probing = Vec::new();
    let mut marker = None;
    let mut entered = None;
    let mut observations_open = true;
    let mut observations_seen = 0;
    let mut stop_called = None;

    {
        let probes = probe_work(
            owner.world,
            &mut owner.probe,
            owner.last_probe_start,
            &mut probing,
        );
        tokio::pin!(probes);
        loop {
            if marker.is_none() {
                marker = stream
                    .events
                    .iter()
                    .find(|received| received.event.state == TalosProbeState::Stale)
                    .map(|received| stream.origin + received.at);
                if marker.is_some_and(|at| at > reboot_at + Duration::from_secs(180)) {
                    return Err(Cause::MarkerMissing);
                }
                if marker.is_none() && stream.end.is_some() {
                    return Err(Cause::BadResult);
                }
            }
            let cutoff = marker.map(|at| at + REBOOT_HORIZON);
            let stop_at: Option<Instant> = stop_called;
            let deadline = stop_at
                .map(|at| at + Duration::from_secs(5))
                .or(cutoff)
                .unwrap_or(reboot_at + Duration::from_secs(180));

            if case == Case::Cancellation && marker.is_some() && stop_at.is_none() {
                if stream.end.is_some() {
                    return Err(Cause::BadResult);
                }
                if entered.is_some() && observations.is_empty() {
                    let at = Instant::now();
                    if !owner.reboot.as_mut().is_some_and(OwnedReboot::running)
                        || !owner.world.stop_stream()
                    {
                        return Err(Cause::ActionFailed);
                    }
                    stop_called = Some(at);
                    continue;
                }
            }
            if stop_called.is_some() && stream.end.is_some() {
                break;
            }
            tokio::select! {
                biased;
                result = stream.receive(), if Instant::now() <= deadline => result?,
                event = observations.recv(), if observations_open && Instant::now() <= deadline => {
                    let Some(event) = event else {
                        observations_open = false;
                        continue;
                    };
                    if Instant::now() > deadline {
                        continue;
                    }
                    observations_seen += 1;
                    if observations_seen > 24 {
                        return Err(Cause::BadResult);
                    }
                    let offset = |instant: Instant| instant.saturating_duration_since(stream.origin);
                    let bounds = |(from, to)| Span { from: offset(from), to: offset(to) };
                    match event {
                        Observed::AttemptStarted { started, deadline } => {
                            if attempts.len() == 3 {
                                return Err(Cause::BadResult);
                            }
                            attempts.push(Attempt { started: bounds(started), deadline: deadline.map(bounds), failed: None });
                            if stop_called.is_none() {
                                entered = Some(Instant::now());
                            }
                        }
                        Observed::AttemptFailed { at } => {
                            attempts.last_mut().ok_or(Cause::BadResult)?.failed = Some(bounds(at));
                            if stop_called.is_none() {
                                entered = None;
                            }
                        }
                        Observed::BackoffEntered if stop_called.is_none() => entered = Some(Instant::now()),
                        Observed::BackoffLeft if stop_called.is_none() => entered = None,
                        Observed::BackoffEntered | Observed::BackoffLeft => {}
                    }
                }
                result = &mut probes, if case == Case::Reboot && Instant::now() <= deadline => result?,
                () = sleep_until(deadline + TICK) => break,
            }
        }
    }
    let marker = marker.ok_or(Cause::MarkerMissing)?;
    let mut millis = BTreeMap::new();
    evidence::measure(&mut millis, "interrupt_to_marker", marker - reboot_at);
    let verdict = if case == Case::Cancellation {
        if let Some(stop) = stop_called {
            evidence::judge_cancellation(
                stream.timeline(session_id),
                evidence::Cancellation {
                    entered: entered.map(|at| at - stream.origin),
                    left: None,
                    stop_called: stop - stream.origin,
                    reboot_running_at_stop: true,
                },
            )
        } else {
            Verdict::Pending
        }
    } else {
        let cutoff = marker + REBOOT_HORIZON;
        // Freeze the independent evidence before reading the buffered result.
        let outages = outage_spans(&probing, stream.origin, cutoff);
        let expected = evidence::expected_reboot(&outages, Some(&attempts));
        let offset = cutoff - stream.origin;
        let timeline = Timeline {
            events: &stream.events[..stream.events.partition_point(|event| event.at <= offset)],
            end: stream.end.as_ref().filter(|end| end.at <= offset),
            session_id,
        };
        let verdict = evidence::judge_reboot(timeline, expected);
        if matches!(verdict, Verdict::Pass | Verdict::Unclear | Verdict::Pending)
            && timeline.end.is_none()
        {
            let world = owner.world;
            let (release, ()) = tokio::join!(stream.release_reboot(world), async {
                if matches!(owner.probe, ProbeDuty::Closing(..)) {
                    // Observe the existing receipt on its original clock during release.
                    owner
                        .probe
                        .close(world, Instant::now() + SHUTDOWN_LIMIT)
                        .await;
                }
            });
            owner.release_failure = release.err();
        }
        verdict
    };
    Ok(Judged { verdict, millis })
}
