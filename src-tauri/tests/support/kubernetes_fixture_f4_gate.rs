//! Typed boundary for the private fixture socket authority gate.
//!
//! The live harness must not execute either command. The private adapter will
//! use this gate; deployment and its provenance remain separately reviewed.

use std::{mem, panic::AssertUnwindSafe, time::Duration};

use futures_util::FutureExt;

use super::{
    command::CommandLimits,
    f4::{COUNTED, Frame, INSPECT, NON_START, SETTLED, format_count},
};

const RECEIPT_MS: u64 = 5_000;

/// The only operations the fixture socket authority may dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SocketOperation {
    /// Inspect established connections to the fixed Kubernetes endpoint.
    Inspect,
    /// Reset established connections to the fixed Kubernetes endpoint.
    Reset,
}

/// Absolute executable and arguments selected by the helper gate.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct CommandVector {
    /// Verified absolute path to the executable.
    pub(super) executable: &'static str,
    /// Arguments excluding the executable.
    pub(super) arguments: &'static [&'static str],
}

/// Selects the fixed command for an allowed operation.
///
/// The adapter must independently verify executable provenance before dispatch.
pub(super) fn command_vector(operation: SocketOperation) -> Option<CommandVector> {
    Some(CommandVector {
        executable: "/usr/sbin/ss",
        arguments: match operation {
            SocketOperation::Inspect => &[
                "-H",
                "-nt",
                "state",
                "established",
                "dst",
                "10.79.0.1",
                "dport",
                "=",
                ":6443",
            ],
            SocketOperation::Reset => &[
                "-K",
                "state",
                "established",
                "dst",
                "10.79.0.1",
                "dport",
                "=",
                ":6443",
            ],
        },
    })
}

/// One independently observed authority condition, checked before dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Authority {
    /// Harness peer credentials identify the approved peer.
    HarnessPeer,
    /// Supervisor peer credentials identify the approved supervisor.
    SupervisorPeer,
    /// A stable process handle and start identity exclude PID reuse.
    ProcessIdentity,
    /// The invocation is in the approved watch phase.
    Phase,
    /// The PID namespace matches the proven fixture.
    PidNamespace,
    /// The mount namespace matches the proven fixture.
    MountNamespace,
    /// The network namespace matches the proven fixture.
    NetworkNamespace,
    /// The bridge and interface match the proven fixture.
    Bridge,
    /// Route and source match the proven fixture.
    Route,
    /// Exclusive reservation remains valid.
    Exclusivity,
    /// The socket executable has approved provenance.
    ExecutableProvenance,
    /// The supervisor and helper have approved provenance.
    HelperProvenance,
    /// The staged harness binary has approved provenance.
    HarnessProvenance,
    /// No path component is a symlink or has been substituted.
    NoSubstitution,
    /// Loader and library closure have approved provenance.
    ClosureProvenance,
    /// Inputs cannot be written or replaced by the harness.
    Immutable,
    /// No unrelated or inheritable descriptors reach the child.
    Descriptors,
    /// The run has not been revoked or cancelled.
    Active,
}

/// Result of a bounded inspection or reset, including both captured streams.
#[derive(Debug)]
pub(super) struct Observation {
    /// Complete standard output, bounded together with standard error.
    pub(super) stdout: Vec<u8>,
    /// Complete standard error.
    pub(super) stderr: Vec<u8>,
    /// Whether the process was started; false proves non-start.
    pub(super) started: bool,
    /// Whether the process exited successfully.
    pub(super) success: bool,
    /// Whether both streams reached a complete end.
    pub(super) capture_complete: bool,
    /// Whether the child was confirmed reaped.
    pub(super) reaped: bool,
}

