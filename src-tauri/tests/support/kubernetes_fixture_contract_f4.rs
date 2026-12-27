//! Offline contracts for the contained fixture socket authority.

use super::super::f4_gate::{SocketOperation, command_vector};
use std::path::Path;

fn assert_ss(executable: &str) {
    let path = Path::new(executable);
    assert!(path.is_absolute());
    assert_eq!(path.file_name().and_then(|name| name.to_str()), Some("ss"));
}

#[tokio::test]
async fn inspect_selects_the_exact_arguments() {
    let vector = command_vector(SocketOperation::Inspect)
        .unwrap_or_else(|| panic!("the helper must select the inspection vector"));
    assert_ss(vector.executable);
    assert_eq!(
        vector.arguments,
        [
            "-H",
            "-nt",
            "state",
            "established",
            "dst",
            "10.79.0.1",
            "dport",
            "=",
            ":6443"
        ]
    );
}

#[tokio::test]
async fn reset_selects_the_exact_arguments() {
    let vector = command_vector(SocketOperation::Reset)
        .unwrap_or_else(|| panic!("the helper must select the reset vector"));
    assert_ss(vector.executable);
    assert_eq!(
        vector.arguments,
        [
            "-K",
            "state",
            "established",
            "dst",
            "10.79.0.1",
            "dport",
            "=",
            ":6443"
        ]
    );
}

#[tokio::test]
async fn both_operations_use_the_same_executable() {
    let inspect = command_vector(SocketOperation::Inspect)
        .unwrap_or_else(|| panic!("the helper must select the inspection vector"));
    let reset = command_vector(SocketOperation::Reset)
        .unwrap_or_else(|| panic!("the helper must select the reset vector"));
    assert_eq!(inspect.executable, reset.executable);
}

use super::super::f4_gate::{Authority, CommandVector, Gate, GateEnvironment, Observation};

const CHECKS: [Authority; 18] = [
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

fn report_line(count: &str) -> Vec<u8> {
    format!("Fixture established socket count: {count}\n").into_bytes()
}

struct World {
    now: u64,
    deadlines: [u64; 5],
    denied: Option<Authority>,
    checked: Vec<Authority>,
    calls: Vec<(SocketOperation, String, Vec<String>)>,
    runner_limits: Vec<(Duration, Duration, usize)>,
    runner_probe: Option<Rc<RunnerProbe>>,
    hold_operation: Option<SocketOperation>,
    output: Vec<u8>,
    stderr: Vec<u8>,
    success: bool,
    inspection_started: bool,
    panic_inspection: bool,
    reset_started: bool,
    capture_complete: bool,
    reaped: bool,
    helper_record: bool,
    harness_report: Option<Vec<u8>>,
    journal: bool,
    deny_during_journal: Option<Authority>,
    advance_during_journal: u64,
    advance_inspection: u64,
    advance_reset: u64,
    advance_count_report: u64,
    advance_harness_report: u64,
    events: Vec<String>,
}

impl Default for World {
    fn default() -> Self {
        Self {
            now: 0,
            deadlines: [1_000_000; 5],
            denied: None,
            checked: Vec::new(),
            calls: Vec::new(),
            runner_limits: Vec::new(),
            runner_probe: None,
            hold_operation: None,
            output: b"ESTAB 0 0 synthetic\n".to_vec(),
            stderr: Vec::new(),
            success: true,
            inspection_started: true,
            panic_inspection: false,
            reset_started: true,
            capture_complete: true,
            reaped: true,
            helper_record: true,
            harness_report: Some(report_line("1")),
            journal: true,
            deny_during_journal: None,
            advance_during_journal: 0,
            advance_inspection: 0,
            advance_reset: 0,
            advance_count_report: 0,
            advance_harness_report: 0,
            events: Vec::new(),
        }
    }
}

impl GateEnvironment for World {
    fn now_ms(&self) -> u64 {
        self.now
    }
    fn deadlines_ms(&self) -> [u64; 5] {
        self.deadlines
    }
    fn authorized(&mut self, check: Authority) -> bool {
        self.checked.push(check);
        self.denied != Some(check)
    }
    async fn run(
        &mut self,
        operation: SocketOperation,
        vector: &CommandVector,
        limits: CommandLimits,
    ) -> Observation {
        self.runner_limits
            .push((limits.run, limits.reap, limits.output));
        self.events.push(format!("run:{operation:?}"));
        assert!(
            !(operation == SocketOperation::Inspect && self.panic_inspection),
            "synthetic inspection panic"
        );
        self.now += if operation == SocketOperation::Inspect {
            self.advance_inspection
        } else {
            self.advance_reset
        };
        self.calls.push((
            operation,
            vector.executable.into(),
            vector.arguments.iter().map(|s| (*s).into()).collect(),
        ));
        if self.hold_operation == Some(operation)
            && let Some(probe) = &self.runner_probe
        {
            probe.running.wait().await;
        }
        let started = if operation == SocketOperation::Inspect {
            self.inspection_started
        } else {
            self.reset_started
        };
        Observation {
            started,
            stdout: if started {
                self.output.clone()
            } else {
                Vec::new()
            },
            stderr: if started {
                self.stderr.clone()
            } else {
                Vec::new()
            },
            success: started && self.success,
            capture_complete: self.capture_complete,
            reaped: started && self.reaped,
        }
    }
    fn on_uncertain(&mut self, _operation: SocketOperation) {
        if let Some(probe) = &self.runner_probe {
            probe.latched.set(probe.latched.get() + 1);
        }
    }
    fn terminate(&mut self, _operation: SocketOperation) {
        if let Some(probe) = &self.runner_probe {
            probe.terminated.set(probe.terminated.get() + 1);
        }
    }
    async fn reap(&mut self, _operation: SocketOperation, limit: Duration) -> bool {
        if let Some(probe) = &self.runner_probe {
            probe.reap_limit.set(Some(limit));
            probe.reap.wait().await;
        }
        true
    }
    fn record_count(&mut self, count: &str) -> bool {
        self.events.push(format!("record:{count}"));
        self.now += self.advance_count_report;
        self.helper_record
    }
    fn harness_report(&mut self) -> Option<Vec<u8>> {
        self.events.push("harness-report".into());
        self.now += self.advance_harness_report;
        self.harness_report.clone()
    }
    fn journal_reset(&mut self) -> bool {
        self.events.push("journal".into());
        if let Some(check) = self.deny_during_journal {
            self.denied = Some(check);
        }
        self.now += self.advance_during_journal;
        self.journal
    }
}

async fn inspect(gate: &mut Gate, world: &mut World, count: u64) -> Vec<u8> {
    let counted = gate
        .frame(&[1, 1], world)
        .await
        .unwrap_or_else(|error| panic!("authorized inspection must succeed: {error:?}"));
    assert_eq!(counted.len(), 26);
    assert_eq!(&counted[..2], &[1, 2]);
    assert_eq!(&counted[2..10], &count.to_be_bytes());
    let mut commit = counted;
    commit[1] = 3;
    commit
}

async fn authorized_exchange() {
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1).await;
    assert_eq!(world.calls.len(), 1);
    assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
    assert_eq!(world.calls.len(), 1, "commit alone must not dispatch");
    assert!(!world.events.contains(&"journal".into()));
    assert_eq!(gate.eof(&mut world).await, Ok(vec![1, 4, 1]));
    assert_eq!(world.calls.len(), 2);
    assert_eq!(
        world.runner_limits,
        [(Duration::from_secs(10), Duration::from_secs(5), 64 * 1024); 2]
    );
    assert_eq!(world.calls[0].0, SocketOperation::Inspect);
    assert_eq!(world.calls[1].0, SocketOperation::Reset);
    assert_eq!(world.calls[0].1, world.calls[1].1);
    assert_ss(&world.calls[0].1);
    assert_eq!(
        world.calls[0].2,
        [
            "-H",
            "-nt",
            "state",
            "established",
            "dst",
            "10.79.0.1",
            "dport",
            "=",
            ":6443"
        ]
    );
    assert_eq!(
        world.calls[1].2,
        [
            "-K",
            "state",
            "established",
            "dst",
            "10.79.0.1",
            "dport",
            "=",
            ":6443"
        ]
    );
    assert_eq!(
        world.events,
        [
            "run:Inspect",
            "record:1",
            "harness-report",
            "journal",
            "run:Reset"
        ]
    );
    for check in CHECKS {
        assert!(world.checked.iter().filter(|&&c| c == check).count() >= 2);
    }
    assert!(gate.frame(&commit, &mut world).await.is_err());
    assert_eq!(world.calls.len(), 2);
}

#[tokio::test]
async fn helper_authorized_exchange_captures_fixed_vectors_and_order() {
    authorized_exchange().await;
}

#[tokio::test]
async fn helper_rejects_reset_first_and_bad_frames_without_dispatch() {
    authorized_exchange().await;
    for frame in [
        vec![1, 3],
        vec![],
        vec![1],
        vec![2, 1],
        vec![1, 5],
        vec![1, 1, 0],
        vec![1, 1, b'-', b'K'],
        vec![0; 129],
    ] {
        let mut gate = Gate::new();
        let mut world = World::default();
        assert!(
            gate.frame(&frame, &mut world).await.is_err(),
            "frame length {}",
            frame.len()
        );
        assert!(world.calls.is_empty());
    }
}

#[tokio::test]
async fn helper_rejects_duplicate_and_partial_frames_after_inspection() {
    authorized_exchange().await;
    for frame in [vec![1, 1], vec![1, 3], vec![1, 4], vec![1, 3, 0]] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let _commit = inspect(&mut gate, &mut world, 1).await;
        assert!(gate.frame(&frame, &mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
    }
}

#[tokio::test]
async fn helper_rejects_forged_foreign_expired_and_duplicate_receipts() {
    authorized_exchange().await;
    for case in 0..5 {
        let mut gate = Gate::new();
        let mut world = World::default();
        let mut commit = inspect(&mut gate, &mut world, 1).await;
        match case {
            0 => commit[9] = 2,
            1 => commit[10] ^= 1,
            2 => world.now = 5_001,
            3 => world.harness_report = Some(report_line("2")),
            _ => world.harness_report = None,
        }
        let sent = gate.frame(&commit, &mut world).await;
        assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
    }
    let mut first = Gate::new();
    let mut second = Gate::new();
    let mut first_world = World::default();
    let mut second_world = World::default();
    let foreign = inspect(&mut first, &mut first_world, 1).await;
    let local = inspect(&mut second, &mut second_world, 1).await;
    assert_ne!(&foreign[10..], &local[10..], "receipts must be fresh");
    let sent = second.frame(&foreign, &mut second_world).await;
    assert!(sent.is_err() || second.eof(&mut second_world).await.is_err());
    assert_eq!(second_world.calls.len(), 1);
}

#[tokio::test]
async fn helper_inspection_refusals_never_dispatch_reset() {
    authorized_exchange().await;
    for case in 0..6 {
        let mut gate = Gate::new();
        let mut world = World::default();
        match case {
            0 => world.success = false,
            1 => world.output = vec![0xff],
            2 => world.output = vec![b'x'; 65_537],
            3 => {
                world.output = vec![b'x'; 32_768];
                world.stderr = vec![b'x'; 32_769];
            }
            4 => world.helper_record = false,
            _ => {
                world.output.clear();
                world.harness_report = Some(report_line("0"));
            }
        }
        let result = gate.frame(&[1, 1], &mut world).await;
        if case == 5 {
            let counted = result.unwrap_or_else(|error| {
                panic!("zero count must be recorded and reported: {error:?}")
            });
            assert_eq!(&counted[2..10], &0_u64.to_be_bytes());
            let mut commit = counted;
            commit[1] = 3;
            let sent = gate.frame(&commit, &mut world).await;
            assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
            assert!(world.events.contains(&"record:0".into()));
        } else {
            assert!(result.is_err());
        }
        assert_eq!(world.calls.len(), 1);
    }
}

#[tokio::test]
async fn helper_rechecks_every_authority_before_each_dispatch() {
    authorized_exchange().await;
    for check in CHECKS {
        let mut gate = Gate::new();
        let mut world = World {
            denied: Some(check),
            ..World::default()
        };
        assert!(gate.frame(&[1, 1], &mut world).await.is_err());
        assert!(world.calls.is_empty(), "{check:?}");
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        world.denied = Some(check);
        let sent = gate.frame(&commit, &mut world).await;
        assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1, "{check:?}");
    }
}

