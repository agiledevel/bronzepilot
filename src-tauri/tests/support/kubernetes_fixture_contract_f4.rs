//! Offline contracts for the contained fixture socket authority.

use super::super::f4_gate::{SocketOperation, command_vector};
use std::path::Path;

fn assert_ss(executable: &str) {
    let path = Path::new(executable);
    assert!(path.is_absolute());
    assert_eq!(path.file_name().and_then(|name| name.to_str()), Some("ss"));
}

#[test]
fn inspect_selects_the_exact_arguments() {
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

#[test]
fn reset_selects_the_exact_arguments() {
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

#[test]
fn both_operations_use_the_same_executable() {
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
    output: Vec<u8>,
    stderr: Vec<u8>,
    success: bool,
    reset_started: bool,
    capture_complete: bool,
    reaped: bool,
    helper_record: bool,
    harness_report: Option<Vec<u8>>,
    journal: bool,
    deny_during_journal: bool,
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
            output: b"ESTAB 0 0 synthetic\n".to_vec(),
            stderr: Vec::new(),
            success: true,
            reset_started: true,
            capture_complete: true,
            reaped: true,
            helper_record: true,
            harness_report: Some(report_line("1")),
            journal: true,
            deny_during_journal: false,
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
    fn run(
        &mut self,
        operation: SocketOperation,
        vector: &CommandVector,
        limits: CommandLimits,
    ) -> Observation {
        self.runner_limits
            .push((limits.run, limits.reap, limits.output));
        self.events.push(format!("run:{operation:?}"));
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
        let started = operation != SocketOperation::Reset || self.reset_started;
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
        if self.deny_during_journal {
            self.denied = Some(Authority::Active);
        }
        self.now += self.advance_during_journal;
        self.journal
    }
}

fn inspect(gate: &mut Gate, world: &mut World, count: u64) -> Vec<u8> {
    let counted = gate
        .frame(&[1, 1], world)
        .expect("authorized inspection must succeed");
    assert_eq!(counted.len(), 26);
    assert_eq!(&counted[..2], &[1, 2]);
    assert_eq!(&counted[2..10], &count.to_be_bytes());
    let mut commit = counted;
    commit[1] = 3;
    commit
}

fn authorized_exchange() {
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1);
    assert_eq!(world.calls.len(), 1);
    assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
    assert_eq!(world.calls.len(), 1, "commit alone must not dispatch");
    assert!(!world.events.contains(&"journal".into()));
    assert_eq!(gate.eof(&mut world), Ok(vec![1, 4, 1]));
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
    assert!(gate.frame(&commit, &mut world).is_err());
    assert_eq!(world.calls.len(), 2);
}

#[test]
fn helper_authorized_exchange_captures_fixed_vectors_and_order() {
    authorized_exchange();
}

#[test]
fn helper_rejects_reset_first_and_bad_frames_without_dispatch() {
    authorized_exchange();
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
            gate.frame(&frame, &mut world).is_err(),
            "frame length {}",
            frame.len()
        );
        assert!(world.calls.is_empty());
    }
}

#[test]
fn helper_rejects_duplicate_and_partial_frames_after_inspection() {
    authorized_exchange();
    for frame in [vec![1, 1], vec![1, 3], vec![1, 4], vec![1, 3, 0]] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let _commit = inspect(&mut gate, &mut world, 1);
        assert!(gate.frame(&frame, &mut world).is_err());
        assert_eq!(world.calls.len(), 1);
    }
}

#[test]
fn helper_rejects_forged_foreign_expired_and_duplicate_receipts() {
    authorized_exchange();
    for case in 0..5 {
        let mut gate = Gate::new();
        let mut world = World::default();
        let mut commit = inspect(&mut gate, &mut world, 1);
        match case {
            0 => commit[9] = 2,
            1 => commit[10] ^= 1,
            2 => world.now = 5_001,
            3 => world.harness_report = Some(report_line("2")),
            _ => world.harness_report = None,
        }
        let sent = gate.frame(&commit, &mut world);
        assert!(sent.is_err() || gate.eof(&mut world).is_err());
        assert_eq!(world.calls.len(), 1);
    }
    let mut first = Gate::new();
    let mut second = Gate::new();
    let mut first_world = World::default();
    let mut second_world = World::default();
    let foreign = inspect(&mut first, &mut first_world, 1);
    let local = inspect(&mut second, &mut second_world, 1);
    assert_ne!(&foreign[10..], &local[10..], "receipts must be fresh");
    let sent = second.frame(&foreign, &mut second_world);
    assert!(sent.is_err() || second.eof(&mut second_world).is_err());
    assert_eq!(second_world.calls.len(), 1);
}

