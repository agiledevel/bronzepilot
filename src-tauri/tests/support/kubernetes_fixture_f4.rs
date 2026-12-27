//! Typed client boundary for the private fixture socket authority.
//!
//! The transport is connection scoped. No process execution or executable
//! selection is available through this harness-side interface.

use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    time::Duration,
};

use super::command::retain_join;

pub(super) const INSPECT: [u8; 2] = [1, 1];
pub(super) const COUNTED: [u8; 2] = [1, 2];
pub(super) const COMMIT: u8 = 3;
pub(super) const SETTLED: [u8; 3] = [1, 4, 1];
pub(super) const NON_START: [u8; 3] = [1, 4, 0];
pub(super) const FRAME_SIZE: usize = 26;
pub(super) type Frame = [u8; FRAME_SIZE];
pub(super) const RECEIPT_LIMIT: Duration = Duration::from_secs(5);

pub(super) fn format_count(count: &str) -> String {
    format!("Fixture established socket count: {count}\n")
}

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

/// Injectable I/O for the live inspection exchange.
#[cfg(target_os = "linux")]
pub(super) trait InspectionIo {
    /// Validates the peer before any request is sent.
    fn validate(&mut self) -> Result<(), ()>;
    /// Sends the inspection request.
    async fn send(&mut self, frame: &[u8]) -> Result<(), ()>;
    /// Reads the complete inspection reply.
    async fn receive(&mut self) -> Result<Vec<u8>, ()>;
}

/// One bounded exchange with the single supervisor-owned connection.
pub(super) trait Transport {
    /// Sends one complete frame and receives the corresponding bounded reply.
    async fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError>;
    /// Writes the commit without waiting for a response.
    async fn send_commit(
        &mut self,
        frame: &[u8],
        guard: &DispatchGuard,
    ) -> Result<(), TransportError>;
    /// Half-closes the request direction and waits for terminal bytes and EOF.
    async fn finish(&mut self, guard: &DispatchGuard) -> Result<Terminal, TransportError>;
    /// Close the one owned connection on success, failure or cancellation.
    fn close(&mut self) {}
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
    used: bool,
}

impl<T: Transport> Client<T> {
    /// Creates a client around the already authenticated connection.
    pub(super) fn new(transport: T) -> Self {
        Self {
            transport,
            used: false,
        }
    }

    pub(super) async fn inspect(&mut self) -> Result<(u64, Frame), TransportError> {
        if std::mem::replace(&mut self.used, true) {
            return Err(TransportError::Refused);
        }
        let mut frame: Frame = self
            .transport
            .exchange(&INSPECT)
            .await?
            .try_into()
            .map_err(|_| TransportError::Unresolved)?;
        if !frame.starts_with(&COUNTED) {
            return Err(TransportError::Unresolved);
        }
        let count = u64::from_be_bytes(
            frame[2..10]
                .try_into()
                .map_err(|_| TransportError::Unresolved)?,
        );
        frame[1] = COMMIT;
        Ok((count, frame))
    }
}

/// Injectable one-way supervisor escalation for the live cutoff adapter.
#[cfg(target_os = "linux")]
pub(super) trait SupervisorEvidence {
    fn reserve(&mut self, _records: usize, _max_bytes: usize) -> Result<(), ()> {
        Err(())
    }
    fn emit(&mut self, _record: EvidenceRecord) -> Result<(), ()> {
        Err(())
    }

    /// Notify the supervisor that evidence was lost.
    fn evidence_lost(&mut self);
}

/// Fixed supervisor evidence records, independent of count stderr and authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EvidenceRecord {
    /// The one named reader cutoff result.
    Cutoff(super::command::ReaderCutoff),
    /// The still-owned reader join exceeded five seconds.
    JoinOverdue,
}

/// Lifecycle operations used after a possibly dispatched reset.
pub(super) trait UnresolvedLifecycle {
    /// One owned join future, independent of the lifecycle's mutable borrow.
    type Join: std::future::Future<Output = ()>;

