//! Typed client boundary for the private fixture socket authority.
//!
//! The transport is connection scoped. No process execution or executable
//! selection is available through this harness-side interface.

/// Whether the supervisor proved non-start or execution may have occurred.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TransportError {
    /// A complete, authenticated terminal outcome proves no reset started.
    Refused,
    /// Reset may have started or its settlement is unproved.
    Unresolved,
}

/// Complete terminal bytes and proof that the response stream reached EOF.
#[derive(Debug)]
pub(super) struct Terminal {
    /// Terminal frame bytes, including any unexpected trailing bytes.
    pub(super) bytes: Vec<u8>,
    /// Whether response EOF was observed within the absolute deadline.
    pub(super) eof: bool,
}

/// One bounded exchange with the single supervisor-owned connection.
pub(super) trait Transport {
    /// Sends one complete frame and receives the corresponding bounded reply.
    async fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError>;
    /// Writes the commit without waiting for a response.
    async fn send_commit(&mut self, frame: &[u8]) -> Result<(), TransportError>;
    /// Half-closes the request direction and waits for terminal bytes and EOF.
    async fn finish(&mut self) -> Result<Terminal, TransportError>;
}

/// Fallible count reporter. Completion means the exact report was flushed.
pub(super) trait CountReporter {
    /// Records and flushes only the decimal count; errors prevent commit.
    async fn record(&mut self, count: &str) -> Result<(), ()>;
    /// Cancel any in-flight report and await its owned I/O to completion.
    async fn cancel_and_join(&mut self);
}

/// One connection-bound client; it must never replay or reconnect.
pub(super) struct Client<T> {
    /// The one owned transport.
    pub(super) transport: T,
}

impl<T: Transport> Client<T> {
    /// Creates a client around the already authenticated connection.
    pub(super) fn new(transport: T) -> Self {
        Self { transport }
    }
}

/// Lifecycle operations used after a possibly dispatched reset.
pub(super) trait UnresolvedLifecycle {
    /// One owned join future, independent of the lifecycle's mutable borrow.
    type Join: std::future::Future<Output = ()>;

    /// Permanently closes dispatch and requests the named reader cutoff once.
    fn stop_and_cutoff(
        &mut self,
        session: &str,
        subscription: &str,
    ) -> super::command::ReaderCutoff;
    /// Reports an overdue join without detaching it.
    fn escalate(&mut self, cutoff: super::command::ReaderCutoff);
    /// Starts one owned reader join that can remain pending during escalation.
    fn begin_join(&mut self, session: &str) -> Self::Join;
}

/// Settles an uncertain exchange without reopening dispatch or abandoning join.
/// The five-second threshold reports escalation; it does not cancel the join.
pub(super) async fn settle_unresolved<L: UnresolvedLifecycle>(
    _lifecycle: &mut L,
    _session: &str,
    _subscription: &str,
) -> Result<(), TransportError> {
    Err(TransportError::Unresolved)
}

/// Cancellable, owned output for the existing decimal report boundary.
pub(super) trait ReportIo {
    /// Writes all supplied bytes or returns an error.
    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), ()>;
    /// Flushes the complete report or returns an error.
    async fn flush(&mut self) -> Result<(), ()>;
    /// Requests cancellation of the one in-flight write or flush.
    fn cancel(&mut self);
    /// Joins any in-flight operation; completion means it cannot write later.
    async fn join(&mut self);
}

/// The existing decimal stderr reporting boundary, injected for offline tests.
/// Its implementation must preserve bounded cancellation even if output blocks.
pub(super) struct ExistingReporter<W> {
    /// Writer for the existing decimal report line.
    pub(super) output: W,
}

impl<W: ReportIo> CountReporter for ExistingReporter<W> {
    async fn record(&mut self, _count: &str) -> Result<(), ()> {
        Err(())
    }
    async fn cancel_and_join(&mut self) {}
}

/// The two authenticated complete terminal outcomes.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum TerminalOutcome {
    /// A started reset settled successfully.
    Settled,
    /// The helper proved no reset process started.
    ProvedNonStart,
}

/// Validates the entire terminal and its response EOF within the deadline.
pub(super) fn terminal_outcome(terminal: Terminal) -> Result<TerminalOutcome, TransportError> {
    let _ = (terminal.bytes, terminal.eof);
    Err(TransportError::Unresolved)
}