#[test]
fn helper_inspection_refusals_never_dispatch_reset() {
    authorized_exchange();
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
        let result = gate.frame(&[1, 1], &mut world);
        if case == 5 {
            let counted = result.expect("zero count must be recorded and reported");
            assert_eq!(&counted[2..10], &0_u64.to_be_bytes());
            let mut commit = counted;
            commit[1] = 3;
            let sent = gate.frame(&commit, &mut world);
            assert!(sent.is_err() || gate.eof(&mut world).is_err());
            assert!(world.events.contains(&"record:0".into()));
        } else {
            assert!(result.is_err());
        }
        assert_eq!(world.calls.len(), 1);
    }
}

#[test]
fn helper_rechecks_every_authority_before_each_dispatch() {
    authorized_exchange();
    for check in CHECKS {
        let mut gate = Gate::new();
        let mut world = World::default();
        world.denied = Some(check);
        assert!(gate.frame(&[1, 1], &mut world).is_err());
        assert!(world.calls.is_empty(), "{check:?}");
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1);
        world.denied = Some(check);
        let sent = gate.frame(&commit, &mut world);
        assert!(sent.is_err() || gate.eof(&mut world).is_err());
        assert_eq!(world.calls.len(), 1, "{check:?}");
    }
}

#[test]
fn helper_requires_clean_timely_eof_after_one_commit() {
    authorized_exchange();
    for case in 0..4 {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1);
        assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
        match case {
            0 => {
                assert!(gate.frame(&[0], &mut world).is_err());
            }
            1 => {
                assert!(gate.frame(&commit, &mut world).is_err());
            }
            2 => {
                assert!(gate.frame(&commit[..3], &mut world).is_err());
            }
            _ => {
                world.now = 5_001;
            }
        }
        assert!(gate.eof(&mut world).is_err());
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
    }
}

#[test]
fn helper_requires_flushed_intent_before_reset() {
    authorized_exchange();
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1);
    world.journal = false;
    let sent = gate.frame(&commit, &mut world);
    assert!(sent.is_err() || gate.eof(&mut world).is_err());
    assert_eq!(world.calls.len(), 1);
    assert!(world.events.contains(&"journal".into()));
    assert!(gate.frame(&commit, &mut world).is_err());
    assert!(gate.eof(&mut world).is_err());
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
}

struct SyntheticPeer(Rc<RefCell<PeerState>>);

