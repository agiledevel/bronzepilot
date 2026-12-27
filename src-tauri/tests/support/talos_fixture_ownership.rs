//! Actions, observations and reports of the live Talos stream cases (#40).
//!
//! The case runners act only through [`CaseWorld`]. The owner of cleanup duties
//! lives in this module, outside the driven future. Signatures and types are
//! the locked contract of `talos_stream_contract.rs`.

use std::collections::BTreeMap;

use bronzepilot::contracts::TalosProbeEventDto;
use serde::Serialize;
use tokio::sync::{mpsc, oneshot};

use super::evidence::{End, Verdict};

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
pub fn report_line(_report: &RunReport) -> String {
    panic!("unfilled #40: report_line")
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
}