/// Injected observations and effects of the private gate.
pub(super) trait GateEnvironment {
    /// Monotonic time in milliseconds from an arbitrary fixed origin.
    fn now_ms(&self) -> u64;
    /// Absolute owned, harness, combined-run, minute-60 and session deadlines.
    fn deadlines_ms(&self) -> [u64; 5];
    /// Independently observe one authority condition immediately before dispatch.
    fn authorized(&mut self, check: Authority) -> bool;
    /// Run one gate-selected operation under its bounds.
    async fn run(
        &mut self,
        operation: SocketOperation,
        vector: &CommandVector,
        limits: super::command::CommandLimits,
    ) -> Observation;
    /// Latches uncertainty immediately before ending or reaping a started child.
    fn on_uncertain(&mut self, operation: SocketOperation);
    /// Requests termination of the one owned child exactly once.
    fn terminate(&mut self, operation: SocketOperation);
    /// Reaps the same child under the supplied absolute remaining bound.
    async fn reap(&mut self, operation: SocketOperation, limit: std::time::Duration) -> bool;
    /// Record and flush the helper's exact decimal count.
    fn record_count(&mut self, count: &str) -> bool;
    /// Independently capture the complete flushed harness report line, bounded
    /// to 96 bytes, without treating unrelated stderr as authority.
    fn harness_report(&mut self) -> Option<Vec<u8>>;
    /// Journal and flush the one reset intent before dispatch.
    fn journal_reset(&mut self) -> bool;
}

/// Result of a rejected frame, refusal or unavailable authority.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Refused;

/// Inspection frame errors distinguish proven refusal from uncertain effects.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum FrameError {
    /// A refusal or settled unsuccessful inspection.
    Refused,
    /// Inspection may have started without confirmed settlement.
    Unresolved,
}

impl From<Refused> for FrameError {
    fn from(_: Refused) -> Self {
        Self::Refused
    }
}

/// Gate outcome when a reset may have started but did not settle.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Unresolved;

const AUTHORITY: [Authority; 18] = [
    Authority::HarnessPeer,
    Authority::SupervisorPeer,
    Authority::ProcessIdentity,
    Authority::Phase,
    Authority::PidNamespace,
    Authority::MountNamespace,
    Authority::NetworkNamespace,
    Authority::Bridge,
    Authority::Route,
    Authority::Exclusivity,
    Authority::ExecutableProvenance,
    Authority::HelperProvenance,
    Authority::HarnessProvenance,
    Authority::NoSubstitution,
    Authority::ClosureProvenance,
    Authority::Immutable,
    Authority::Descriptors,
    Authority::Active,
];

struct Receipt {
    commit: Frame,
    count: u64,
    deadline: u64,
}

enum State {
    Initial,
    Counted(Receipt),
    PendingEof(Receipt),
    Closed,
}

/// One connection-scoped single-use authority gate. The adapter owns this
/// instance and its environment for exactly one run, invocation and connection.
pub(super) struct Gate(State);

impl Gate {
    /// Creates an unarmed gate scoped to one invocation and connection.
    pub(super) fn new() -> Self {
        Self(State::Initial)
    }

    /// A recovered uncertain intent never authorizes another operation.
    pub(super) fn recover_unresolved_intent() -> Self {
        Self(State::Closed)
    }

    /// A commit is only buffered. Invalid and extra frames close the gate.
    pub(super) async fn frame<E: GateEnvironment>(
        &mut self,
        frame: &[u8],
        env: &mut E,
    ) -> Result<Vec<u8>, FrameError> {
        match mem::replace(&mut self.0, State::Closed) {
            State::Initial if frame == INSPECT => {
                let (frame, receipt) = inspect(env).await?;
                self.0 = State::Counted(receipt);
                Ok(frame.into())
            }
            State::Counted(receipt)
                if frame == receipt.commit
                    && receipt.count > 0
                    && env.now_ms() < stop(env, receipt.deadline) =>
            {
                self.0 = State::PendingEof(receipt);
                Ok(Vec::new())
            }
            _ => Err(FrameError::Refused),
        }
    }

    /// Called only when the adapter has observed request EOF, no extra bytes,
    /// and still owns the original connection. The receipt is then consumed
    /// before writing intent, even if intent or its authority recheck fails.
    pub(super) async fn eof<E: GateEnvironment>(
        &mut self,
        env: &mut E,
    ) -> Result<Vec<u8>, Unresolved> {
        let State::PendingEof(receipt) = mem::replace(&mut self.0, State::Closed) else {
            return Err(Unresolved);
        };
        let deadline = stop(env, receipt.deadline);
        if !allowed(env, deadline) {
            return Err(Unresolved);
        }
        let expected = format_count(&receipt.count.to_string());
        if !env
            .harness_report()
            .is_some_and(|report| report.len() <= 96 && report == expected.as_bytes())
            || env.now_ms() >= stop(env, deadline)
        {
            return Err(Unresolved);
        }
        let settlement = stop(env, env.now_ms().saturating_add(RECEIPT_MS));
        if !env.journal_reset() {
            return Err(Unresolved);
        }
        // Never delay intent-dependent dispatch beyond the original receipt.
        if !allowed(env, settlement.min(deadline)) {
            return Ok(NON_START.into());
        }
        let observation = observe(env, SocketOperation::Reset, settlement).await?;
        if !observation.started {
            return Ok(NON_START.into());
        }
        if observation.success {
            return Ok(SETTLED.into());
        }
        env.on_uncertain(SocketOperation::Reset);
        Err(Unresolved)
    }
}