impl Transport for SyntheticPeer {
    async fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        let mut state = self.0.borrow_mut();
        state.frames.push(frame.to_vec());
        if matches!(state.fault, Some(PeerFault::EarlyTerminal)) {
            return Ok(vec![1, 4, 1]);
        }
        if frame.get(1) == Some(&3) {
            return Err(TransportError::Refused);
        }
        let PeerState { gate, world, .. } = &mut *state;
        gate.frame(frame, world)
            .map_err(|_| TransportError::Refused)
    }

    async fn send_commit(&mut self, frame: &[u8]) -> Result<(), TransportError> {
        let mut state = self.0.borrow_mut();
        state.frames.push(frame.to_vec());
        if frame.get(1) != Some(&3) {
            return Err(TransportError::Refused);
        }
        state.world.events.push("write-commit".into());
        let PeerState { gate, world, .. } = &mut *state;
        gate.frame(frame, world)
            .map(|_| ())
            .map_err(|_| TransportError::Refused)
    }

    async fn finish(&mut self) -> Result<Terminal, TransportError> {
        let fault = self.0.borrow().fault;
        if matches!(fault, Some(PeerFault::MissingEof)) {
            return pending().await;
        }
        let mut state = self.0.borrow_mut();
        state.world.events.push("half-close".into());
        let PeerState {
            gate,
            world,
            cancel,
            ..
        } = &mut *state;
        if matches!(
            fault,
            Some(
                PeerFault::ProvedNonStart | PeerFault::TruncatedNonStart | PeerFault::ExtraNonStart
            )
        ) {
            world.reset_started = false;
        }
        if matches!(fault, Some(PeerFault::LostReapAfterDispatch)) {
            world.reaped = false;
        }
        if matches!(fault, Some(PeerFault::FailedStartedReset)) {
            world.success = false;
        }
        let result = gate.eof(world);
        if matches!(fault, Some(PeerFault::CancelAfterDispatch)) {
            if let Some(cancel) = cancel {
                let _ = cancel.send(true);
            }
        }
        drop(state);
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

#[test]
fn helper_recovery_with_outstanding_intent_never_rearms_or_replays() {
    authorized_exchange();
    let mut gate = Gate::recover_unresolved_intent();
    let mut world = World::default();
    assert!(gate.frame(&[1, 1], &mut world).is_err());
    assert!(gate.eof(&mut world).is_err());
    assert!(world.calls.is_empty());
    assert!(!world.events.contains(&"journal".into()));
}

#[test]
fn helper_refuses_receipt_at_and_after_absolute_expiry() {
    authorized_exchange();
    for now in [5_000, 5_001] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1);
        world.now = now;
        let sent = gate.frame(&commit, &mut world);
        assert!(sent.is_err() || gate.eof(&mut world).is_err());
        assert_eq!(world.calls.len(), 1);
        assert!(!world.events.contains(&"journal".into()));
    }
}