    /// Reserve bounded one-way evidence before the authority is armed.
    /// The defaults are for in-memory lifecycles with their own event log.
    fn reserve_evidence(&mut self, _records: usize, _max_bytes: usize) -> Result<(), ()> {
        Ok(())
    }
    /// Emit one fixed record to the independently drained supervisor sink.
    fn emit_evidence(&mut self, _record: EvidenceRecord) -> Result<(), ()> {
        Ok(())
    }
    /// Escalate supervisor attention if evidence cannot be delivered.
    fn evidence_lost(&mut self) {}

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
    lifecycle: &mut L,
    session: &str,
    subscription: &str,
) -> Result<(), TransportError> {
    let cutoff = lifecycle.stop_and_cutoff(session, subscription);
    let cutoff_lost = lifecycle
        .emit_evidence(EvidenceRecord::Cutoff(cutoff))
        .is_err();
    if cutoff_lost {
        lifecycle.evidence_lost();
    }
    let join = lifecycle.begin_join(session);
    let mut escalation_panic = None;
    retain_join(RECEIPT_LIMIT, join, || {
        escalation_panic = catch_unwind(AssertUnwindSafe(|| {
            if lifecycle
                .emit_evidence(EvidenceRecord::JoinOverdue)
                .is_err()
                && !cutoff_lost
            {
                lifecycle.evidence_lost();
            }
            lifecycle.escalate(cutoff);
        }))
        .err();
    })
    .await;
    if let Some(payload) = escalation_panic {
        resume_unwind(payload);
    }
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
    async fn record(&mut self, count: &str) -> Result<(), ()> {
        if count.len() > 20
            || count
                .parse::<u64>()
                .ok()
                .is_none_or(|value| value.to_string() != count)
        {
            return Err(());
        }
        self.output
            .write_all(format_count(count).as_bytes())
            .await?;
        self.output.flush().await
    }
    async fn cancel_and_join(&mut self) {
        self.output.cancel();
        self.output.join().await;
    }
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
    if !terminal.eof {
        return Err(TransportError::Unresolved);
    }
    match terminal.bytes.as_slice() {
        bytes if bytes == SETTLED => Ok(TerminalOutcome::Settled),
        bytes if bytes == NON_START => Ok(TerminalOutcome::ProvedNonStart),
        _ => Err(TransportError::Unresolved),
    }
}

/// The deployment gate must create the private filesystem and pin the peer
/// record before the harness is authorized to run. This adapter does no setup.
#[cfg(target_os = "linux")]
mod linux {
    use std::{
        fs::{self, File, Metadata, OpenOptions},
        io::{self, Read, Write},
        os::{
            fd::AsRawFd,
            unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
        pin::Pin,
        task::{Context, Poll, Waker},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWrite, AsyncWriteExt},
        net::{UnixStream, unix::pipe::Sender},
    };

    use super::{
        COUNTED, DeadlineIo, DispatchGuard, EvidenceRecord, FRAME_SIZE, INSPECT, InspectionIo,
        NON_START, ReportIo, SupervisorEvidence, Terminal, Transport, TransportError,
        evidence_bytes, guarded_shutdown, guarded_write,
    };

    const ROOT: &str = "/var/tmp/tpc4";
    const GUARD: &str = "/var/tmp/tpc4/guard";
    const RUNTIME: &str = "/var/tmp/tpc4/guard/f4";
    const SOCKET: &str = "/var/tmp/tpc4/guard/f4/authority.sock";
    const SUPERVISOR: &str = "/var/tmp/tpc4/guard/f4/supervisor";
    const NAMESPACES: [&str; 3] = ["pid", "mnt", "net"];
    const EVIDENCE: &str = "/var/tmp/tpc4/guard/f4/evidence";
    const PEER_RECORD: &str = "/var/tmp/tpc4/guard/f4/authority.peer";
    // Linux x86_64/aarch64 ABI. The fixture deployment is Linux x86_64.
    const NONBLOCK: i32 = 0o4000;
    const NOFOLLOW: i32 = 0o400000;

    #[derive(PartialEq, Eq)]
    struct Identity {
        device: u64,
        inode: u64,
    }

    impl From<Metadata> for Identity {
        fn from(metadata: Metadata) -> Self {
            Self {
                device: metadata.dev(),
                inode: metadata.ino(),
            }
        }
    }

    fn root_controlled(meta: &Metadata) -> bool {
        meta.uid() == 0 && meta.mode() & 0o022 == 0
    }