async fn inspect<E: GateEnvironment>(env: &mut E) -> Result<(Frame, Receipt), FrameError> {
    let deadline = stop(env, env.now_ms().saturating_add(10_000));
    if !allowed(env, deadline) {
        return Err(FrameError::Refused);
    }
    let observation = observe(env, SocketOperation::Inspect, deadline)
        .await
        .map_err(|_| FrameError::Unresolved)?;
    if !observation.started
        || !observation.success
        || std::str::from_utf8(&observation.stderr).is_err()
    {
        return Err(FrameError::Refused);
    }
    let receipt_deadline = stop(env, env.now_ms().saturating_add(RECEIPT_MS));
    let count = u64::try_from(count_rows(&observation.stdout).map_err(|_| Refused)?)
        .map_err(|_| Refused)?;
    if !env.record_count(&count.to_string()) || env.now_ms() >= stop(env, receipt_deadline) {
        return Err(FrameError::Refused);
    }
    let mut frame = [0; super::f4::FRAME_SIZE];
    frame[..2].copy_from_slice(&COUNTED);
    frame[2..10].copy_from_slice(&count.to_be_bytes());
    getrandom::fill(&mut frame[10..]).map_err(|_| Refused)?;
    let mut commit = frame;
    commit[1] = super::f4::COMMIT;
    Ok((
        frame,
        Receipt {
            commit,
            count,
            deadline: receipt_deadline,
        },
    ))
}

/// Share the established `ss -H` counting grammar with the synthetic command path.
pub(super) fn count_rows(output: &[u8]) -> Result<usize, std::str::Utf8Error> {
    Ok(std::str::from_utf8(output)?
        .lines()
        .filter(|line| {
            line.split_ascii_whitespace()
                .next()
                .is_some_and(|field| !matches!(field, "Netid" | "State"))
        })
        .count())
}

fn stop(env: &impl GateEnvironment, deadline: u64) -> u64 {
    env.deadlines_ms().into_iter().fold(deadline, u64::min)
}

fn allowed(env: &mut impl GateEnvironment, deadline: u64) -> bool {
    env.now_ms() < stop(env, deadline)
        && AUTHORITY.into_iter().all(|check| env.authorized(check))
        && env.now_ms() < stop(env, deadline)
}

async fn observe<E: GateEnvironment>(
    env: &mut E,
    operation: SocketOperation,
    deadline: u64,
) -> Result<Observation, Unresolved> {
    let limits = CommandLimits::LIVE;
    let deadline = stop(env, deadline.min(env.now_ms().saturating_add(10_000)));
    let remaining = Duration::from_millis(deadline.saturating_sub(env.now_ms()));
    if remaining.is_zero() {
        return Err(Unresolved);
    }
    let vector = command_vector(operation).ok_or(Unresolved)?;
    let timer = tokio::time::Instant::now() + remaining;
    let result = AssertUnwindSafe(tokio::time::timeout_at(
        timer,
        env.run(operation, &vector, limits),
    ))
    .catch_unwind()
    .await;
    if let Ok(Ok(observation)) = result {
        let bounded = observation
            .stdout
            .len()
            .saturating_add(observation.stderr.len())
            <= limits.output;
        let complete =
            !observation.started || (observation.reaped && observation.capture_complete && bounded);
        if env.now_ms() < stop(env, deadline) && tokio::time::Instant::now() < timer && complete {
            return Ok(observation);
        }
        env.on_uncertain(operation);
        if !observation.started || observation.reaped {
            return Err(Unresolved);
        }
    } else {
        env.on_uncertain(operation);
    }
    env.terminate(operation);
    let _ = tokio::time::timeout(limits.reap, env.reap(operation, limits.reap)).await;
    Err(Unresolved)
}