#[test]
fn helper_rejects_commit_with_trailing_byte_before_eof() {
    authorized_exchange();
    let mut gate = Gate::new();
    let mut world = World::default();
    let mut commit = inspect(&mut gate, &mut world, 1);
    commit.push(0);
    let sent = gate.frame(&commit, &mut world);
    assert!(sent.is_err() || gate.eof(&mut world).is_err());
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
    let failure = result.expect_err("uncertain settlement cannot succeed");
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
    async fn join(&mut self, session: &str) {
        self.names.borrow_mut().push(session.to_owned());
        self.events.borrow_mut().push("join-start");
        if let Some(release) = self.release.take() {
            let _ = release.await;
        }
        self.events.borrow_mut().push("join-end");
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

#[test]
fn helper_checks_each_absolute_stop_deadline_before_both_dispatches() {
    authorized_exchange();
    for index in 0..5 {
        let mut world = World::default();
        world.deadlines[index] = 100;
        world.now = 100;
        let mut gate = Gate::new();
        assert!(gate.frame(&[1, 1], &mut world).is_err());
        assert!(world.calls.is_empty());

        let mut world = World::default();
        world.deadlines[index] = 100;
        let mut gate = Gate::new();
        let commit = inspect(&mut gate, &mut world, 1);
        world.now = 100;
        let sent = gate.frame(&commit, &mut world);
        assert!(sent.is_err() || gate.eof(&mut world).is_err());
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
    let failure = result.expect_err("a non-start is not a successful reset");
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
    let output = world.run(SocketOperation::Inspect, &vector, CommandLimits::LIVE);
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
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    assert_eq!(
        client.transport.exchange(&[0]).await,
        Err(TransportError::Refused)
    );
    assert!(matches!(
        client.transport.send_commit(&[0]).await,
        Err(TransportError::Refused)
    ));
    assert!(matches!(
        client.transport.finish().await,
        Err(TransportError::Unresolved)
    ));
    let mut reporter = SyntheticReporter {
        state: state.clone(),
        mode: ReportMode::Flush,
        cancel: sender,
    };
    assert_eq!(reporter.record("1").await, Ok(()));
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
    lifecycle.join("reader").await;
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
impl std::io::Write for CapturedReport {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.fail_write {
            return Err(std::io::Error::other("synthetic write failure"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        if self.fail_flush {
            return Err(std::io::Error::other("synthetic flush failure"));
        }
        Ok(())
    }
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

#[test]
fn live_owned_f4_wires_the_existing_reporter_and_unresolved_lifecycle() {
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

#[test]
fn helper_rejects_unrelated_or_oversized_harness_report_lines() {
    authorized_exchange();
    for report in [
        b"unrelated stderr containing 1\n".to_vec(),
        b"Fixture established socket count: 01\n".to_vec(),
        b"Fixture established socket count: 1\nextra".to_vec(),
        vec![b'x'; 97],
        vec![0xff],
    ] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1);
        world.harness_report = Some(report);
        let sent = gate.frame(&commit, &mut world);
        assert!(sent.is_err() || gate.eof(&mut world).is_err());
        assert_eq!(world.calls.len(), 1);
    }
}

#[test]
fn gate_distinguishes_nonstart_from_failed_started_or_unreaped_reset() {
    authorized_exchange();
    for case in 0..3 {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1);
        assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
        match case {
            0 => world.reset_started = false,
            1 => world.success = false,
            _ => world.reaped = false,
        }
        let terminal = gate.eof(&mut world);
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

#[test]
fn gate_rechecks_authority_and_deadline_after_successful_intent_flush() {
    authorized_exchange();
    for expire in [false, true] {
        let mut gate = Gate::new();
        let mut world = World::default();
        let commit = inspect(&mut gate, &mut world, 1);
        assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
        if expire {
            world.deadlines[0] = 100;
            world.advance_during_journal = 100;
        } else {
            world.deny_during_journal = true;
        }
        let terminal = gate.eof(&mut world);
        assert!(terminal.is_err() || terminal == Ok(vec![1, 4, 0]));
        assert!(world.events.contains(&"journal".into()));
        assert_eq!(world.calls.len(), 1);
        assert!(gate.frame(&commit, &mut world).is_err());
        assert!(gate.eof(&mut world).is_err());
        assert_eq!(world.calls.len(), 1);
    }
}

#[test]
fn gate_disconnect_before_complete_commit_never_dispatches_or_rearms() {
    authorized_exchange();
    let mut gate = Gate::new();
    let mut world = World::default();
    let commit = inspect(&mut gate, &mut world, 1);
    let partial = gate.frame(&commit[..commit.len() - 1], &mut world);
    assert!(partial.is_err() || gate.eof(&mut world).is_err());
    assert_eq!(world.calls.len(), 1);
    assert!(gate.frame(&commit, &mut world).is_err());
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

#[test]
fn client_requires_one_complete_equal_length_terminal_and_response_eof() {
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

#[test]
fn receipt_deadline_starts_at_inspection_completion_and_includes_both_reports() {
    authorized_exchange();
    for (report_delay, succeeds) in [(2_999, true), (3_000, false)] {
        let mut gate = Gate::new();
        let mut world = World {
            advance_inspection: 4_000,
            advance_count_report: 2_000,
            advance_harness_report: report_delay,
            ..World::default()
        };
        let commit = inspect(&mut gate, &mut world, 1);
        assert_eq!(world.now, 6_000);
        let sent = gate.frame(&commit, &mut world);
        let result = if sent.is_ok() {
            gate.eof(&mut world)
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

#[test]
fn settlement_deadline_starts_at_receipt_consumption() {
    authorized_exchange();
    for (reset_delay, succeeds) in [(4_999, true), (5_000, false)] {
        let mut gate = Gate::new();
        let mut world = World {
            advance_inspection: 2_000,
            advance_reset: reset_delay,
            ..World::default()
        };
        let commit = inspect(&mut gate, &mut world, 1);
        assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
        let result = gate.eof(&mut world);
        if succeeds {
            assert_eq!(result, Ok(vec![1, 4, 1]));
        } else {
            assert!(result.is_err());
        }
        assert_eq!(world.calls.len(), 2);
    }
}

#[test]
fn operation_and_earliest_stop_expire_during_inspection_or_reset() {
    authorized_exchange();
    for stop in [100, 10_000] {
        let mut gate = Gate::new();
        let mut world = World {
            advance_inspection: stop,
            ..World::default()
        };
        if stop == 100 {
            world.deadlines[2] = stop;
        }
        assert!(gate.frame(&[1, 1], &mut world).is_err());
        assert_eq!(world.calls.len(), 1);
        let mut gate = Gate::new();
        let mut world = World {
            advance_reset: stop,
            ..World::default()
        };
        if stop == 100 {
            world.deadlines[2] = stop;
        }
        let commit = inspect(&mut gate, &mut world, 1);
        assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
        assert!(gate.eof(&mut world).is_err());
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
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(latch_count.get(), 1);
        assert_eq!(cutoff.get(), Some(ReaderCutoff::Closed));
        assert_eq!(overdue.get(), 1);
        assert_eq!(*events.borrow(), ["stop-cutoff", "join-start", "escalate"]);
        assert_eq!(
            api.requests().len(),
            requests_at_latch.get().expect("cutoff must precede join")
        );
        assert!(
            release.send(()).is_ok(),
            "the original join must remain owned"
        );
    };
    let (result, ()) = tokio::join!(run, control);
    let failure = result.expect_err("uncertainty must survive late join success");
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

struct BlockedWriter {
    block_at: BlockAt,
    entered: std::sync::Arc<tokio::sync::Notify>,
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    release: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl BlockedWriter {
    fn block(&self) -> std::io::Result<()> {
        self.entered.notify_one();
        let (lock, wake) = &*self.release;
        let guard = lock
            .lock()
            .map_err(|_| std::io::Error::other("synthetic lock poisoned"))?;
        let (guard, _) = wake
            .wait_timeout_while(guard, Duration::from_secs(8), |released| !*released)
            .map_err(|_| std::io::Error::other("synthetic lock poisoned"))?;
        self.finished
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if *guard {
            Ok(())
        } else {
            Err(std::io::Error::other("synthetic writer safety timeout"))
        }
    }
}

impl std::io::Write for BlockedWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if matches!(self.block_at, BlockAt::Write) {
            self.block()?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if matches!(self.block_at, BlockAt::Flush) {
            self.block()?;
        }
        Ok(())
    }
}

struct ReleaseWriter(std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);
impl Drop for ReleaseWriter {
    fn drop(&mut self) {
        let (lock, wake) = &*self.0;
        if let Ok(mut released) = lock.lock() {
            *released = true;
            wake.notify_all();
        }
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
    }));
    let mut client = Client::new(SyntheticPeer(state.clone()));
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started_wall = std::time::Instant::now();
    let release = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let _release_on_exit = ReleaseWriter(release.clone());
    let mut reporter = ExistingReporter {
        output: BlockedWriter {
            block_at,
            entered: entered.clone(),
            finished: finished.clone(),
            release,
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
    tokio::select! {
        _ = entered.notified() => {},
        result = &mut run => panic!("reporter never entered the blocking writer: {result:?}"),
    }
    tokio::time::advance(Duration::from_millis(5_001)).await;
    let result = tokio::time::timeout(Duration::from_millis(1), &mut run)
        .await
        .expect("owned F4 must return while the actual writer remains blocked");
    assert!(result.is_err());
    assert!(
        !finished.load(std::sync::atomic::Ordering::SeqCst),
        "the writer must still be blocked when the owned operation returns"
    );
    assert!(
        started_wall.elapsed() < Duration::from_secs(6),
        "a synchronous writer must not stall the runtime"
    );
    let state = state.borrow();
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

#[test]
fn helper_accepts_the_exact_aggregate_capture_limit() {
    authorized_exchange();
    let mut gate = Gate::new();
    let mut world = World::default();
    world.output = vec![b'\n'; 32_767];
    world.output.push(b'x');
    world.stderr = vec![b'x'; 32_768];
    let commit = inspect(&mut gate, &mut world, 1);
    assert_eq!(world.output.len() + world.stderr.len(), 64 * 1024);
    assert_eq!(gate.frame(&commit, &mut world), Ok(Vec::new()));
    assert_eq!(gate.eof(&mut world), Ok(vec![1, 4, 1]));
    assert_eq!(world.calls.len(), 2);
}