    fn refused() -> io::Error {
        io::Error::other("fixture authority identity unproved")
    }

    fn protected_runtime() -> io::Result<Identity> {
        for path in [ROOT, GUARD, RUNTIME] {
            let meta = fs::symlink_metadata(path)?;
            if !meta.is_dir() || !root_controlled(&meta) {
                return Err(refused());
            }
        }
        let meta = fs::symlink_metadata(SOCKET)?;
        if !meta.file_type().is_socket() || meta.uid() != 0 || meta.mode() & 0o006 != 0 {
            return Err(refused());
        }
        Ok(meta.into())
    }

    fn bounded_text(file: File, cap: u64) -> io::Result<String> {
        let mut text = String::new();
        if file.take(cap + 1).read_to_string(&mut text)? > cap as usize {
            return Err(refused());
        }
        Ok(text)
    }

    fn number<T: std::str::FromStr>(field: Option<&str>) -> io::Result<T> {
        field
            .and_then(|field| field.parse().ok())
            .ok_or_else(refused)
    }

    struct Peer {
        pid: i32,
        start_ticks: u64,
        executable: Identity,
        namespaces: [Identity; 3],
        process: File,
        socket: Identity,
    }

    impl Peer {
        fn open(socket: Identity) -> io::Result<Self> {
            // Fixed private record, owned and populated by the reviewed supervisor.
            // The supervisor records its verified PID and start ticks, staged
            // executable and PID/mount/network namespace device/inode pairs.
            // Reading another UID's /proc exe and ns links requires ptrace
            // access. The harness must never obtain that privilege.
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(NOFOLLOW | NONBLOCK)
                .open(PEER_RECORD)?;
            let meta = file.metadata()?;
            if !meta.is_file() || !root_controlled(&meta) {
                return Err(refused());
            }
            let text = bounded_text(file, 256)?;
            let mut fields = text.split_ascii_whitespace();
            let pid = number::<i32>(fields.next())?;
            let start_ticks = number(fields.next())?;
            let mut identity = || -> io::Result<Identity> {
                Ok(Identity {
                    device: number(fields.next())?,
                    inode: number(fields.next())?,
                })
            };
            let executable = identity()?;
            let namespaces = [identity()?, identity()?, identity()?];
            if pid <= 0 || start_ticks == 0 || fields.next().is_some() {
                return Err(refused());
            }
            let process = File::open(format!("/proc/{pid}"))?;
            if !process.metadata()?.is_dir() {
                return Err(refused());
            }
            Ok(Self {
                pid,
                start_ticks,
                executable,
                namespaces,
                process,
                socket,
            })
        }

        fn check(&self, stream: &UnixStream) -> io::Result<()> {
            let credential = stream.peer_cred()?;
            if credential.uid() != 0
                || credential.gid() != 0
                || credential.pid() != Some(self.pid)
                || protected_runtime()? != self.socket
            {
                return Err(refused());
            }
            let held = PathBuf::from(format!("/proc/self/fd/{}", self.process.as_raw_fd()));
            let current = fs::metadata(format!("/proc/{}", self.pid))?;
            let executable = fs::symlink_metadata(SUPERVISOR)?;
            if Identity::from(current) != self.process.metadata()?.into()
                || !executable.is_file()
                || !root_controlled(&executable)
                || Identity::from(executable) != self.executable
            {
                return Err(refused());
            }
            // The process name can itself contain a right parenthesis. Fields
            // after its last parenthesis start at proc stat field 3.
            let stat = bounded_text(File::open(held.join("stat"))?, 4096)?;
            let (_, tail) = stat.rsplit_once(')').ok_or_else(refused)?;
            let mut fields = tail.split_ascii_whitespace();
            let state = fields.next().ok_or_else(refused)?;
            if matches!(state, "Z" | "X" | "x")
                || number::<u64>(fields.nth(18))? != self.start_ticks
            {
                return Err(refused());
            }
            for (name, identity) in NAMESPACES.into_iter().zip(&self.namespaces) {
                let current = fs::metadata(Path::new("/proc/self/ns").join(name))?;
                if Identity::from(current) != *identity {
                    return Err(refused());
                }
            }
            Ok(())
        }
    }

