//! Typed boundary for the private fixture socket authority gate.
//!
//! The live harness must not execute either command. The private adapter will
//! use this gate; deployment and its provenance remain separately reviewed.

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
pub(super) fn command_vector(_operation: SocketOperation) -> Option<CommandVector> {
    None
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

/// Gate outcome when a reset may have started but did not settle.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Unresolved;

/// One connection-scoped single-use authority gate.
pub(super) struct Gate;

impl Gate {
    /// Creates an unarmed gate scoped to one invocation and connection.
    pub(super) fn new() -> Self {
        Self
    }

    /// Reopens a journal containing a reset intent whose settlement is unknown.
    /// A recovered uncertain intent must never authorize another operation.
    pub(super) fn recover_unresolved_intent() -> Self {
        Self
    }

    /// Processes a single complete versioned frame without accepting extra data.
    ///
    /// The contract uses version 1 frames: inspect `[1, 1]`, counted and
    /// commit contain their opcode followed by an eight-byte big-endian count
    /// and a 16-byte opaque receipt, and terminal frames are `[1, 4, 1]` for settlement or `[1, 4, 0]`
    /// for proven non-start. The response stream must then reach EOF. A receipt is
    /// fresh and bound to this connection and invocation.
    /// A valid commit is only buffered here: no receipt may be consumed and
    /// no reset may be journaled or dispatched until request EOF is proven.
    pub(super) async fn frame<E: GateEnvironment>(
        &mut self,
        _frame: &[u8],
        _environment: &mut E,
    ) -> Result<Vec<u8>, Refused> {
        Err(Refused)
    }

    /// Confirms request EOF within the deadline and yields a terminal outcome.
    /// A lost or malformed outcome after possible dispatch is unresolved.
    pub(super) async fn eof<E: GateEnvironment>(
        &mut self,
        _environment: &mut E,
    ) -> Result<Vec<u8>, Unresolved> {
        Err(Unresolved)
    }
}
