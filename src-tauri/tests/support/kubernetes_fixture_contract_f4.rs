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
    output: Vec<u8>,
    stderr: Vec<u8>,
    success: bool,
    capture_complete: bool,
    reaped: bool,
    helper_record: bool,
    harness_report: Option<Vec<u8>>,
    journal: bool,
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
            output: b"ESTAB 0 0 synthetic\n".to_vec(),
            stderr: Vec::new(),
            success: true,
            capture_complete: true,
            reaped: true,
            helper_record: true,
            harness_report: Some(report_line("1")),
            journal: true,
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
    fn run(&mut self, operation: SocketOperation, vector: &CommandVector) -> Observation {
        self.events.push(format!("run:{operation:?}"));
        self.calls.push((
            operation,
            vector.executable.into(),
            vector.arguments.iter().map(|s| (*s).into()).collect(),
        ));
        Observation {
            stdout: self.output.clone(),
            stderr: self.stderr.clone(),
            success: self.success,
            capture_complete: self.capture_complete,
            reaped: self.reaped,
        }
    }
    fn record_count(&mut self, count: &str) -> bool {
        self.events.push(format!("record:{count}"));
        self.helper_record
    }
    fn harness_report(&mut self) -> Option<Vec<u8>> {
        self.events.push("harness-report".into());
        self.harness_report.clone()
    }
    fn journal_reset(&mut self) -> bool {
        self.events.push("journal".into());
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
    assert_eq!(gate.eof(&mut world), Ok(vec![1, 4]));
    assert_eq!(world.calls.len(), 2);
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
    f4::{Client, CountReporter, Transport, TransportError},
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
}

struct SyntheticPeer(Rc<RefCell<PeerState>>);

impl Transport for SyntheticPeer {
    async fn exchange(&mut self, frame: &[u8]) -> Result<Vec<u8>, TransportError> {
        let mut state = self.0.borrow_mut();
        state.frames.push(frame.to_vec());
        let PeerState { gate, world, .. } = &mut *state;
        gate.frame(frame, world)
            .map_err(|_| TransportError::Refused)
    }

    async fn finish(&mut self) -> Result<Vec<u8>, TransportError> {
        let fault = self.0.borrow().fault;
        if matches!(fault, Some(PeerFault::MissingEof)) {
            return pending().await;
        }
        if matches!(fault, Some(PeerFault::ProvedNonStart)) {
            self.0.borrow_mut().world.events.push("half-close".into());
            return Ok(vec![1, 4, 0]);
        }
        let mut state = self.0.borrow_mut();
        state.world.events.push("half-close".into());
        let PeerState {
            gate,
            world,
            cancel,
            ..
        } = &mut *state;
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
            return result.map_err(|_| TransportError::Unresolved);
        }
        match fault {
            Some(
                PeerFault::LostAfterDispatch
                | PeerFault::FailedStartedReset
                | PeerFault::CancelAfterDispatch
                | PeerFault::LostReapAfterDispatch,
            ) => Err(TransportError::Unresolved),
            Some(PeerFault::MalformedAfterDispatch) => Ok(vec![1, 99]),
            Some(PeerFault::PartialAfterDispatch) => Ok(vec![1]),
            Some(PeerFault::PanicAfterDispatch) => panic!("synthetic peer panic after dispatch"),
            _ => result.map_err(|_| TransportError::Refused),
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
            owned.interrupt_sockets_f4(&mut client, CommandLimits::LIVE, watch, &mut reporter),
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
            .interrupt_sockets_f4(&mut client, CommandLimits::LIVE, retry_watch, &mut reporter)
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
    release: Option<tokio::sync::oneshot::Receiver<()>>,
}
impl UnresolvedLifecycle for HeldJoin {
    fn stop_and_cutoff(&mut self) {
        self.events.borrow_mut().push("stop-cutoff");
    }
    fn escalate(&mut self) {
        self.events.borrow_mut().push("escalate");
    }
    async fn join(&mut self) {
        self.events.borrow_mut().push("join-start");
        if let Some(release) = self.release.take() {
            let _ = release.await;
        }
        self.events.borrow_mut().push("join-end");
    }
}

#[tokio::test(start_paused = true)]
async fn unresolved_cutoff_precedes_retained_join_and_escalation() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (release, held) = tokio::sync::oneshot::channel();
    let mut lifecycle = HeldJoin {
        events: events.clone(),
        release: Some(held),
    };
    let settling = settle_unresolved(&mut lifecycle);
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
    let result = run_with(&api, limits(), receiver, async |owned| {
        let watch = ReaderWatch {
            sessions: &sessions,
            session_id: "none",
            subscription_id: "none",
            latched: &|_| latches.set(latches.get() + 1),
            overdue: &|_| {},
        };
        owned
            .interrupt_sockets_f4(&mut client, CommandLimits::LIVE, watch, &mut reporter)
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
        0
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
    let output = world.run(SocketOperation::Inspect, &vector);
    assert!(output.success && output.capture_complete && output.reaped);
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
    assert_eq!(
        client.transport.finish().await,
        Err(TransportError::Refused)
    );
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
        release: Some(held),
    };
    lifecycle.stop_and_cutoff();
    lifecycle.escalate();
    lifecycle.join().await;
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