    /// A single connection to the sealed namespace's supervisor, opened lazily
    /// so connecting and peer validation share the inspection deadline.
    #[derive(Default)]
    pub(crate) struct LiveTransport(Option<(UnixStream, Peer)>);

    impl LiveTransport {
        /// Validates the peer before sending and preserves uncertainty after the first attempted write.
        pub(crate) async fn exchange_with<I: InspectionIo>(
            &mut self,
            io: &mut I,
            frame: &[u8],
        ) -> Result<Vec<u8>, TransportError> {
            if frame != INSPECT {
                return Err(TransportError::Refused);
            }
            io.validate().map_err(|()| TransportError::Refused)?;
            let unresolved = TransportError::Unresolved;
            io.send(frame).await.map_err(|()| unresolved)?;
            let reply = io.receive().await.map_err(|()| unresolved)?;
            if reply == NON_START {
                return Err(TransportError::Refused);
            }
            if reply.len() != FRAME_SIZE || !reply.starts_with(&COUNTED) {
                return Err(unresolved);
            }
            Ok(reply)
        }

        fn stream(&mut self) -> Result<&mut UnixStream, TransportError> {
            self.0
                .as_mut()
                .map(|(stream, _)| stream)
                .ok_or(TransportError::Unresolved)
        }
    }