#[tokio::test]
async fn helper_requires_clean_timely_eof_after_one_commit() {
    authorized_exchange().await;
    for case in 0..4 {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
        match case {
            0 => {
                assert!(gate.frame(&[0], &mut world).await.is_err());
            }
            1 => {
                assert!(gate.frame(&commit, &mut world).await.is_err());
            }
            2 => {
                assert!(gate.frame(&commit[..3], &mut world).await.is_err());
            }
            _ => {
                world.now = 5_001;
            }
        }
        assert!(gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
    }
}

#[tokio::test]
async fn helper_requires_flushed_intent_before_reset() {
    authorized_exchange().await;
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1).await;
    world.journal = false;
    let sent = gate.frame(&commit, &mut world).await;
    assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
    assert_eq!(world.calls.len(), 1);
    assert!(world.events.contains(&"journal".into()));
    assert!(gate.frame(&commit, &mut world).await.is_err());
    assert!(gate.eof(&mut world).await.is_err());
    assert_eq!(
        world.calls.len(),
        1,
        "a failed journal cannot rearm the receipt"
    );
}

// The peer below calls the same helper gate tested above. It opens no sockets
// and records every frame independently of the client under test.
use super::super::{
    command::{CommandLimits, ReaderWatch},
    f4::{Client, CountReporter, Terminal, Transport, TransportError},
};
use super::{Api, limits, run_with};
use bronzepilot::kubernetes::KubernetesSessionStore;
use std::{cell::RefCell, future::pending, rc::Rc, time::Duration};
use tokio::sync::watch;

struct PeerState {
    gate: Gate,
    world: World,
    frames: Vec<Vec<u8>>,
    fault: Option<PeerFault>,
    cancel: Option<watch::Sender<bool>>,
    hold: Option<Rc<TransportHold>>,
    observed_deadline: Option<tokio::time::Instant>,
}

#[derive(Clone, Copy, Debug)]
enum PeerFault {
    MissingEof,
    LostAfterDispatch,
    MalformedAfterDispatch,
    PartialAfterDispatch,
    FailedStartedReset,
    PanicAfterDispatch,
    CancelAfterDispatch,
    LostReapAfterDispatch,
    LateSettlement,
    ProvedNonStart,
    TruncatedNonStart,
    TruncatedSuccess,
    ExtraSuccess,
    ExtraNonStart,
    NoResponseEof,
    EarlyTerminal,
    InspectionLost,
    #[cfg(target_os = "linux")]
    LiveInspectionLost,
    InspectionCapture,
    InspectionReap,
    InspectionTimeout,
    InspectionPanic,
    StalledCommit,
    DelayedReceiptAndStalledCommit,
    StalledTerminalEof,
}

#[derive(Default)]
struct TransportHold {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    active: Cell<bool>,
    finished: Cell<bool>,
}
#[derive(Default)]
struct RunnerProbe {
    running: Rc<TransportHold>,
    reap: Rc<TransportHold>,
    latched: Cell<usize>,
    terminated: Cell<usize>,
    reap_limit: Cell<Option<Duration>>,
}

struct PendingTransport(Rc<TransportHold>);
impl Drop for PendingTransport {
    fn drop(&mut self) {
        self.0.active.set(false);
    }
}
impl TransportHold {
    async fn wait(self: &Rc<Self>) {
        self.active.set(true);
        let _owned = PendingTransport(self.clone());
        self.entered.notify_one();
        self.release.notified().await;
        self.finished.set(true);
    }
}

struct SyntheticPeer(Rc<RefCell<PeerState>>);

// Move the connection's state out during an await; restore it even if the
// operation is cancelled, without retaining a RefCell guard across an await.
struct PeerLease {
    shared: Rc<RefCell<PeerState>>,
    gate: Option<Gate>,
    world: Option<World>,
}
impl PeerLease {
    fn take(shared: &Rc<RefCell<PeerState>>) -> Self {
        let mut state = shared.borrow_mut();
        let gate = std::mem::replace(&mut state.gate, Gate::new());
        let world = std::mem::take(&mut state.world);
        Self {
            shared: shared.clone(),
            gate: Some(gate),
            world: Some(world),
        }
    }
    fn parts(&mut self) -> (&mut Gate, &mut World) {
        (
            self.gate.as_mut().unwrap_or_else(|| panic!("owned gate")),
            self.world.as_mut().unwrap_or_else(|| panic!("owned world")),
        )
    }
}
impl Drop for PeerLease {
    fn drop(&mut self) {
        if let (Some(gate), Some(world)) = (self.gate.take(), self.world.take()) {
            let mut state = self.shared.borrow_mut();
            state.gate = gate;
            state.world = world;
        }
    }
}

impl Transport for SyntheticPeer {
    async fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        {
            let mut state = self.0.borrow_mut();
            state.frames.push(frame.to_vec());
            if matches!(state.fault, Some(PeerFault::EarlyTerminal)) {
                return Ok(vec![1, 4, 1]);
            }
            if frame.get(1) == Some(&3) {
                return Err(TransportError::Refused);
            }
        }
        let fault = self.0.borrow().fault;
        #[cfg(target_os = "linux")]
        if matches!(fault, Some(PeerFault::LiveInspectionLost)) {
            let mut transport = super::super::f4::LiveTransport::default();
            let mut io = InspectionFixture {
                case: InspectionCase::Lost,
                sends: 0,
            };
            return transport.exchange_with(&mut io, frame).await;
        }
        let mut lease = PeerLease::take(&self.0);
        let (gate, world) = lease.parts();
        match fault {
            Some(PeerFault::InspectionCapture) => world.capture_complete = false,
            Some(PeerFault::InspectionReap) => world.reaped = false,
            Some(PeerFault::InspectionTimeout) => {
                world.hold_operation = Some(SocketOperation::Inspect);
                world.runner_probe = Some(Rc::new(RunnerProbe::default()));
            }
            Some(PeerFault::InspectionPanic) => world.panic_inspection = true,
            _ => {}
        }
        let response = gate
            .frame(frame, world)
            .await
            .map_err(|error| match error {
                super::super::f4_gate::FrameError::Refused => TransportError::Refused,
                super::super::f4_gate::FrameError::Unresolved => TransportError::Unresolved,
            })?;
        drop(lease);
        if matches!(fault, Some(PeerFault::DelayedReceiptAndStalledCommit)) {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        if matches!(fault, Some(PeerFault::InspectionLost)) {
            Err(TransportError::Unresolved)
        } else {
            Ok(response)
        }
    }

    async fn send_commit(
        &mut self,
        frame: &[u8],
        guard: &super::super::f4::DispatchGuard,
    ) -> Result<(), TransportError> {
        self.0.borrow_mut().observed_deadline = Some(guard.deadline);
        let hold = {
            let state = self.0.borrow();
            if matches!(
                state.fault,
                Some(PeerFault::StalledCommit | PeerFault::DelayedReceiptAndStalledCommit)
            ) {
                state.hold.clone()
            } else {
                None
            }
        };
        if let Some(hold) = hold {
            hold.wait().await;
        }
        {
            let mut state = self.0.borrow_mut();
            state.frames.push(frame.to_vec());
            if frame.get(1) != Some(&3) {
                return Err(TransportError::Refused);
            }
            state.world.events.push("write-commit".into());
        }
        let mut lease = PeerLease::take(&self.0);
        let (gate, world) = lease.parts();
        gate.frame(frame, world)
            .await
            .map(|_| ())
            .map_err(|_| TransportError::Refused)
    }

    async fn finish(
        &mut self,
        _guard: &super::super::f4::DispatchGuard,
    ) -> Result<Terminal, TransportError> {
        let fault = self.0.borrow().fault;
        if matches!(fault, Some(PeerFault::MissingEof)) {
            return pending().await;
        }
        {
            let mut state = self.0.borrow_mut();
            state.world.events.push("half-close".into());
            if matches!(
                fault,
                Some(
                    PeerFault::ProvedNonStart
                        | PeerFault::TruncatedNonStart
                        | PeerFault::ExtraNonStart
                )
            ) {
                state.world.reset_started = false;
            }
            if matches!(fault, Some(PeerFault::LostReapAfterDispatch)) {
                state.world.reaped = false;
            }
            if matches!(fault, Some(PeerFault::FailedStartedReset)) {
                state.world.success = false;
            }
        }
        let result = {
            let mut lease = PeerLease::take(&self.0);
            let (gate, world) = lease.parts();
            gate.eof(world).await
        };
        if matches!(fault, Some(PeerFault::CancelAfterDispatch))
            && let Some(cancel) = &self.0.borrow().cancel
        {
            let _ = cancel.send(true);
        }
        if matches!(fault, Some(PeerFault::StalledTerminalEof)) {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let hold = self.0.borrow().hold.clone();
            if let Some(hold) = hold {
                hold.wait().await;
            }
        }
        if matches!(fault, Some(PeerFault::LateSettlement)) {
            tokio::time::sleep(Duration::from_secs(6)).await;
            return result
                .map(|bytes| Terminal { bytes, eof: true })
                .map_err(|_| TransportError::Unresolved);
        }
        match fault {
            Some(PeerFault::TruncatedNonStart | PeerFault::TruncatedSuccess) => result
                .map(|bytes| Terminal {
                    bytes: bytes[..2].to_vec(),
                    eof: true,
                })
                .map_err(|_| TransportError::Unresolved),
            Some(PeerFault::ExtraSuccess | PeerFault::ExtraNonStart) => result
                .map(|mut bytes| {
                    bytes.push(0);
                    Terminal { bytes, eof: true }
                })
                .map_err(|_| TransportError::Unresolved),
            Some(PeerFault::NoResponseEof) => result
                .map(|bytes| Terminal { bytes, eof: false })
                .map_err(|_| TransportError::Unresolved),
            Some(PeerFault::LostAfterDispatch | PeerFault::CancelAfterDispatch) => {
                Err(TransportError::Unresolved)
            }
            Some(PeerFault::MalformedAfterDispatch) => Ok(Terminal {
                bytes: vec![1, 99, 1],
                eof: true,
            }),
            Some(PeerFault::PartialAfterDispatch) => Ok(Terminal {
                bytes: vec![1, 4],
                eof: true,
            }),
            Some(PeerFault::PanicAfterDispatch) => panic!("synthetic peer panic after dispatch"),
            _ => result
                .map(|bytes| Terminal { bytes, eof: true })
                .map_err(|_| TransportError::Unresolved),
        }
    }
}

#[derive(Clone, Copy)]
enum ReportMode {
    Flush,
    FailWrite,
    FailFlush,
    Block,
    Cancel,
}

struct SyntheticReporter {
    state: Rc<RefCell<PeerState>>,
    mode: ReportMode,
    cancel: watch::Sender<bool>,
}