    struct Inspection<'a> {
        stream: &'a mut UnixStream,
        peer: &'a Peer,
    }

    impl InspectionIo for Inspection<'_> {
        fn validate(&mut self) -> Result<(), ()> {
            self.peer.check(self.stream).map_err(|_| ())
        }

        async fn send(&mut self, frame: &[u8]) -> Result<(), ()> {
            self.stream.write_all(frame).await.map_err(|_| ())
        }

        async fn receive(&mut self) -> Result<Vec<u8>, ()> {
            let mut reply = [0; FRAME_SIZE];
            self.stream
                .read_exact(&mut reply[..2])
                .await
                .map_err(|_| ())?;
            if reply.starts_with(&COUNTED) {
                self.stream
                    .read_exact(&mut reply[2..])
                    .await
                    .map_err(|_| ())?;
                self.validate()?;
                return Ok(reply.into());
            }
            if reply[..2] == NON_START[..2] {
                self.stream
                    .read_exact(&mut reply[2..3])
                    .await
                    .map_err(|_| ())?;
                if reply[..3] == NON_START && self.stream.read(&mut [0]).await.map_err(|_| ())? == 0
                {
                    self.validate()?;
                    return Ok(NON_START.into());
                }
            }
            Err(())
        }
    }

    impl DeadlineIo for LiveTransport {
        fn now(&self) -> tokio::time::Instant {
            tokio::time::Instant::now()
        }

        fn validate(&mut self) -> Result<(), ()> {
            let (stream, peer) = self.0.as_ref().ok_or(())?;
            peer.check(stream).map_err(|_| ())
        }

        async fn ready(&mut self) -> Result<(), ()> {
            self.stream()
                .map_err(|_| ())?
                .writable()
                .await
                .map_err(|_| ())
        }

        fn try_write(&mut self, frame: &[u8]) -> io::Result<usize> {
            self.stream().map_err(|_| refused())?.try_write(frame)
        }

        fn try_shutdown(&mut self) -> io::Result<()> {
            // Pinned Tokio delegates poll_shutdown directly to shutdown(Write).
            // A pending poll remains subject to a fresh guard on every wake.
            let stream = self.stream().map_err(|_| refused())?;
            let mut context = Context::from_waker(Waker::noop());
            match Pin::new(stream).poll_shutdown(&mut context) {
                Poll::Ready(result) => result,
                Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
            }
        }

        async fn close(&mut self) {
            Transport::close(self);
        }
    }

    impl Transport for LiveTransport {
        async fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
            let error = TransportError::Refused;
            let peer = Peer::open(protected_runtime().map_err(|_| error)?).map_err(|_| error)?;
            let mut stream = UnixStream::connect(SOCKET).await.map_err(|_| error)?;
            let reply = self
                .exchange_with(
                    &mut Inspection {
                        stream: &mut stream,
                        peer: &peer,
                    },
                    frame,
                )
                .await?;
            self.0 = Some((stream, peer));
            Ok(reply)
        }

        async fn send_commit(
            &mut self,
            frame: &[u8],
            guard: &DispatchGuard,
        ) -> Result<(), TransportError> {
            let stream = self.stream()?;
            // No reply can precede commit after a complete COUNTED frame.
            match stream.try_read(&mut [0]) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                _ => return Err(TransportError::Unresolved),
            }
            guarded_write(self, frame, guard).await
        }

        async fn finish(&mut self, guard: &DispatchGuard) -> Result<Terminal, TransportError> {
            guarded_shutdown(self, guard).await?;
            let stream = self.stream()?;
            // Read at most one excess byte; complete terminal needs response EOF.
            let mut bytes = Vec::with_capacity(4);
            let received = stream
                .take(4)
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| TransportError::Unresolved)?;
            if received > 3 {
                return Err(TransportError::Unresolved);
            }
            self.validate().map_err(|()| TransportError::Unresolved)?;
            Ok(Terminal { bytes, eof: true })
        }

        fn close(&mut self) {
            self.0 = None;
        }
    }

    /// Separate one-way FIFO. The private deployment proves an empty pipe,
    /// sole writer custody, and continuous supervisor drainage before arming.
    #[derive(Default)]
    pub(crate) struct LiveEvidence {
        writer: Option<File>,
        remaining: usize,
    }

    impl SupervisorEvidence for LiveEvidence {
        fn reserve(&mut self, records: usize, max_bytes: usize) -> Result<(), ()> {
            if records != 2 || max_bytes != 96 || self.writer.is_some() {
                return Err(());
            }
            let _ = protected_runtime().map_err(|_| ())?;
            let writer = OpenOptions::new()
                .write(true)
                .custom_flags(NOFOLLOW | NONBLOCK)
                .open(EVIDENCE)
                .map_err(|_| ())?;
            let metadata = writer.metadata().map_err(|_| ())?;
            let stderr = fs::metadata("/proc/self/fd/2").map_err(|_| ())?;
            if metadata.uid() != 0
                || !metadata.file_type().is_fifo()
                || metadata.mode() & 0o007 != 0
                || Identity::from(metadata) == stderr.into()
            {
                return Err(());
            }
            self.writer = Some(writer);
            self.remaining = records;
            Ok(())
        }

        fn emit(&mut self, record: EvidenceRecord) -> Result<(), ()> {
            let bytes = evidence_bytes(record).ok_or(())?;
            self.remaining = self.remaining.checked_sub(1).ok_or(())?;
            let written = self
                .writer
                .as_ref()
                .ok_or(())?
                .write(bytes)
                .map_err(|_| ())?;
            // Each fixed record is an atomic nonblocking PIPE_BUF write.
            if written != bytes.len() {
                return Err(());
            }
            Ok(())
        }

        fn evidence_lost(&mut self) {
            // A missing expected record followed by EOF requires escalation.
            // The supervisor also treats unclassified early EOF as unresolved.
            self.writer = None;
            self.remaining = 0;
        }
    }

    /// Private supervisor-captured stderr. Only an unbuffered pipe is permitted.
    pub(crate) struct LiveReport(Sender);

    impl LiveReport {
        pub(crate) fn open() -> io::Result<Self> {
            let file = OpenOptions::new()
                .write(true)
                .custom_flags(NONBLOCK)
                .open("/proc/self/fd/2")?;
            if !file.metadata()?.file_type().is_fifo() {
                return Err(refused());
            }
            Ok(Self(Sender::from_file(file)?))
        }

        pub(crate) fn note(&self, line: std::fmt::Arguments<'_>) {
            let _ = self.0.try_write(line.to_string().as_bytes());
        }
    }

    impl ReportIo for &LiveReport {
        async fn write_all(&mut self, bytes: &[u8]) -> Result<(), ()> {
            // A report fits within PIPE_BUF. A nonblocking pipe accepts the
            // complete line atomically or returns WouldBlock without writing.
            if bytes.len() > 96 {
                return Err(());
            }
            loop {
                self.0.writable().await.map_err(|_| ())?;
                match self.0.try_write(bytes) {
                    Ok(count) if count == bytes.len() => return Ok(()),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    _ => return Err(()),
                }
            }
        }

        async fn flush(&mut self) -> Result<(), ()> {
            // The atomic pipe write already submitted every byte to the kernel.
            Ok(())
        }

        // Readiness and nonblocking writes run in the calling future. After it
        // is dropped there is no worker, queued write or flush to join.
        fn cancel(&mut self) {}
        async fn join(&mut self) {}
    }
}

#[cfg(target_os = "linux")]
pub(super) use linux::{LiveEvidence, LiveReport, LiveTransport};

/// The unrenewable absolute transport deadline and cancellation state.
pub(super) struct DispatchGuard {
    /// Unrenewable monotonic absolute deadline for this invocation.
    pub(super) deadline: tokio::time::Instant,
    /// Cancellation, if owned by the invocation.
    pub(super) cancel: Option<tokio::sync::watch::Receiver<bool>>,
}

/// Injectable effect boundary shared by guarded writes and shutdown.
pub(super) trait DeadlineIo {
    /// Current monotonic time for the guard comparison.
    fn now(&self) -> tokio::time::Instant;
    /// Synchronously revalidates the peer before an effect.
    fn validate(&mut self) -> Result<(), ()>;
    /// Waits for readiness; a wake must be followed by another deadline check.
    async fn ready(&mut self) -> Result<(), ()>;
    /// Makes one nonblocking write attempt immediately after the guard check.
    fn try_write(&mut self, frame: &[u8]) -> std::io::Result<usize>;
    /// Makes one nonblocking half-close attempt immediately after the guard check.
    fn try_shutdown(&mut self) -> std::io::Result<()>;
    /// Closes the connection; closure may itself deliver EOF.
    async fn close(&mut self);
}

impl DispatchGuard {
    fn check(&self, now: tokio::time::Instant) -> Result<(), TransportError> {
        if now >= self.deadline || self.cancel.as_ref().is_some_and(|cancel| *cancel.borrow()) {
            return Err(TransportError::Unresolved);
        }
        Ok(())
    }

    async fn ready(&self, io: &mut impl DeadlineIo) -> Result<(), TransportError> {
        use std::future::pending;
        self.check(io.now())?;
        let cancelled = async {
            if let Some(mut cancel) = self.cancel.clone()
                && cancel.wait_for(|requested| *requested).await.is_ok()
            {
                return;
            }
            pending::<()>().await;
        };
        tokio::select! {
            biased;
            () = cancelled => return Err(TransportError::Unresolved),
            () = tokio::time::sleep_until(self.deadline) => return Err(TransportError::Unresolved),
            ready = io.ready() => ready.map_err(|()| TransportError::Unresolved)?,
        }
        self.check(io.now())?;
        io.validate().map_err(|()| TransportError::Unresolved)?;
        self.check(io.now())
    }
}

/// Writes only while the original absolute guard remains valid.
pub(super) async fn guarded_write<I: DeadlineIo>(
    io: &mut I,
    mut frame: &[u8],
    guard: &DispatchGuard,
) -> Result<(), TransportError> {
    while !frame.is_empty() {
        guard.ready(io).await?;
        match io.try_write(frame) {
            Ok(count) if (1..=frame.len()).contains(&count) => frame = &frame[count..],
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) => {}
            _ => return Err(TransportError::Unresolved),
        }
    }
    Ok(())
}

/// Half-closes only while the same original guard remains valid.
pub(super) async fn guarded_shutdown<I: DeadlineIo>(
    io: &mut I,
    guard: &DispatchGuard,
) -> Result<(), TransportError> {
    loop {
        guard.ready(io).await?;
        match io.try_shutdown() {
            Ok(()) => return Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) => {}
            _ => return Err(TransportError::Unresolved),
        }
    }
}

/// Returns the fixed, bounded supervisor record for an evidence event.
pub(super) fn evidence_bytes(record: EvidenceRecord) -> Option<&'static [u8]> {
    use super::command::ReaderCutoff;
    Some(match record {
        EvidenceRecord::Cutoff(ReaderCutoff::Closed) => b"F4 cutoff Closed\n",
        EvidenceRecord::Cutoff(ReaderCutoff::Unproved) => b"F4 cutoff Unproved\n",
        EvidenceRecord::JoinOverdue => b"F4 join overdue\n",
    })
}