impl CountReporter for SyntheticReporter {
    async fn cancel_and_join(&mut self) {}
    async fn record(&mut self, count: &str) -> Result<(), ()> {
        self.state
            .borrow_mut()
            .world
            .events
            .push(format!("harness-start:{count}"));
        match self.mode {
            ReportMode::FailWrite => Err(()),
            ReportMode::FailFlush => {
                self.state
                    .borrow_mut()
                    .world
                    .events
                    .push("harness-write".into());
                Err(())
            }
            ReportMode::Block => pending().await,
            ReportMode::Cancel => {
                let _ = self.cancel.send(true);
                pending().await
            }
            ReportMode::Flush => {
                let mut state = self.state.borrow_mut();
                state.world.events.push(format!("harness-flushed:{count}"));
                state.world.harness_report = Some(report_line(count));
                Ok(())
            }
        }
    }
}

fn reader(sessions: &KubernetesSessionStore) -> ReaderWatch<'_> {
    ReaderWatch {
        sessions,
        session_id: "none",
        subscription_id: "none",
        latched: &|_| {},
        overdue: &|_| {},
    }
}

async fn harness_exchange(rows: usize, mode: ReportMode) {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            output: b"ESTAB 0 0 synthetic\n".repeat(rows),
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: None,
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode,
        cancel: sender,
    };
    let mut lifecycle = ready_lifecycle();
    let operation_limits = CommandLimits {
        run: Duration::from_secs(10),
        reap: Duration::from_secs(5),
        output: 64 * 1024,
    };
    let start = tokio::time::Instant::now();
    let result = run_with(&api, limits(), receiver, async |owned| {
        owned
            .interrupt_sockets_f4(
                &mut client,
                operation_limits,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await
    })
    .await;
    let observed = state.borrow();
    assert_eq!(
        observed.frames.first().map(Vec::as_slice),
        Some(&[1, 1][..])
    );
    assert_eq!(
        observed.world.calls.first().map(|call| call.0),
        Some(SocketOperation::Inspect)
    );
    assert!(
        observed
            .world
            .events
            .contains(&format!("harness-start:{rows}"))
    );
    let successful = rows > 0 && matches!(mode, ReportMode::Flush);
    assert_eq!(result.is_ok(), successful);
    let commits = observed
        .frames
        .iter()
        .filter(|frame| frame.get(1) == Some(&3))
        .count();
    assert_eq!(commits, usize::from(successful));
    assert_eq!(
        observed
            .world
            .calls
            .iter()
            .filter(|call| call.0 == SocketOperation::Reset)
            .count(),
        usize::from(successful)
    );
    if successful {
        let flushed = observed
            .world
            .events
            .iter()
            .position(|event| event == &format!("harness-flushed:{rows}"));
        let half_close = observed
            .world
            .events
            .iter()
            .position(|event| event == "half-close");
        let reset = observed
            .world
            .events
            .iter()
            .position(|event| event == "run:Reset");
        assert!(flushed.is_some() && half_close.is_some() && reset.is_some());
        assert!(flushed < half_close && half_close < reset);
    }
    if matches!(mode, ReportMode::Block) {
        assert!(
            start.elapsed() <= Duration::from_secs(5),
            "blocked reporting must remain bounded"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn harness_zero_reports_before_refusing_commit() {
    harness_exchange(0, ReportMode::Flush).await;
}
#[tokio::test(start_paused = true)]
async fn harness_one_reports_before_one_commit() {
    harness_exchange(1, ReportMode::Flush).await;
}
#[tokio::test(start_paused = true)]
async fn harness_twelve_reports_before_one_commit() {
    harness_exchange(12, ReportMode::Flush).await;
}
#[tokio::test(start_paused = true)]
async fn harness_failed_write_prevents_commit() {
    harness_exchange(1, ReportMode::FailWrite).await;
}
#[tokio::test(start_paused = true)]
async fn harness_failed_flush_prevents_commit() {
    harness_exchange(1, ReportMode::FailFlush).await;
}
#[tokio::test(start_paused = true)]
async fn harness_blocked_report_expires_without_commit() {
    harness_exchange(1, ReportMode::Block).await;
}
#[tokio::test(start_paused = true)]
async fn harness_cancelled_report_prevents_commit() {
    harness_exchange(1, ReportMode::Cancel).await;
}

#[tokio::test]
async fn helper_recovery_with_outstanding_intent_never_rearms_or_replays() {
    authorized_exchange().await;
    let mut gate = Gate::recover_unresolved_intent();
    let mut world = World::default();
    assert!(gate.frame(&[1, 1], &mut world).await.is_err());
    assert!(gate.eof(&mut world).await.is_err());
    assert!(world.calls.is_empty());
    assert!(!world.events.contains(&"journal".into()));
}

#[tokio::test]
async fn helper_refuses_receipt_at_and_after_absolute_expiry() {
    authorized_exchange().await;
    for now in [5_000, 5_001] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        world.now = now;
        let sent = gate.frame(&commit, &mut world).await;
        assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
    }
}

#[tokio::test]
async fn helper_rejects_commit_with_trailing_byte_before_eof() {
    authorized_exchange().await;
    let mut gate = Gate::new();
    let mut world = World::default();
    let mut commit = inspect(&mut gate, &mut world, 1).await;
    commit.push(0);
    let sent = gate.frame(&commit, &mut world).await;
    assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
    assert_eq!(world.calls.len(), 1);
    assert!(!world.events.contains(&"journal".into()));
}

use super::super::{
    command::ReaderCutoff,
    f4::{UnresolvedLifecycle, settle_unresolved},
    ownership::{Cause, WatchPod},
};
use std::cell::Cell;

async fn harness_uncertain(fault: PeerFault) {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(fault),
        cancel: Some(sender.clone()),
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let mut lifecycle = ready_lifecycle();
    let latch_count = Cell::new(0);
    let cutoff = Cell::new(None);
    let latch = |value| {
        latch_count.set(latch_count.get() + 1);
        cutoff.set(Some(value));
    };
    let result = run_with(&api, limits(), receiver, async |owned| {
        let watch = ReaderWatch {
            sessions: &sessions,
            session_id: "none",
            subscription_id: "none",
            latched: &latch,
            overdue: &|_| {},
        };
        let outcome = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(
            owned.interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                watch,
                &mut reporter,
                &mut lifecycle,
            ),
        ))
        .await;
        if matches!(fault, PeerFault::PanicAfterDispatch) {
            assert!(outcome.is_err(), "panic must propagate after cleanup");
        } else {
            assert_eq!(
                outcome
                    .as_ref()
                    .ok()
                    .and_then(|result| result.as_ref().err())
                    .map(|failure| failure.cause),
                Some(Cause::Unresolved)
            );
        }
        assert_eq!(latch_count.get(), 1);
        assert_eq!(cutoff.get(), Some(ReaderCutoff::Unproved));
        let requests = api.requests().len();
        assert!(owned.create_watch_pod(WatchPod::Resumed).await.is_err());
        assert_eq!(api.requests().len(), requests);
        let frames = state.borrow().frames.len();
        let retry_watch = ReaderWatch {
            sessions: &sessions,
            session_id: "none",
            subscription_id: "none",
            latched: &latch,
            overdue: &|_| {},
        };
        let retry = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                retry_watch,
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            retry.err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        assert_eq!(
            state.borrow().frames.len(),
            frames,
            "uncertainty forbids replay"
        );
        assert_eq!(latch_count.get(), 1);
        match outcome {
            Ok(outcome) => outcome,
            Err(_) => Err(super::super::ownership::Failure {
                step: super::super::ownership::Step::SocketCommand,
                cause: Cause::Unresolved,
            }),
        }
    })
    .await;
    let failure = result
        .err()
        .unwrap_or_else(|| panic!("uncertain settlement cannot succeed"));
    assert_eq!(
        failure.run.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(
        failure.cleanup.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    let state = state.borrow();
    assert_eq!(
        state
            .frames
            .iter()
            .filter(|frame| frame.get(1) == Some(&3))
            .count(),
        1
    );
    let resets = state
        .world
        .calls
        .iter()
        .filter(|call| call.0 == SocketOperation::Reset)
        .count();
    let expected = usize::from(!matches!(fault, PeerFault::MissingEof));
    assert_eq!(
        resets, expected,
        "the synthetic fault must occur at the stated dispatch boundary"
    );
}

#[tokio::test(start_paused = true)]
async fn harness_missing_eof_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::MissingEof).await;
}
#[tokio::test(start_paused = true)]
async fn harness_lost_settlement_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::LostAfterDispatch).await;
}
#[tokio::test(start_paused = true)]
async fn harness_malformed_settlement_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::MalformedAfterDispatch).await;
}
#[tokio::test(start_paused = true)]
async fn harness_partial_settlement_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::PartialAfterDispatch).await;
}
#[tokio::test(start_paused = true)]
async fn harness_failed_started_reset_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::FailedStartedReset).await;
}

struct HeldJoin {
    events: Rc<RefCell<Vec<&'static str>>>,
    names: Rc<RefCell<Vec<String>>>,
    cutoff: ReaderCutoff,
    release: Option<tokio::sync::oneshot::Receiver<()>>,
}
impl UnresolvedLifecycle for HeldJoin {
    type Join = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

    fn stop_and_cutoff(&mut self, session: &str, subscription: &str) -> ReaderCutoff {
        self.names
            .borrow_mut()
            .push(format!("{session}/{subscription}"));
        self.events.borrow_mut().push("stop-cutoff");
        self.cutoff
    }
    fn escalate(&mut self, cutoff: ReaderCutoff) {
        assert_eq!(cutoff, self.cutoff);
        self.events.borrow_mut().push("escalate");
    }
    fn begin_join(&mut self, session: &str) -> Self::Join {
        let session = session.to_owned();
        let names = self.names.clone();
        let events = self.events.clone();
        let release = self.release.take();
        Box::pin(async move {
            names.borrow_mut().push(session);
            events.borrow_mut().push("join-start");
            if let Some(release) = release {
                let _ = release.await;
            }
            events.borrow_mut().push("join-end");
        })
    }
}

fn ready_lifecycle() -> HeldJoin {
    HeldJoin {
        events: Rc::new(RefCell::new(Vec::new())),
        names: Rc::new(RefCell::new(Vec::new())),
        cutoff: ReaderCutoff::Unproved,
        release: None,
    }
}

#[tokio::test(start_paused = true)]
async fn unresolved_cutoff_precedes_retained_join_and_escalation() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (release, held) = tokio::sync::oneshot::channel();
    let mut lifecycle = HeldJoin {
        events: events.clone(),
        names: Rc::new(RefCell::new(Vec::new())),
        cutoff: ReaderCutoff::Unproved,
        release: Some(held),
    };
    let settling = settle_unresolved(&mut lifecycle, "reader", "watch");
    let control = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(*events.borrow(), ["stop-cutoff", "join-start", "escalate"]);
        assert!(
            release.send(()).is_ok(),
            "the owned join must still be held"
        );
    };
    let (result, ()) = tokio::join!(settling, control);
    assert_eq!(result, Err(TransportError::Unresolved));
    assert_eq!(
        *events.borrow(),
        ["stop-cutoff", "join-start", "escalate", "join-end"]
    );
}

#[tokio::test(start_paused = true)]
async fn harness_cancel_after_dispatch_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::CancelAfterDispatch).await;
}
#[tokio::test(start_paused = true)]
async fn harness_lost_reap_latches_unresolved_without_replay() {
    harness_uncertain(PeerFault::LostReapAfterDispatch).await;
}

#[tokio::test(start_paused = true)]
async fn harness_panic_after_dispatch_closes_reader_before_unwind() {
    harness_uncertain(PeerFault::PanicAfterDispatch).await;
}
#[tokio::test(start_paused = true)]
async fn harness_late_success_never_clears_uncertainty() {
    harness_uncertain(PeerFault::LateSettlement).await;
}

#[tokio::test]
async fn helper_checks_each_absolute_stop_deadline_before_both_dispatches() {
    authorized_exchange().await;
    for index in 0..5 {
        let mut world = World::default();
        world.deadlines[index] = 100;
        world.now = 100;
        let mut gate = Gate::new();
        assert!(gate.frame(&[1, 1], &mut world).await.is_err());
        assert!(world.calls.is_empty());

        let mut world = World::default();
        world.deadlines[index] = 100;
        let mut gate = Gate::new();
        let commit = inspect(&mut gate, &mut world, 1).await;
        world.now = 100;
        let sent = gate.frame(&commit, &mut world).await;
        assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
    }
}

#[tokio::test(start_paused = true)]
async fn harness_accepts_authenticated_nonstart_as_certain_refusal() {
    harness_exchange(1, ReportMode::Flush).await;
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(PeerFault::ProvedNonStart),
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let latches = Cell::new(0);
    let mut lifecycle = ready_lifecycle();
    let result = run_with(&api, limits(), receiver, async |owned| {
        let watch = ReaderWatch {
            sessions: &sessions,
            session_id: "none",
            subscription_id: "none",
            latched: &|_| latches.set(latches.get() + 1),
            overdue: &|_| {},
        };
        owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                watch,
                &mut reporter,
                &mut lifecycle,
            )
            .await
    })
    .await;
    let failure = result
        .err()
        .unwrap_or_else(|| panic!("a non-start is not a successful reset"));
    assert_eq!(
        failure.run.map(|failure| failure.cause),
        Some(Cause::Failed)
    );
    assert!(failure.cleanup.is_none());
    assert_eq!(latches.get(), 0);
    assert_eq!(
        state
            .borrow()
            .world
            .calls
            .iter()
            .filter(|call| call.0 == SocketOperation::Reset)
            .count(),
        1
    );
    assert!(
        !state.borrow().world.reset_started,
        "the gate must prove the runner did not start"
    );
}

#[tokio::test]
async fn synthetic_gate_dependencies_are_independently_observable() {
    let mut world = World::default();
    let vector = CommandVector {
        executable: "/synthetic/ss",
        arguments: &["synthetic"],
    };
    assert_eq!(world.now_ms(), 0);
    assert_eq!(world.deadlines_ms(), [1_000_000; 5]);
    assert!(world.authorized(Authority::Active));
    let output = world
        .run(SocketOperation::Inspect, &vector, CommandLimits::LIVE)
        .await;
    world.on_uncertain(SocketOperation::Inspect);
    world.terminate(SocketOperation::Inspect);
    assert!(
        world
            .reap(SocketOperation::Inspect, Duration::from_secs(5))
            .await
    );
    assert!(output.started && output.success && output.capture_complete && output.reaped);
    assert!(!output.stdout.is_empty());
    assert!(output.stderr.is_empty());
    assert!(world.record_count("1"));
    assert_eq!(world.harness_report(), Some(report_line("1")));
    assert!(world.journal_reset());

    let (sender, _) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world,
        frames: Vec::new(),
        fault: None,
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    assert_eq!(
        client.transport.exchange(&[0]).await,
        Err(TransportError::Refused)
    );
    assert!(matches!(
        client
            .transport
            .send_commit(
                &[0],
                &super::super::f4::DispatchGuard {
                    deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                    cancel: None
                }
            )
            .await,
        Err(TransportError::Refused)
    ));
    assert!(matches!(
        client
            .transport
            .finish(&super::super::f4::DispatchGuard {
                deadline: tokio::time::Instant::now() + Duration::from_secs(5),
                cancel: None
            })
            .await,
        Err(TransportError::Unresolved)
    ));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    assert_eq!(reporter.record("1").await, Ok(()));
    reporter.cancel_and_join().await;
    assert_eq!(state.borrow().world.harness_report, Some(report_line("1")));

    let events = Rc::new(RefCell::new(Vec::new()));
    let (release, held) = tokio::sync::oneshot::channel();
    assert!(release.send(()).is_ok());
    let mut lifecycle = HeldJoin {
        events: events.clone(),
        names: Rc::new(RefCell::new(Vec::new())),
        cutoff: ReaderCutoff::Unproved,
        release: Some(held),
    };
    let cutoff = lifecycle.stop_and_cutoff("reader", "watch");
    lifecycle.escalate(cutoff);
    lifecycle.begin_join("reader").await;
    assert_eq!(
        *events.borrow(),
        ["stop-cutoff", "escalate", "join-start", "join-end"]
    );
}

#[derive(Default)]
struct CapturedReport {
    bytes: Vec<u8>,
    fail_write: bool,
    fail_flush: bool,
    flushes: usize,
}
impl super::super::f4::ReportIo for CapturedReport {
    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), ()> {
        if self.fail_write {
            return Err(());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    async fn flush(&mut self) -> Result<(), ()> {
        self.flushes += 1;
        if self.fail_flush {
            return Err(());
        }
        Ok(())
    }
    fn cancel(&mut self) {}
    async fn join(&mut self) {}
}

#[tokio::test]
async fn f4_existing_reporter_uses_the_same_decimal_line_and_flush_boundary() {
    use super::super::f4::ExistingReporter;
    for count in ["0", "1", "12"] {
        let mut reporter = ExistingReporter {
            output: CapturedReport::default(),
        };
        assert_eq!(reporter.record(count).await, Ok(()));
        assert_eq!(
            reporter.output.bytes,
            format!("Fixture established socket count: {count}\n").as_bytes()
        );
        assert_eq!(reporter.output.flushes, 1);
    }
    for (fail_write, fail_flush) in [(true, false), (false, true)] {
        let mut reporter = ExistingReporter {
            output: CapturedReport {
                fail_write,
                fail_flush,
                ..CapturedReport::default()
            },
        };
        assert!(reporter.record("1").await.is_err());
    }
}

#[tokio::test]
async fn live_owned_f4_wires_the_existing_reporter_and_unresolved_lifecycle() {
    let live = include_str!("../kubernetes_fixture.rs");
    let owned = include_str!("kubernetes_fixture_ownership.rs");
    assert!(
        live.contains("ExistingReporter"),
        "the live path must use the tested fallible reporter"
    );
    assert!(
        owned.contains("settle_unresolved("),
        "owned uncertainty must use the tested retained-join lifecycle"
    );
}

#[tokio::test]
async fn helper_rejects_unrelated_or_oversized_harness_report_lines() {
    authorized_exchange().await;
    for report in [
        b"unrelated stderr containing 1\n".to_vec(),
        b"Fixture established socket count: 01\n".to_vec(),
        b"Fixture established socket count: 1\nextra".to_vec(),
        vec![b'x'; 97],
        vec![0xff],
    ] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        world.harness_report = Some(report);
        let sent = gate.frame(&commit, &mut world).await;
        assert!(sent.is_err() || gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
    }
}

#[tokio::test]
async fn gate_distinguishes_nonstart_from_failed_started_or_unreaped_reset() {
    authorized_exchange().await;
    for case in 0..3 {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        match case {
            0 => world.reset_started = false,
            1 => world.success = false,
            _ => world.reaped = false,
        }
        let terminal = gate.eof(&mut world).await;
        if case == 0 {
            assert_eq!(terminal, Ok(vec![1, 4, 0]));
        } else {
            assert!(
                terminal.is_err(),
                "started ambiguous reset cannot be reported as non-start"
            );
        }
        assert_eq!(world.calls.len(), 2);
    }
}

#[tokio::test]
async fn gate_rechecks_authority_and_deadline_after_successful_intent_flush() {
    authorized_exchange().await;
    for expire in [false, true] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        if expire {
            world.deadlines[0] = 100;
            world.advance_during_journal = 100;
        } else {
            world.deny_during_journal = Some(Authority::Active);
        }
        let terminal = gate.eof(&mut world).await;
        assert!(terminal.is_err() || terminal == Ok(vec![1, 4, 0]));
        assert!(world.events.contains(&"journal".into()));
        assert_eq!(world.calls.len(), 1);
        assert!(gate.frame(&commit, &mut world).await.is_err());
        assert!(gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
    }
}

#[tokio::test]
async fn gate_disconnect_before_complete_commit_never_dispatches_or_rearms() {
    authorized_exchange().await;
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1).await;
    let partial = gate.frame(&commit[..commit.len() - 1], &mut world).await;
    assert!(partial.is_err() || gate.eof(&mut world).await.is_err());
    assert_eq!(world.calls.len(), 1);
    assert!(gate.frame(&commit, &mut world).await.is_err());
    assert_eq!(world.calls.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn harness_truncated_success_is_unresolved() {
    harness_uncertain(PeerFault::TruncatedSuccess).await;
}
#[tokio::test(start_paused = true)]
async fn harness_truncated_nonstart_is_unresolved() {
    harness_uncertain(PeerFault::TruncatedNonStart).await;
}
#[tokio::test(start_paused = true)]
async fn harness_extra_success_bytes_are_unresolved() {
    harness_uncertain(PeerFault::ExtraSuccess).await;
}
#[tokio::test(start_paused = true)]
async fn harness_extra_nonstart_bytes_are_unresolved() {
    harness_uncertain(PeerFault::ExtraNonStart).await;
}
#[tokio::test(start_paused = true)]
async fn harness_missing_response_eof_is_unresolved() {
    harness_uncertain(PeerFault::NoResponseEof).await;
}

#[tokio::test]
async fn client_requires_one_complete_equal_length_terminal_and_response_eof() {
    use super::super::f4::{TerminalOutcome, terminal_outcome};
    for (bytes, outcome) in [
        (vec![1, 4, 1], TerminalOutcome::Settled),
        (vec![1, 4, 0], TerminalOutcome::ProvedNonStart),
    ] {
        assert_eq!(terminal_outcome(Terminal { bytes, eof: true }), Ok(outcome));
    }
    for terminal in [
        Terminal {
            bytes: vec![1, 4],
            eof: true,
        },
        Terminal {
            bytes: vec![1, 4, 1, 0],
            eof: true,
        },
        Terminal {
            bytes: vec![1, 4, 0, 0],
            eof: true,
        },
        Terminal {
            bytes: vec![1, 4, 1],
            eof: false,
        },
        Terminal {
            bytes: vec![1, 4, 0],
            eof: false,
        },
        Terminal {
            bytes: vec![1, 4, 2],
            eof: true,
        },
    ] {
        assert_eq!(terminal_outcome(terminal), Err(TransportError::Unresolved));
    }
}

#[tokio::test]
async fn receipt_deadline_starts_at_inspection_completion_and_includes_both_reports() {
    authorized_exchange().await;
    for (report_delay, succeeds) in [(2_999, true), (3_000, false)] {
        let mut gate = Gate::new();
        let mut world = World {
            advance_inspection: 4_000,
            advance_count_report: 2_000,
            advance_harness_report: report_delay,
            ..World::default()
        };
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(world.now, 6_000);
        let sent = gate.frame(&commit, &mut world).await;
        let result = if sent.is_ok() {
            gate.eof(&mut world).await
        } else {
            Err(super::super::f4_gate::Unresolved)
        };
        if succeeds {
            assert_eq!(result, Ok(vec![1, 4, 1]));
            assert_eq!(world.calls.len(), 2);
        } else {
            assert!(result.is_err() || result == Ok(vec![1, 4, 0]));
            assert_eq!(world.calls.len(), 1);
        }
    }
}

#[tokio::test]
async fn settlement_deadline_starts_at_receipt_consumption() {
    authorized_exchange().await;
    for (reset_delay, succeeds) in [(4_999, true), (5_000, false)] {
        let mut gate = Gate::new();
        let mut world = World {
            advance_inspection: 2_000,
            advance_reset: reset_delay,
            ..World::default()
        };
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        let result = gate.eof(&mut world).await;
        if succeeds {
            assert_eq!(result, Ok(vec![1, 4, 1]));
        } else {
            assert!(result.is_err());
        }
        assert_eq!(world.calls.len(), 2);
    }
}

#[tokio::test]
async fn operation_and_earliest_stop_expire_during_inspection_or_reset() {
    authorized_exchange().await;
    for stop in [100, 10_000] {
        let mut gate = Gate::new();
        let mut world = World {
            advance_inspection: stop,
            ..World::default()
        };
        if stop == 100 {
            world.deadlines[2] = stop;
        }
        assert!(gate.frame(&[1, 1], &mut world).await.is_err());
        assert_eq!(world.calls.len(), 1);
        let mut gate = Gate::new();
        let mut world = World {
            advance_reset: stop,
            ..World::default()
        };
        if stop == 100 {
            world.deadlines[2] = stop;
        }
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        assert!(gate.eof(&mut world).await.is_err());
        assert_eq!(world.calls.len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn owned_uncertainty_holds_the_named_reader_join_past_escalation() {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(PeerFault::LostAfterDispatch),
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let events = Rc::new(RefCell::new(Vec::new()));
    let names = Rc::new(RefCell::new(Vec::new()));
    let (release, held) = tokio::sync::oneshot::channel();
    let mut lifecycle = HeldJoin {
        events: events.clone(),
        names: names.clone(),
        cutoff: ReaderCutoff::Closed,
        release: Some(held),
    };
    let latch_count = Cell::new(0);
    let cutoff = Cell::new(None);
    let overdue = Cell::new(0);
    let requests_at_latch = Cell::new(None);
    let latched = |value| {
        latch_count.set(latch_count.get() + 1);
        cutoff.set(Some(value));
        requests_at_latch.set(Some(api.requests().len()));
    };
    let report_overdue = |failure: &super::super::ownership::Failure| {
        assert_eq!(failure.cause, Cause::Unresolved);
        overdue.set(overdue.get() + 1);
    };
    let run = run_with(&api, limits(), receiver, async |owned| {
        let watch = ReaderWatch {
            sessions: &sessions,
            session_id: "reader-a",
            subscription_id: "watch-a",
            latched: &latched,
            overdue: &report_overdue,
        };
        let result = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                watch,
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            result.as_ref().err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        assert_eq!(
            *events.borrow(),
            ["stop-cutoff", "join-start", "escalate", "join-end"]
        );
        assert_eq!(*names.borrow(), ["reader-a/watch-a", "reader-a"]);
        let before = api.requests().len();
        assert!(owned.create_watch_pod(WatchPod::Resumed).await.is_err());
        assert_eq!(api.requests().len(), before);
        result
    });
    let control = async {
        tokio::time::sleep(Duration::from_millis(4_999)).await;
        assert_eq!(latch_count.get(), 1);
        assert_eq!(cutoff.get(), Some(ReaderCutoff::Closed));
        assert_eq!(overdue.get(), 0);
        tokio::time::sleep(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(overdue.get(), 1);
        assert_eq!(*events.borrow(), ["stop-cutoff", "join-start", "escalate"]);
        assert_eq!(
            api.requests().len(),
            requests_at_latch
                .get()
                .unwrap_or_else(|| panic!("cutoff must precede join"))
        );
        assert!(
            release.send(()).is_ok(),
            "the original join must remain owned"
        );
    };
    let (result, ()) = tokio::join!(run, control);
    let failure = result
        .err()
        .unwrap_or_else(|| panic!("uncertainty must survive late join success"));
    assert_eq!(
        failure.cleanup.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(latch_count.get(), 1);
    assert_eq!(cutoff.get(), Some(ReaderCutoff::Closed));
}

#[derive(Clone, Copy)]
enum BlockAt {
    Write,
    Flush,
}

#[derive(Default)]
struct ReportState {
    active: usize,
    cancelled: usize,
    joined: usize,
    completed: usize,
    entered: Rc<tokio::sync::Notify>,
    release: Rc<tokio::sync::Notify>,
}

struct ActiveReport(Rc<RefCell<ReportState>>);
impl Drop for ActiveReport {
    fn drop(&mut self) {
        self.0.borrow_mut().active -= 1;
    }
}

struct BlockedReportIo {
    block_at: BlockAt,
    state: Rc<RefCell<ReportState>>,
}

impl BlockedReportIo {
    async fn block(&self) {
        {
            let mut state = self.state.borrow_mut();
            state.active += 1;
            state.entered.notify_one();
        }
        let _owned = ActiveReport(self.state.clone());
        let release = self.state.borrow().release.clone();
        release.notified().await;
        self.state.borrow_mut().completed += 1;
    }
}

impl super::super::f4::ReportIo for BlockedReportIo {
    async fn write_all(&mut self, _bytes: &[u8]) -> Result<(), ()> {
        if matches!(self.block_at, BlockAt::Write) {
            self.block().await;
        }
        Ok(())
    }
    async fn flush(&mut self) -> Result<(), ()> {
        if matches!(self.block_at, BlockAt::Flush) {
            self.block().await;
        }
        Ok(())
    }
    fn cancel(&mut self) {
        self.state.borrow_mut().cancelled += 1;
    }
    async fn join(&mut self) {
        self.state.borrow_mut().joined += 1;
    }
}

async fn owned_blocked_existing_reporter(block_at: BlockAt) {
    use super::super::f4::ExistingReporter;
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (_sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: None,
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let io_state = Rc::new(RefCell::new(ReportState::default()));
    let mut reporter = ExistingReporter {
        output: BlockedReportIo {
            block_at,
            state: io_state.clone(),
        },
    };
    let mut lifecycle = ready_lifecycle();
    let run = run_with(&api, limits(), receiver, async |owned| {
        owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await
    });
    tokio::pin!(run);
    let entered = io_state.borrow().entered.clone();
    tokio::select! {
        _ = entered.notified() => {},
        result = &mut run => panic!("reporter never entered cancellable I/O: {result:?}"),
    }
    tokio::time::advance(Duration::from_millis(4_999)).await;
    assert!(
        futures_util::poll!(&mut run).is_pending(),
        "reporting must remain active before expiry"
    );
    assert_eq!(io_state.borrow().active, 1);
    assert_eq!(io_state.borrow().cancelled, 0);
    tokio::time::advance(Duration::from_millis(1)).await;
    let result = tokio::time::timeout(Duration::from_millis(1), &mut run)
        .await
        .unwrap_or_else(|error| {
            panic!("owned F4 must complete cancellation and join at the deadline: {error:?}")
        });
    assert!(result.is_err());
    assert_eq!(
        io_state.borrow().active,
        0,
        "no write or flush may outlive settlement"
    );
    assert_eq!(io_state.borrow().cancelled, 1);
    assert_eq!(io_state.borrow().joined, 1);
    io_state.borrow().release.notify_one();
    tokio::task::yield_now().await;
    assert_eq!(
        io_state.borrow().completed,
        0,
        "a late release cannot publish a report"
    );
    let state = state.borrow();
    assert!(state.world.harness_report.is_none());
    assert_eq!(
        state
            .world
            .calls
            .iter()
            .filter(|call| call.0 == SocketOperation::Inspect)
            .count(),
        1
    );
    assert_eq!(
        state
            .frames
            .iter()
            .filter(|frame| frame.get(1) == Some(&3))
            .count(),
        0
    );
    assert_eq!(
        state
            .world
            .calls
            .iter()
            .filter(|call| call.0 == SocketOperation::Reset)
            .count(),
        0
    );
}

#[tokio::test(start_paused = true)]
async fn owned_existing_reporter_blocked_write_cannot_outlive_receipt() {
    owned_blocked_existing_reporter(BlockAt::Write).await;
}
#[tokio::test(start_paused = true)]
async fn owned_existing_reporter_blocked_flush_cannot_outlive_receipt() {
    owned_blocked_existing_reporter(BlockAt::Flush).await;
}

#[tokio::test(start_paused = true)]
async fn owned_client_rejects_an_early_terminal_without_writing_commit() {
    harness_exchange(1, ReportMode::Flush).await;
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(PeerFault::EarlyTerminal),
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let mut lifecycle = ready_lifecycle();
    let result = run_with(&api, limits(), receiver, async |owned| {
        owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await
    })
    .await;
    assert!(result.is_err());
    assert_eq!(state.borrow().frames.len(), 1);
    assert!(!state.borrow().world.events.contains(&"write-commit".into()));
    assert!(state.borrow().world.calls.is_empty());
}

#[tokio::test]
async fn helper_accepts_the_exact_aggregate_capture_limit() {
    authorized_exchange().await;
    let mut gate = Gate::new();
    let mut world = World {
        output: vec![b'\n'; 32_767],
        ..World::default()
    };
    world.output.push(b'x');
    world.stderr = vec![b'x'; 32_768];
    let commit = inspect(&mut gate, &mut world, 1).await;
    assert_eq!(world.output.len() + world.stderr.len(), 64 * 1024);
    assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
    assert_eq!(gate.eof(&mut world).await, Ok(vec![1, 4, 1]));
    assert_eq!(world.calls.len(), 2);
}

#[tokio::test]
async fn gate_rechecks_every_authority_after_successful_journal_flush() {
    authorized_exchange().await;
    for check in CHECKS {
        let mut gate = Gate::new();
        let mut world = World {
            deny_during_journal: Some(check),
            ..World::default()
        };
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        let result = gate.eof(&mut world).await;
        assert!(result.is_err() || result == Ok(vec![1, 4, 0]), "{check:?}");
        assert!(world.events.contains(&"journal".into()));
        assert_eq!(world.calls.len(), 1, "{check:?}");
        assert!(gate.frame(&commit, &mut world).await.is_err(), "{check:?}");
        assert_eq!(world.calls.len(), 1, "{check:?}");
    }
}

#[tokio::test]
async fn cancellable_report_fixture_drops_and_joins_the_same_operation() {
    use super::super::f4::ReportIo;
    let mut capture = CapturedReport::default();
    assert_eq!(capture.write_all(b"fixture").await, Ok(()));
    assert_eq!(capture.flush().await, Ok(()));
    let state = Rc::new(RefCell::new(ReportState::default()));
    let mut io = BlockedReportIo {
        block_at: BlockAt::Write,
        state: state.clone(),
    };
    let entered = state.borrow().entered.clone();
    {
        let operation = io.write_all(b"fixture");
        tokio::pin!(operation);
        tokio::select! { _ = entered.notified() => {}, _ = &mut operation => panic!("write must remain pending") }
        assert_eq!(state.borrow().active, 1);
    }
    io.cancel();
    io.join().await;
    assert_eq!(
        (
            state.borrow().active,
            state.borrow().cancelled,
            state.borrow().joined
        ),
        (0, 1, 1)
    );
    state.borrow().release.notify_one();
    tokio::task::yield_now().await;
    assert_eq!(state.borrow().completed, 0);
}

async fn owned_pending_transport(fault: PeerFault, stop_ms: u64) {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let hold = Rc::new(TransportHold::default());
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            advance_during_journal: if matches!(fault, PeerFault::StalledTerminalEof) {
                2_000
            } else {
                0
            },
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(fault),
        cancel: None,
        hold: Some(hold.clone()),
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let mut lifecycle = ready_lifecycle();
    let latches = Cell::new(0);
    let cutoff = Cell::new(None);
    let limits = super::super::ownership::Limits {
        setup: Duration::from_millis(stop_ms),
        ..limits()
    };
    let expected_deadline = tokio::time::Instant::now() + Duration::from_millis(stop_ms.min(5_000));
    let run = run_with(&api, limits, receiver, async |owned| {
        let watch = ReaderWatch {
            sessions: &sessions,
            session_id: "reader",
            subscription_id: "watch",
            latched: &|value| {
                latches.set(latches.get() + 1);
                cutoff.set(Some(value));
            },
            overdue: &|_| {},
        };
        owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                watch,
                &mut reporter,
                &mut lifecycle,
            )
            .await
    });
    tokio::pin!(run);
    tokio::select! { _ = hold.entered.notified() => {}, result = &mut run => panic!("pending boundary was never entered: {result:?}") }
    assert_eq!(state.borrow().observed_deadline, Some(expected_deadline));
    let elapsed = if matches!(
        fault,
        PeerFault::StalledTerminalEof | PeerFault::DelayedReceiptAndStalledCommit
    ) {
        2_000
    } else {
        0
    };
    let bound = stop_ms.min(5_000) - elapsed;
    tokio::time::advance(Duration::from_millis(bound - 1)).await;
    assert!(
        futures_util::poll!(&mut run).is_pending(),
        "transport must remain active before expiry"
    );
    assert_eq!(latches.get(), 0);
    assert!(hold.active.get());
    tokio::time::advance(Duration::from_millis(1)).await;
    let at_deadline = futures_util::poll!(&mut run);
    assert_eq!(
        latches.get(),
        1,
        "cutoff must happen at the deadline before release"
    );
    assert_eq!(cutoff.get(), Some(ReaderCutoff::Unproved));
    assert!(!hold.finished.get());
    let result = match at_deadline {
        std::task::Poll::Ready(result) => result,
        std::task::Poll::Pending => tokio::time::timeout(Duration::from_millis(1), &mut run)
            .await
            .unwrap_or_else(|error| {
                panic!("pending transport must be cancelled and settled: {error:?}")
            }),
    };
    assert!(result.is_err());
    assert!(!hold.active.get());
    let frames = state.borrow().frames.len();
    hold.release.notify_one();
    tokio::task::yield_now().await;
    assert!(!hold.finished.get());
    assert_eq!(
        state.borrow().frames.len(),
        frames,
        "late transport release must not replay"
    );
    assert_eq!(latches.get(), 1);
}

#[tokio::test(start_paused = true)]
async fn stalled_commit_is_cut_off_at_receipt_deadline_before_release() {
    owned_pending_transport(PeerFault::StalledCommit, 20_000).await;
}
#[tokio::test(start_paused = true)]
async fn stalled_commit_is_cut_off_at_earliest_owned_stop_before_release() {
    owned_pending_transport(PeerFault::StalledCommit, 3_000).await;
}
#[tokio::test(start_paused = true)]
async fn stalled_terminal_eof_is_cut_off_from_consumption_including_journal_time() {
    owned_pending_transport(PeerFault::StalledTerminalEof, 20_000).await;
}

async fn held_helper_operation(operation: SocketOperation, stop_ms: u64) {
    let mut gate = Gate::new();
    let probe = Rc::new(RunnerProbe::default());
    let mut world = World {
        runner_probe: Some(probe.clone()),
        ..World::default()
    };
    if operation == SocketOperation::Inspect {
        world.deadlines[0] = stop_ms;
    }
    let commit = if operation == SocketOperation::Reset {
        world.advance_during_journal = 2_000;
        let commit = inspect(&mut gate, &mut world, 1).await;
        assert_eq!(gate.frame(&commit, &mut world).await, Ok(Vec::new()));
        Some(commit)
    } else {
        None
    };
    world.hold_operation = Some(operation);
    let task = async {
        if commit.is_some() {
            assert!(gate.eof(&mut world).await.is_err());
        } else {
            assert!(gate.frame(&[1, 1], &mut world).await.is_err());
        }
    };
    tokio::pin!(task);
    tokio::select! { _ = probe.running.entered.notified() => {}, _ = &mut task => panic!("the helper operation never entered the pending runner") }
    let effective = if operation == SocketOperation::Reset {
        3_000
    } else {
        stop_ms.min(10_000)
    };
    tokio::time::advance(Duration::from_millis(effective - 1)).await;
    assert!(
        futures_util::poll!(&mut task).is_pending(),
        "runner must remain active before expiry"
    );
    assert_eq!(probe.latched.get(), 0);
    assert!(probe.running.active.get());
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(
        futures_util::poll!(&mut task).is_pending(),
        "the owned reap must remain pending"
    );
    assert_eq!(
        probe.latched.get(),
        1,
        "uncertainty must latch at the effective deadline"
    );
    assert_eq!(probe.terminated.get(), 1);
    assert!(!probe.running.finished.get());
    assert_eq!(probe.reap_limit.get(), Some(Duration::from_secs(5)));
    assert!(probe.reap.active.get(), "the owned reap must have started");
    tokio::time::advance(Duration::from_millis(4_999)).await;
    assert!(
        futures_util::poll!(&mut task).is_pending(),
        "reap must remain active before expiry"
    );
    assert!(probe.reap.active.get());
    tokio::time::advance(Duration::from_millis(1)).await;
    tokio::time::timeout(Duration::from_millis(1), &mut task)
        .await
        .unwrap_or_else(|error| panic!("reap must end within its five-second bound: {error:?}"));
    assert!(!probe.running.active.get());
    assert!(!probe.reap.active.get());
    probe.running.release.notify_one();
    probe.reap.release.notify_one();
    tokio::task::yield_now().await;
    assert!(!probe.running.finished.get());
    assert!(!probe.reap.finished.get());
    assert_eq!(probe.latched.get(), 1);
    assert_eq!(probe.terminated.get(), 1);
}

#[tokio::test(start_paused = true)]
async fn held_helper_inspect_obeys_operation_deadline_and_bounded_reap() {
    held_helper_operation(SocketOperation::Inspect, 20_000).await;
}
#[tokio::test(start_paused = true)]
async fn held_helper_inspect_obeys_earliest_stop_and_bounded_reap() {
    held_helper_operation(SocketOperation::Inspect, 3_000).await;
}
#[tokio::test(start_paused = true)]
async fn held_helper_reset_uses_consumption_deadline_after_journal_and_bounded_reap() {
    held_helper_operation(SocketOperation::Reset, 20_000).await;
}

#[tokio::test]
async fn held_runner_fixture_tracks_release_and_dropped_reap() {
    let probe = Rc::new(RunnerProbe::default());
    let running = probe.running.wait();
    tokio::pin!(running);
    tokio::select! { _ = probe.running.entered.notified() => {}, _ = &mut running => panic!("runner must remain pending") }
    assert!(probe.running.active.get());
    probe.running.release.notify_one();
    running.await;
    assert!(!probe.running.active.get());
    assert!(probe.running.finished.get());
    {
        let reap = probe.reap.wait();
        tokio::pin!(reap);
        tokio::select! { _ = probe.reap.entered.notified() => {}, _ = &mut reap => panic!("reap must remain pending") }
        assert!(probe.reap.active.get());
    }
    assert!(!probe.reap.active.get());
    probe.reap.release.notify_one();
    tokio::task::yield_now().await;
    assert!(!probe.reap.finished.get());
}

#[tokio::test]
async fn owned_join_future_allows_escalation_while_the_same_join_is_pending() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let names = Rc::new(RefCell::new(Vec::new()));
    let (release, held) = tokio::sync::oneshot::channel();
    let mut lifecycle = HeldJoin {
        events: events.clone(),
        names: names.clone(),
        cutoff: ReaderCutoff::Closed,
        release: Some(held),
    };
    let cutoff = lifecycle.stop_and_cutoff("reader-a", "watch-a");
    let mut join = lifecycle.begin_join("reader-a");
    assert!(futures_util::poll!(&mut join).is_pending());
    lifecycle.escalate(cutoff);
    assert_eq!(*events.borrow(), ["stop-cutoff", "join-start", "escalate"]);
    assert_eq!(*names.borrow(), ["reader-a/watch-a", "reader-a"]);
    assert!(
        release.send(()).is_ok(),
        "the original join must remain owned"
    );
    join.await;
    assert_eq!(
        *events.borrow(),
        ["stop-cutoff", "join-start", "escalate", "join-end"]
    );
}

#[tokio::test]
async fn inspection_gate_preserves_certain_refusal_and_unsettled_outcomes() {
    use super::super::f4_gate::FrameError;
    for (started, success, complete, reaped, expected) in [
        (false, false, true, false, FrameError::Refused),
        (true, false, true, true, FrameError::Refused),
        (true, true, false, true, FrameError::Unresolved),
        (true, true, true, false, FrameError::Unresolved),
    ] {
        let mut gate = Gate::new();
        let mut world = World {
            inspection_started: started,
            success,
            capture_complete: complete,
            reaped,
            ..World::default()
        };
        assert_eq!(gate.frame(&[1, 1], &mut world).await, Err(expected));
        assert_eq!(world.calls.len(), 1);
        assert!(
            world
                .calls
                .iter()
                .all(|call| call.0 != SocketOperation::Reset)
        );
    }
}

async fn inspection_uncertain_owned(fault: PeerFault) {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(fault),
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let mut lifecycle = ready_lifecycle();
    let latches = Cell::new(0);
    let cutoff = Cell::new(None);
    let request_baseline = Cell::new(None);
    let result = run_with(&api, limits(), receiver, async |owned| {
        let before = api.requests().len();
        request_baseline.set(Some(before));
        let watch = ReaderWatch {
            sessions: &sessions,
            session_id: "none",
            subscription_id: "none",
            latched: &|value| {
                latches.set(latches.get() + 1);
                cutoff.set(Some(value));
            },
            overdue: &|_| {},
        };
        let result = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                watch,
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            result.as_ref().err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        assert_eq!(latches.get(), 1);
        assert_eq!(cutoff.get(), Some(ReaderCutoff::Unproved));
        assert!(owned.create_watch_pod(WatchPod::Resumed).await.is_err());
        assert_eq!(api.requests().len(), before);
        let count = state.borrow().frames.len();
        let retry = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            retry.err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        assert_eq!(
            state.borrow().frames.len(),
            count,
            "inspection uncertainty forbids replay"
        );
        result
    })
    .await;
    let failure = result
        .err()
        .unwrap_or_else(|| panic!("inspection uncertainty must fail"));
    assert_eq!(
        failure.run.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(
        failure.cleanup.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(
        Some(api.requests().len()),
        request_baseline.get(),
        "inspection uncertainty forbids cleanup requests"
    );
    let state = state.borrow();
    assert_eq!(state.frames, [vec![1, 1]]);
    assert_eq!(
        state
            .world
            .calls
            .iter()
            .filter(|call| call.0 == SocketOperation::Reset)
            .count(),
        0
    );
}

#[tokio::test(start_paused = true)]
async fn owned_lost_inspection_response_is_unresolved() {
    inspection_uncertain_owned(PeerFault::InspectionLost).await;
}
#[tokio::test(start_paused = true)]
async fn owned_incomplete_inspection_capture_is_unresolved() {
    inspection_uncertain_owned(PeerFault::InspectionCapture).await;
}
#[tokio::test(start_paused = true)]
async fn owned_lost_inspection_reap_is_unresolved() {
    inspection_uncertain_owned(PeerFault::InspectionReap).await;
}
#[tokio::test(start_paused = true)]
async fn owned_inspection_timeout_is_unresolved() {
    inspection_uncertain_owned(PeerFault::InspectionTimeout).await;
}
#[tokio::test(start_paused = true)]
async fn owned_inspection_panic_is_unresolved() {
    inspection_uncertain_owned(PeerFault::InspectionPanic).await;
}

#[derive(Clone, Copy)]
enum DeadlineFault {
    None,
    Validation,
    Ready,
    BeforeShutdown,
    ShutdownValidation,
    ShutdownReady,
    ShutdownWouldBlock,
    Cancelled,
    CancelOnReady,
    CancelBeforeShutdown,
    AfterPartial,
}
struct DeadlineWire {
    gate: Gate,
    world: World,
    now: u64,
    base: tokio::time::Instant,
    fault: DeadlineFault,
    shutdown_phase: bool,
    cancel: Option<watch::Sender<bool>>,
    writes: usize,
    shutdowns: usize,
    closes: usize,
    pending: Vec<u8>,
}
impl super::super::f4::DeadlineIo for DeadlineWire {
    fn now(&self) -> tokio::time::Instant {
        self.base + Duration::from_millis(self.now)
    }
    fn validate(&mut self) -> Result<(), ()> {
        if matches!(self.fault, DeadlineFault::Validation)
            || (self.shutdown_phase && matches!(self.fault, DeadlineFault::ShutdownValidation))
        {
            self.now = 5_000;
        }
        Ok(())
    }
    async fn ready(&mut self) -> Result<(), ()> {
        if matches!(self.fault, DeadlineFault::Ready)
            || (self.shutdown_phase && matches!(self.fault, DeadlineFault::ShutdownReady))
            || (self.writes > 0 && matches!(self.fault, DeadlineFault::AfterPartial))
            || (self.shutdowns > 0 && matches!(self.fault, DeadlineFault::ShutdownWouldBlock))
        {
            self.now = 5_000;
        }
        if matches!(self.fault, DeadlineFault::CancelOnReady)
            && let Some(cancel) = &self.cancel
        {
            let _ = cancel.send(true);
        }
        Ok(())
    }
    fn try_write(&mut self, frame: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        let count = if matches!(self.fault, DeadlineFault::AfterPartial) {
            1.min(frame.len())
        } else {
            frame.len()
        };
        self.pending.extend_from_slice(&frame[..count]);
        Ok(count)
    }
    fn try_shutdown(&mut self) -> std::io::Result<()> {
        self.shutdowns += 1;
        if matches!(self.fault, DeadlineFault::ShutdownWouldBlock) {
            Err(std::io::ErrorKind::WouldBlock.into())
        } else {
            Ok(())
        }
    }
    async fn close(&mut self) {
        self.closes += 1;
        self.world.now = self.now;
        let _ = self.gate.eof(&mut self.world).await;
    }
}

#[tokio::test]
async fn absolute_transport_guard_blocks_effects_at_validation_readiness_and_eof() {
    use super::super::f4::{DeadlineIo, DispatchGuard, guarded_shutdown, guarded_write};
    for fault in [
        DeadlineFault::None,
        DeadlineFault::Validation,
        DeadlineFault::Ready,
        DeadlineFault::BeforeShutdown,
        DeadlineFault::ShutdownValidation,
        DeadlineFault::ShutdownReady,
        DeadlineFault::ShutdownWouldBlock,
        DeadlineFault::Cancelled,
        DeadlineFault::CancelOnReady,
        DeadlineFault::CancelBeforeShutdown,
        DeadlineFault::AfterPartial,
    ] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1).await;
        let mut wire = DeadlineWire {
            gate,
            world,
            now: 0,
            base: tokio::time::Instant::now(),
            fault,
            shutdown_phase: false,
            cancel: None,
            writes: 0,
            shutdowns: 0,
            closes: 0,
            pending: Vec::new(),
        };
        let (cancel, receiver) = watch::channel(false);
        if matches!(fault, DeadlineFault::Cancelled) {
            let _ = cancel.send(true);
        }
        wire.cancel = Some(cancel);
        let guard = DispatchGuard {
            deadline: wire.base + Duration::from_secs(5),
            cancel: Some(receiver),
        };
        let sent = guarded_write(&mut wire, &commit, &guard).await;
        if matches!(
            fault,
            DeadlineFault::None
                | DeadlineFault::BeforeShutdown
                | DeadlineFault::ShutdownValidation
                | DeadlineFault::ShutdownReady
                | DeadlineFault::ShutdownWouldBlock
                | DeadlineFault::CancelBeforeShutdown
        ) {
            assert!(sent.is_ok());
            assert_eq!(wire.writes, 1);
            assert_eq!(
                wire.gate.frame(&wire.pending, &mut wire.world).await,
                Ok(Vec::new())
            );
            if matches!(fault, DeadlineFault::CancelBeforeShutdown) {
                if let Some(cancel) = &wire.cancel {
                    let _ = cancel.send(true);
                }
                wire.world.denied = Some(Authority::Active);
            }
            if matches!(fault, DeadlineFault::BeforeShutdown) {
                wire.now = 5_000;
            }
            wire.shutdown_phase = true;
            let closed = guarded_shutdown(&mut wire, &guard).await;
            if matches!(fault, DeadlineFault::None) {
                assert!(closed.is_ok());
                assert_eq!(wire.shutdowns, 1);
            } else {
                assert!(closed.is_err());
                assert_eq!(
                    wire.shutdowns,
                    usize::from(matches!(fault, DeadlineFault::ShutdownWouldBlock))
                );
            }
        } else {
            assert!(sent.is_err());
            assert_eq!(
                wire.writes,
                usize::from(matches!(fault, DeadlineFault::AfterPartial))
            );
        }
        wire.close().await;
        assert_eq!(wire.closes, 1);
        let resets = wire
            .world
            .calls
            .iter()
            .filter(|call| call.0 == SocketOperation::Reset)
            .count();
        assert_eq!(resets, usize::from(matches!(fault, DeadlineFault::None)));
    }
}

#[tokio::test]
async fn live_transport_wires_the_same_guarded_effect_boundary() {
    let source = include_str!("kubernetes_fixture_f4.rs");
    let live = source
        .split("impl Transport for LiveTransport")
        .nth(1)
        .and_then(|part| part.split("/// Private supervisor-captured stderr").next())
        .unwrap_or_else(|| panic!("live transport must exist"));
    assert!(live.contains("exchange_with("));
    assert!(live.contains("guarded_write("));
    assert!(live.contains("guarded_shutdown("));
    assert!(live.contains("DispatchGuard"));
}

#[tokio::test]
async fn deadline_wire_control_exposes_validation_readiness_and_eof() {
    use super::super::f4::{DeadlineIo, DispatchGuard};
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1).await;
    let mut wire = DeadlineWire {
        gate,
        world,
        now: 0,
        base: tokio::time::Instant::now(),
        fault: DeadlineFault::None,
        shutdown_phase: false,
        cancel: None,
        writes: 0,
        shutdowns: 0,
        closes: 0,
        pending: Vec::new(),
    };
    let guard = DispatchGuard {
        deadline: wire.base + Duration::from_secs(5),
        cancel: None,
    };
    assert_eq!(guard.deadline, wire.base + Duration::from_secs(5));
    assert!(guard.cancel.is_none());
    assert_eq!(wire.now(), wire.base);
    assert_eq!(wire.validate(), Ok(()));
    assert_eq!(wire.ready().await, Ok(()));
    assert!(matches!(wire.try_write(&commit), Ok(count) if count == commit.len()));
    assert_eq!(
        wire.gate.frame(&wire.pending, &mut wire.world).await,
        Ok(Vec::new())
    );
    assert!(wire.try_shutdown().is_ok());
    wire.close().await;
    assert_eq!((wire.writes, wire.shutdowns, wire.closes), (1, 1, 1));
}

#[derive(Default)]
struct EvidenceProbe {
    reservations: Vec<(usize, usize)>,
    records: Vec<super::super::f4::EvidenceRecord>,
    failed: bool,
    fail_reserve: bool,
    fail_emit: bool,
    fail_overdue: bool,
    supervisor_escalations: usize,
    stderr_saturated: bool,
    transport: Option<Rc<RefCell<PeerState>>>,
    reserved_before_inspection: bool,
}
struct EvidenceLifecycle {
    held: HeldJoin,
    evidence: Rc<RefCell<EvidenceProbe>>,
}
impl UnresolvedLifecycle for EvidenceLifecycle {
    type Join = <HeldJoin as UnresolvedLifecycle>::Join;
    fn reserve_evidence(&mut self, records: usize, max_bytes: usize) -> Result<(), ()> {
        let mut sink = self.evidence.borrow_mut();
        sink.reserved_before_inspection = sink
            .transport
            .as_ref()
            .is_none_or(|peer| peer.borrow().frames.is_empty());
        sink.reservations.push((records, max_bytes));
        if sink.fail_reserve { Err(()) } else { Ok(()) }
    }
    fn emit_evidence(&mut self, record: super::super::f4::EvidenceRecord) -> Result<(), ()> {
        let mut sink = self.evidence.borrow_mut();
        if sink.fail_emit
            || (sink.fail_overdue && record == super::super::f4::EvidenceRecord::JoinOverdue)
        {
            sink.failed = true;
            Err(())
        } else {
            sink.records.push(record);
            Ok(())
        }
    }
    fn evidence_lost(&mut self) {
        self.evidence.borrow_mut().supervisor_escalations += 1;
    }
    fn stop_and_cutoff(&mut self, session: &str, subscription: &str) -> ReaderCutoff {
        self.held.stop_and_cutoff(session, subscription)
    }
    fn escalate(&mut self, cutoff: ReaderCutoff) {
        self.held.escalate(cutoff);
    }
    fn begin_join(&mut self, session: &str) -> Self::Join {
        self.held.begin_join(session)
    }
}

async fn owned_unresolved_escalation_uses_reserved_independent_evidence(
    cutoff: ReaderCutoff,
    fail_overdue: bool,
) {
    use super::super::f4::{EvidenceRecord, ReportIo};
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(PeerFault::LostAfterDispatch),
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let events = Rc::new(RefCell::new(Vec::new()));
    let evidence = Rc::new(RefCell::new(EvidenceProbe {
        stderr_saturated: true,
        fail_overdue,
        transport: Some(state.clone()),
        ..EvidenceProbe::default()
    }));
    let (release, held) = tokio::sync::oneshot::channel();
    let mut lifecycle = EvidenceLifecycle {
        held: HeldJoin {
            events: events.clone(),
            names: Rc::new(RefCell::new(Vec::new())),
            cutoff,
            release: Some(held),
        },
        evidence: evidence.clone(),
    };
    let stderr_state = Rc::new(RefCell::new(ReportState::default()));
    let mut stderr = BlockedReportIo {
        block_at: BlockAt::Write,
        state: stderr_state.clone(),
    };
    let entered = stderr_state.borrow().entered.clone();
    let blocked_stderr = stderr.write_all(b"synthetic diagnostic");
    tokio::pin!(blocked_stderr);
    tokio::select! { _ = entered.notified() => {}, _ = &mut blocked_stderr => panic!("stderr must remain saturated") }
    let request_baseline = Cell::new(None);
    let run = run_with(&api, limits(), receiver, async |owned| {
        let before = api.requests().len();
        request_baseline.set(Some(before));
        let result = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            result.as_ref().err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        assert!(owned.create_watch_pod(WatchPod::Resumed).await.is_err());
        assert_eq!(api.requests().len(), before);
        result
    });
    let control = async {
        tokio::time::sleep(Duration::from_millis(4_999)).await;
        assert!(evidence.borrow().stderr_saturated);
        assert_eq!(stderr_state.borrow().active, 1);
        assert_eq!(Some(api.requests().len()), request_baseline.get());
        assert_eq!(evidence.borrow().reservations, [(2, 96)]);
        assert!(evidence.borrow().reserved_before_inspection);
        assert_eq!(evidence.borrow().records, [EvidenceRecord::Cutoff(cutoff)]);
        assert_eq!(*events.borrow(), ["stop-cutoff", "join-start"]);
        tokio::time::sleep(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        if fail_overdue {
            assert_eq!(evidence.borrow().records, [EvidenceRecord::Cutoff(cutoff)]);
            assert!(evidence.borrow().failed);
            assert_eq!(evidence.borrow().supervisor_escalations, 1);
        } else {
            assert_eq!(
                evidence.borrow().records,
                [EvidenceRecord::Cutoff(cutoff), EvidenceRecord::JoinOverdue]
            );
        }
        assert_eq!(*events.borrow(), ["stop-cutoff", "join-start", "escalate"]);
        assert_eq!(Some(api.requests().len()), request_baseline.get());
        assert!(
            release.send(()).is_ok(),
            "same pending join must be retained"
        );
    };
    let (result, ()) = tokio::join!(run, control);
    let failure = result
        .err()
        .unwrap_or_else(|| panic!("uncertainty must persist"));
    assert_eq!(
        failure.run.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(
        failure.cleanup.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(
        *events.borrow(),
        ["stop-cutoff", "join-start", "escalate", "join-end"]
    );
    assert_eq!(
        Some(api.requests().len()),
        request_baseline.get(),
        "evidence uncertainty forbids cleanup requests"
    );
    assert!(futures_util::poll!(&mut blocked_stderr).is_pending());
    stderr_state.borrow().release.notify_one();
    assert_eq!(blocked_stderr.await, Ok(()));
    assert_eq!(stderr_state.borrow().active, 0);
}

#[tokio::test(start_paused = true)]
async fn closed_cutoff_uses_reserved_evidence_with_saturated_stderr() {
    owned_unresolved_escalation_uses_reserved_independent_evidence(ReaderCutoff::Closed, false)
        .await;
}
#[tokio::test(start_paused = true)]
async fn unproved_cutoff_uses_reserved_evidence_with_saturated_stderr() {
    owned_unresolved_escalation_uses_reserved_independent_evidence(ReaderCutoff::Unproved, false)
        .await;
}

#[tokio::test(start_paused = true)]
async fn owned_evidence_reservation_failure_stops_before_inspection() {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World::default(),
        frames: Vec::new(),
        fault: None,
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let evidence = Rc::new(RefCell::new(EvidenceProbe {
        fail_reserve: true,
        transport: Some(state.clone()),
        ..EvidenceProbe::default()
    }));
    let mut lifecycle = EvidenceLifecycle {
        held: ready_lifecycle(),
        evidence: evidence.clone(),
    };
    let result = run_with(&api, limits(), receiver, async |owned| {
        owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await
    })
    .await;
    assert!(result.is_err());
    assert_eq!(evidence.borrow().reservations, [(2, 96)]);
    assert!(evidence.borrow().reserved_before_inspection);
    assert!(state.borrow().frames.is_empty());
}

#[tokio::test(start_paused = true)]
async fn owned_evidence_loss_requires_supervisor_escalation_and_unresolved_cleanup() {
    let api = Api::new();
    let sessions = KubernetesSessionStore::new();
    let (sender, receiver) = watch::channel(false);
    let state = Rc::new(RefCell::new(PeerState {
        gate: Gate::new(),
        world: World {
            harness_report: None,
            ..World::default()
        },
        frames: Vec::new(),
        fault: Some(PeerFault::LostAfterDispatch),
        cancel: None,
        hold: None,
        observed_deadline: None,
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    let evidence = Rc::new(RefCell::new(EvidenceProbe {
        fail_emit: true,
        ..EvidenceProbe::default()
    }));
    let mut lifecycle = EvidenceLifecycle {
        held: ready_lifecycle(),
        evidence: evidence.clone(),
    };
    let result = run_with(&api, limits(), receiver, async |owned| {
        let before = api.requests().len();
        let result = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            result.as_ref().err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        let frames = state.borrow().frames.len();
        let retry = owned
            .interrupt_sockets_f4(
                &mut client,
                CommandLimits::LIVE,
                reader(&sessions),
                &mut reporter,
                &mut lifecycle,
            )
            .await;
        assert_eq!(
            retry.err().map(|failure| failure.cause),
            Some(Cause::Unresolved)
        );
        assert_eq!(state.borrow().frames.len(), frames);
        assert!(owned.create_watch_pod(WatchPod::Resumed).await.is_err());
        assert_eq!(api.requests().len(), before);
        result
    })
    .await;
    let failure = result
        .err()
        .unwrap_or_else(|| panic!("evidence loss must not succeed"));
    assert_eq!(
        failure.run.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert_eq!(
        failure.cleanup.map(|failure| failure.cause),
        Some(Cause::Unresolved)
    );
    assert!(evidence.borrow().failed);
    assert_eq!(evidence.borrow().supervisor_escalations, 1);
}

#[tokio::test]
async fn evidence_fixture_records_independent_reservation_and_failure() {
    use super::super::f4::EvidenceRecord;
    let evidence = Rc::new(RefCell::new(EvidenceProbe::default()));
    let mut lifecycle = EvidenceLifecycle {
        held: ready_lifecycle(),
        evidence: evidence.clone(),
    };
    assert_eq!(lifecycle.reserve_evidence(2, 96), Ok(()));
    assert_eq!(
        lifecycle.emit_evidence(EvidenceRecord::Cutoff(ReaderCutoff::Closed)),
        Ok(())
    );
    assert_eq!(lifecycle.emit_evidence(EvidenceRecord::JoinOverdue), Ok(()));
    assert_eq!(evidence.borrow().reservations, [(2, 96)]);
    assert_eq!(evidence.borrow().records.len(), 2);
    evidence.borrow_mut().fail_emit = true;
    assert!(
        lifecycle
            .emit_evidence(EvidenceRecord::JoinOverdue)
            .is_err()
    );
    lifecycle.evidence_lost();
    assert!(evidence.borrow().failed);
    assert_eq!(evidence.borrow().supervisor_escalations, 1);
}

#[tokio::test]
async fn evidence_records_are_fixed_bounded_and_distinguish_cutoffs() {
    use super::super::f4::{EvidenceRecord, evidence_bytes};
    let closed = evidence_bytes(EvidenceRecord::Cutoff(ReaderCutoff::Closed))
        .unwrap_or_else(|| panic!("closed evidence must exist"));
    let unproved = evidence_bytes(EvidenceRecord::Cutoff(ReaderCutoff::Unproved))
        .unwrap_or_else(|| panic!("unproved evidence must exist"));
    let overdue = evidence_bytes(EvidenceRecord::JoinOverdue)
        .unwrap_or_else(|| panic!("overdue evidence must exist"));
    for record in [closed, unproved, overdue] {
        assert!(!record.is_empty() && record.len() <= 96);
    }
    assert_ne!(closed, unproved);
    assert_ne!(closed, overdue);
    assert_ne!(unproved, overdue);
    assert!(std::str::from_utf8(closed).is_ok_and(|text| text.contains("Closed")));
    assert!(std::str::from_utf8(unproved).is_ok_and(|text| text.contains("Unproved")));
    assert!(
        std::str::from_utf8(overdue)
            .is_ok_and(|text| text.to_ascii_lowercase().contains("overdue"))
    );
}

#[tokio::test]
async fn live_cutoff_wires_independent_evidence() {
    let source = include_str!("../kubernetes_fixture.rs");
    let lifecycle = source
        .split("impl<'a> f4::UnresolvedLifecycle for LiveCutoff")
        .nth(1)
        .and_then(|part| part.split("struct ").next())
        .unwrap_or_else(|| panic!("live cutoff must exist"));
    assert!(lifecycle.contains("reserve_evidence"));
    assert!(lifecycle.contains("emit_evidence"));
    assert!(lifecycle.contains("fn evidence_lost("));
}

#[tokio::test(start_paused = true)]
async fn delayed_receipt_does_not_renew_the_inspection_completion_deadline() {
    owned_pending_transport(PeerFault::DelayedReceiptAndStalledCommit, 20_000).await;
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum InspectionCase {
    Refused,
    Lost,
    Truncated,
    Invalid,
    Valid,
}
#[cfg(target_os = "linux")]
struct InspectionFixture {
    case: InspectionCase,
    sends: usize,
}
#[cfg(target_os = "linux")]
impl super::super::f4::InspectionIo for InspectionFixture {
    fn validate(&mut self) -> Result<(), ()> {
        if matches!(self.case, InspectionCase::Refused) {
            Err(())
        } else {
            Ok(())
        }
    }
    async fn send(&mut self, _frame: &[u8]) -> Result<(), ()> {
        self.sends += 1;
        Ok(())
    }
    async fn receive(&mut self) -> Result<Vec<u8>, ()> {
        match self.case {
            InspectionCase::Lost => Err(()),
            InspectionCase::Truncated => Ok(vec![1]),
            InspectionCase::Invalid => Ok(vec![0; 26]),
            _ => {
                let mut frame = vec![1; 26];
                frame[1] = 2;
                Ok(frame)
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn live_inspection_exchange_classifies_possible_dispatch() {
    use super::super::f4::InspectionIo;
    let mut fake = InspectionFixture {
        case: InspectionCase::Valid,
        sends: 0,
    };
    assert_eq!(fake.validate(), Ok(()));
    assert_eq!(fake.send(&[1, 1]).await, Ok(()));
    assert_eq!(fake.receive().await.map(|frame| frame.len()), Ok(26));
    for (case, expected, sends) in [
        (InspectionCase::Refused, Err(TransportError::Refused), 0),
        (InspectionCase::Lost, Err(TransportError::Unresolved), 1),
        (
            InspectionCase::Truncated,
            Err(TransportError::Unresolved),
            1,
        ),
        (InspectionCase::Invalid, Err(TransportError::Unresolved), 1),
    ] {
        let mut transport = super::super::f4::LiveTransport::default();
        let mut io = InspectionFixture { case, sends: 0 };
        assert_eq!(transport.exchange_with(&mut io, &[1, 1]).await, expected);
        assert_eq!(io.sends, sends);
    }
    let mut transport = super::super::f4::LiveTransport::default();
    let mut io = InspectionFixture {
        case: InspectionCase::Valid,
        sends: 0,
    };
    assert!(transport.exchange_with(&mut io, &[1, 1]).await.is_ok());
    assert_eq!(io.sends, 1);
}

#[cfg(target_os = "linux")]
#[tokio::test(start_paused = true)]
async fn owned_lost_live_inspection_reply_is_unresolved() {
    inspection_uncertain_owned(PeerFault::LiveInspectionLost).await;
}

#[tokio::test(start_paused = true)]
async fn overdue_evidence_loss_escalates_while_the_original_join_is_held() {
    owned_unresolved_escalation_uses_reserved_independent_evidence(ReaderCutoff::Closed, true)
        .await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn live_cutoff_notifies_the_injected_supervisor_on_evidence_loss() {
    use super::super::f4::SupervisorEvidence;
    struct Sink(usize);
    impl SupervisorEvidence for Sink {
        fn evidence_lost(&mut self) {
            self.0 += 1;
        }
    }
    let sessions = KubernetesSessionStore::new();
    let mut control = Sink(0);
    control.evidence_lost();
    assert_eq!(control.0, 1);
    let mut sink = Sink(0);
    {
        let mut cutoff = super::super::LiveCutoff {
            sessions: &sessions,
            output: None,
            evidence: Some(&mut sink),
        };
        cutoff.evidence_lost();
    }
    assert_eq!(sink.0, 1);
}
