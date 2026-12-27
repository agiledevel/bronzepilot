//! Locked contract for the offline half of #40 (TP03, TP12). Only the contract
//! author edits this file. All input is synthetic: scripted events, scripted
//! actions and paused Tokio time. Nothing here starts a process or a socket.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use bronzepilot::contracts::{TalosProbeEventDto, TalosProbeState};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, sleep, sleep_until},
};

use super::{
    enter_live,
    evidence::{
        End, Ended, MAX_EVENTS, Received, Timeline, Verdict, judge_exhaustion, judge_idle,
        judge_resume,
    },
    live_binds_signals, live_entry, live_observes_attempts,
    ownership::{
        Capabilities, Case, CaseWorld, Cause, Cleanup, CleanupState, MAX_REPORT_BYTES, Probe,
        REPORT_PREFIX, RunReport, Signal, Stage, StreamHandle, WorkerProcess, report_line,
    },
    run_case,
};

const SESSION: &str = "talos-session-1";
const SAMPLES: &str = include_str!("../../../tests/fixtures/talos-stream-reports.jsonl");

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn secs(value: u64) -> Duration {
    Duration::from_secs(value)
}

// ---------------------------------------------------------------------------
// Synthetic projections
// ---------------------------------------------------------------------------

fn data(sequence: u64, generation: u64, snapshot: bool, stage: &str) -> TalosProbeEventDto {
    TalosProbeEventDto {
        session_id: SESSION.to_owned(),
        state: TalosProbeState::Healthy,
        version: Some("v1.14.9".to_owned()),
        stage: Some(stage.to_owned()),
        ready: Some(stage == "running"),
        deleted: false,
        sequence: sequence.to_string(),
        generation: generation.to_string(),
        snapshot,
    }
}

fn stale(sequence: u64, generation: u64) -> TalosProbeEventDto {
    TalosProbeEventDto {
        state: TalosProbeState::Stale,
        version: None,
        stage: None,
        ready: None,
        ..data(sequence, generation, false, "")
    }
}

fn at(time: u64, event: TalosProbeEventDto) -> Received {
    Received {
        at: ms(time),
        event,
    }
}

fn ended(time: u64, end: End) -> Ended {
    Ended { at: ms(time), end }
}

fn unavailable(time: u64) -> Ended {
    ended(time, End::Failed("TALOS_UNAVAILABLE".to_owned()))
}

fn timeline<'a>(events: &'a [Received], end: Option<&'a Ended>) -> Timeline<'a> {
    Timeline {
        session_id: SESSION,
        events,
        end,
    }
}

// ---------------------------------------------------------------------------
// Stall and idle rules
// ---------------------------------------------------------------------------

/// Last current projection at 10 s, then the marker and terminal offsets.
fn exhaustion(marker: u64, terminal: u64) -> Verdict {
    let events = [
        at(10_000, data(0, 1, true, "running")),
        at(10_000 + marker, stale(0, 1)),
    ];
    let end = unavailable(10_000 + terminal);
    judge_exhaustion(timeline(&events, Some(&end)), ms(10_001)).verdict
}

#[test]
fn stall_marker_window_boundaries() {
    for (marker, verdict) in [
        (29_900, Verdict::Review),
        (30_000, Verdict::Pass),
        (45_000, Verdict::Pass),
        (45_001, Verdict::Review),
        (50_000, Verdict::Review),
        (50_001, Verdict::Failed),
    ] {
        assert_eq!(exhaustion(marker, 80_000), verdict, "marker {marker} ms");
    }
}

#[test]
fn stall_terminal_window_boundaries() {
    for (terminal, verdict) in [
        (92_000, Verdict::Pass),
        (92_001, Verdict::Review),
        (97_000, Verdict::Review),
        (97_001, Verdict::Failed),
    ] {
        assert_eq!(exhaustion(40_000, terminal), verdict, "terminal {terminal}");
    }
}

#[test]
fn stall_clocks_start_at_the_last_current_projection() {
    let events = [
        at(0, data(0, 1, true, "running")),
        at(20_000, data(1, 1, false, "running")),
        at(55_000, stale(1, 1)),
    ];
    let end = unavailable(100_000);
    let judged = judge_exhaustion(timeline(&events, Some(&end)), ms(1_000));
    assert_eq!(judged.verdict, Verdict::Pass);
    assert_eq!(judged.millis.get("marker"), Some(&35_000));
    assert_eq!(judged.millis.get("terminal"), Some(&80_000));
    assert_eq!(judged.millis.get("interrupt_to_marker"), Some(&54_000));
}

#[test]
fn stall_exhaustion_rejects_contradicting_streams() {
    let base = vec![at(0, data(0, 1, true, "running")), at(40_000, stale(0, 1))];
    let end = unavailable(80_000);
    let judge = |events: &[Received], end: Option<&Ended>| {
        judge_exhaustion(timeline(events, end), ms(1)).verdict
    };
    assert_eq!(judge(&base, Some(&end)), Verdict::Pass, "valid control");

    let mut current = base.clone();
    current.push(at(41_000, data(1, 2, true, "running")));
    assert_eq!(judge(&current, Some(&end)), Verdict::Failed);
    for wrong in [
        ended(80_000, End::Clean),
        ended(80_000, End::Cancelled),
        ended(80_000, End::Failed("TALOS_UNAUTHORIZED".to_owned())),
    ] {
        assert_eq!(judge(&base, Some(&wrong)), Verdict::Failed, "{wrong:?}");
    }
    assert_eq!(judge(&base, None), Verdict::Failed);
    assert_eq!(judge(&base[..1], Some(&end)), Verdict::Failed);

    let mut flood = vec![base[0].clone(); MAX_EVENTS];
    flood.push(base[1].clone());
    assert_eq!(judge(&flood, Some(&end)), Verdict::Failed);

    // The cap alone: every projection here is valid and only their number
    // differs. The counts are fixed, so a changed limit does not move them.
    for (current, verdict) in [(263, Verdict::Pass), (264, Verdict::Failed)] {
        let mut events = vec![at(0, data(0, 1, true, "running"))];
        events
            .extend((1..current).map(|sequence| at(sequence, data(sequence, 1, false, "running"))));
        events.push(at(current - 1 + 40_000, stale(current - 1, 1)));
        let end = unavailable(current - 1 + 80_000);
        assert_eq!(
            judge(&events, Some(&end)),
            verdict,
            "{current} current projections and the marker"
        );
    }
}

#[test]
fn resume_requires_the_exact_replacement_within_twenty_seconds() {
    let judge = |time: u64, replacement: TalosProbeEventDto| {
        let events = [
            at(0, data(0, 1, true, "running")),
            at(40_000, stale(0, 1)),
            at(time, replacement),
        ];
        judge_resume(timeline(&events, None), ms(1), ms(41_000)).verdict
    };
    let good = data(1, 2, true, "running");
    assert_eq!(judge(43_000, good.clone()), Verdict::Pass, "valid control");
    assert_eq!(judge(61_000, good.clone()), Verdict::Pass);
    assert_eq!(judge(61_001, good.clone()), Verdict::Failed);
    let mut foreign = good.clone();
    foreign.session_id = "talos-session-2".to_owned();
    for wrong in [
        foreign,
        data(1, 1, true, "running"),
        data(1, 3, true, "running"),
        data(0, 2, true, "running"),
        data(2, 2, true, "running"),
        data(1, 2, false, "running"),
    ] {
        assert_eq!(judge(43_000, wrong.clone()), Verdict::Failed, "{wrong:?}");
    }
}

#[test]
fn idle_needs_silence_and_a_current_advancing_stream() {
    let first = at(0, data(0, 1, true, "running"));
    let judge = |events: &[Received], until: u64, end: Option<&Ended>| {
        judge_idle(timeline(events, end), ms(until))
    };
    let alone = std::slice::from_ref(&first);
    assert_eq!(judge(alone, 45_000, None), Verdict::Pass);
    assert_eq!(judge(alone, 44_999, None), Verdict::Review);
    let chatty = [first.clone(), at(30_000, data(1, 1, false, "running"))];
    assert_eq!(judge(&chatty, 65_000, None), Verdict::Review);
    let marked = [first.clone(), at(50_000, stale(0, 1))];
    assert_eq!(judge(&marked, 65_000, None), Verdict::Failed);
    let backwards = [
        at(0, data(3, 1, true, "running")),
        at(1_000, data(2, 1, false, "running")),
    ];
    assert_eq!(judge(&backwards, 65_000, None), Verdict::Failed);
    let end = ended(50_000, End::Clean);
    assert_eq!(judge(alone, 65_000, Some(&end)), Verdict::Failed);
}

// ---------------------------------------------------------------------------
// Report and command shape
// ---------------------------------------------------------------------------

fn sample(index: usize) -> serde_json::Value {
    SAMPLES
        .lines()
        .nth(index)
        .and_then(|line| line.strip_prefix(REPORT_PREFIX))
        .and_then(|payload| serde_json::from_str(payload).ok())
        .unwrap_or_else(|| panic!("sample {index} must be a prefixed JSON line"))
}

/// Passing control: the shared samples are well formed and bounded.
#[test]
fn shared_samples_are_bounded_prefixed_json() {
    assert_eq!(SAMPLES.lines().count(), 6);
    for (index, line) in SAMPLES.lines().enumerate() {
        assert!(line.len() <= REPORT_PREFIX.len() + MAX_REPORT_BYTES);
        assert!(sample(index).is_object());
    }
}

/// Passing control: the wire tokens are fixed by the derived serialization.
#[test]
fn report_tokens_are_fixed() {
    let tokens = serde_json::to_value((
        [
            Case::StallExhaustion,
            Case::StallResume,
            Case::Idle,
            Case::Reboot,
            Case::Cancellation,
        ],
        [Stage::Preflight, Stage::Work, Stage::Judge, Stage::Cleanup],
        [
            Cause::None,
            Cause::WorkTimeout,
            Cause::WorkPanicked,
            Cause::ActionFailed,
            Cause::MarkerMissing,
            Cause::BadResult,
            Cause::AttemptsUnobserved,
            Cause::UnclearOutage,
            Cause::IdentityMismatch,
            Cause::AlreadyStopped,
            Cause::IdentityChanged,
            Cause::StopCommandPending,
            Cause::ResumeCommandPending,
            Cause::ResumeFailed,
            Cause::ResumeUnconfirmed,
            Cause::RebootClientRunning,
            Cause::RebootFailed,
            Cause::StreamShutdownTimeout,
            Cause::ProbeShutdownTimeout,
            Cause::WorkerNotRunning,
            Cause::SignalsUnbound,
        ],
    ))
    .unwrap_or_else(|_| panic!("tokens serialize"));
    let expected = serde_json::json!([
        [
            "stall_exhaustion",
            "stall_resume",
            "idle",
            "reboot",
            "cancellation"
        ],
        ["preflight", "work", "judge", "cleanup"],
        [
            "none",
            "work_timeout",
            "work_panicked",
            "action_failed",
            "marker_missing",
            "bad_result",
            "attempts_unobserved",
            "unclear_outage",
            "identity_mismatch",
            "already_stopped",
            "identity_changed",
            "stop_command_pending",
            "resume_command_pending",
            "resume_failed",
            "resume_unconfirmed",
            "reboot_client_running",
            "reboot_failed",
            "stream_shutdown_timeout",
            "probe_shutdown_timeout",
            "worker_not_running",
            "signals_unbound"
        ]
    ]);
    assert_eq!(tokens, expected);
}

#[test]
fn report_line_matches_the_shared_samples() {
    let pass = RunReport {
        case: Case::StallExhaustion,
        run: 1,
        verdict: Verdict::Pass,
        stage: Stage::Judge,
        cause: Cause::None,
        cleanup: Cleanup {
            state: CleanupState::Resolved,
            failures: Vec::new(),
        },
        millis: [
            ("marker", 40_000),
            ("scheduling_delay", 3),
            ("terminal", 80_000),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into(),
    };
    let failed = RunReport {
        verdict: Verdict::Failed,
        stage: Stage::Cleanup,
        cause: Cause::ResumeUnconfirmed,
        cleanup: Cleanup {
            state: CleanupState::Unresolved,
            failures: vec![Cause::ResumeUnconfirmed],
        },
        millis: Default::default(),
        ..pass.clone()
    };
    for (report, index) in [(pass, 0), (failed, 5)] {
        let line = report_line(&report);
        assert!(!line.contains('\n'));
        let payload = line
            .strip_prefix(REPORT_PREFIX)
            .unwrap_or_else(|| panic!("the line must carry the prefix"));
        assert!(payload.len() <= MAX_REPORT_BYTES);
        let value: serde_json::Value =
            serde_json::from_str(payload).unwrap_or_else(|_| panic!("payload must be JSON"));
        assert_eq!(value, sample(index));
    }
}

#[test]
fn the_live_adapter_cannot_observe_attempts() {
    assert!(!live_observes_attempts());
}

// ---------------------------------------------------------------------------
// Scripted world
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Call {
    Stop,
    Resume,
    Stream,
    StopStream,
    ShutdownStream,
    Probe,
    ShutdownProbe,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reply {
    Works,
    Fails,
    Never,
    Ineffective,
}

/// What the stream does after its trigger (SIGSTOP or reboot).
#[derive(Clone, Copy)]
enum After {
    Nothing,
    Ends(Duration),
    Exhausts(Duration),
    ReplacesOnResume,
}

/// How the stream answers a stop.
#[derive(Clone, Copy)]
enum OnStop {
    /// Accepted; ends `cancelled` after `cancel_delay`.
    Cancels,
    /// Refused; the stream stays active.
    Rejects,
}

/// What is queued before the resume, once the marker is out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BeforeResume {
    /// The successor, right behind the marker.
    Successor,
    /// The successor, during the next identity check.
    SuccessorAtCheck,
    /// A clean stream end, together with the marker.
    StreamEnd,
}

#[derive(Clone)]
struct Script {
    processes: Vec<WorkerProcess>,
    stop: Reply,
    resume: Reply,
    restart_after_stop: bool,
    panic_on_processes: bool,
    panic_on_stop: bool,
    silent_start: bool,
    marker: Duration,
    after: After,
    cancel_delay: Duration,
    down: Duration,
    stream_shutdown_hangs: bool,
    probe_shutdown_hangs: bool,
    work_gate_hangs: bool,
    on_stop: OnStop,
    /// Delay of the first projection.
    first_after: Duration,
    binds_signals: bool,
    /// The stop lands, and its command returns, this long after dispatch. It
    /// is withdrawn if its receiver is dropped first.
    stop_lands_after: Duration,
    /// The stop command returns at once; the worker is seen stopped later.
    seen_stopped_after: Duration,
    /// The stopped worker runs again this long after the stop.
    revive_after: Option<Duration>,
    /// Another process takes the PID just before this delivery.
    replaced_before: Option<Signal>,
    /// Matching panics from this long after the trigger, once or every time.
    identity_panic: Option<(Duration, bool)>,
    before_resume: Option<BeforeResume>,
    /// The successor follows CONT by this long; zero queues it inside the call.
    successor_after_resume: Option<Duration>,
    /// A further current projection this long after the stop; the marker then
    /// repeats its sequence.
    current_after_stop: Option<Duration>,
}

const WORKER: WorkerProcess = WorkerProcess {
    pid: 4_242,
    start_time: 7,
    stopped: false,
};

fn stall() -> Script {
    Script {
        processes: vec![WORKER],
        stop: Reply::Works,
        resume: Reply::Works,
        restart_after_stop: false,
        panic_on_processes: false,
        panic_on_stop: false,
        silent_start: false,
        marker: secs(40),
        after: After::Exhausts(secs(80)),
        cancel_delay: ms(10),
        down: Duration::ZERO,
        stream_shutdown_hangs: false,
        probe_shutdown_hangs: false,
        work_gate_hangs: false,
        on_stop: OnStop::Cancels,
        first_after: Duration::ZERO,
        binds_signals: true,
        stop_lands_after: Duration::ZERO,
        seen_stopped_after: Duration::ZERO,
        revive_after: None,
        replaced_before: None,
        identity_panic: None,
        before_resume: None,
        successor_after_resume: None,
        current_after_stop: None,
    }
}

#[derive(Default)]
struct State {
    calls: Vec<(Instant, Call)>,
    streams: usize,
    processes: Option<Vec<WorkerProcess>>,
    trigger: Option<Instant>,
    panicked: bool,
    /// Start time of every instance that received a signal.
    delivered: Vec<(u64, Signal)>,
    resumed: bool,
    successor_at_check: bool,
    identity_panicked: bool,
    events: Option<mpsc::UnboundedSender<TalosProbeEventDto>>,
    end: Option<oneshot::Sender<End>>,
    /// Keeps the senders of commands that never return.
    held: Vec<oneshot::Sender<bool>>,
    held_units: Vec<oneshot::Sender<()>>,
}

struct World {
    runs: Vec<Script>,
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn ready<T>(value: T) -> oneshot::Receiver<T> {
    let (sender, receiver) = oneshot::channel();
    let _ = sender.send(value);
    receiver
}

fn emit(state: &Mutex<State>, event: TalosProbeEventDto) {
    if let Some(events) = &lock(state).events {
        let _ = events.send(event);
    }
}

fn finish(state: &Mutex<State>, end: End) {
    if let Some(sender) = lock(state).end.take() {
        let _ = sender.send(end);
    }
}

fn set_stopped(state: &Mutex<State>, initial: &[WorkerProcess], stopped: bool) {
    let mut state = lock(state);
    for process in state.processes.get_or_insert_with(|| initial.to_vec()) {
        process.stopped = stopped;
    }
}

/// Stops the instance started at `start_time`; false if it no longer holds the
/// PID, and then nothing changes.
fn stop_instance(state: &Mutex<State>, initial: &[WorkerProcess], start_time: u64) -> bool {
    let mut state = lock(state);
    let processes = state.processes.get_or_insert_with(|| initial.to_vec());
    let mut found = false;
    for process in processes.iter_mut().filter(|p| p.start_time == start_time) {
        process.stopped = true;
        found = true;
    }
    found
}

/// Another process now holds the worker's PID; it is running.
fn replace_process(state: &Mutex<State>, initial: &[WorkerProcess]) {
    let mut state = lock(state);
    for process in state.processes.get_or_insert_with(|| initial.to_vec()) {
        process.start_time += 1;
        process.stopped = false;
    }
}

/// Plays one run's stream and observations from the trigger on.
async fn play(state: Arc<Mutex<State>>, script: Script, from: Instant, sequence: u64) {
    if let After::Ends(offset) = script.after {
        sleep_until(from + offset).await;
        return finish(&state, End::Clean);
    }
    let mut last = sequence;
    if let Some(delay) = script.current_after_stop {
        sleep_until(from + delay).await;
        last += 1;
        emit(&state, data(last, 1, false, "running"));
    }
    sleep_until(from + script.marker).await;
    emit(&state, stale(last, 1));
    match script.before_resume {
        Some(BeforeResume::Successor) => emit(&state, successor()),
        Some(BeforeResume::SuccessorAtCheck) => lock(&state).successor_at_check = true,
        Some(BeforeResume::StreamEnd) => finish(&state, End::Clean),
        None => {}
    }
    match script.after {
        After::Nothing | After::ReplacesOnResume | After::Ends(_) => {}
        After::Exhausts(offset) => {
            sleep_until(from + offset).await;
            finish(&state, End::Failed("TALOS_UNAVAILABLE".to_owned()));
        }
    }
}

impl World {
    fn new(runs: Vec<Script>) -> Arc<Self> {
        Arc::new(Self {
            runs,
            state: Arc::default(),
        })
    }

    fn script(&self) -> Script {
        let index = lock(&self.state).streams.saturating_sub(1);
        self.runs
            .get(index)
            .or_else(|| self.runs.last())
            .cloned()
            .unwrap_or_else(stall)
    }

    fn record(&self, call: Call) {
        lock(&self.state).calls.push((Instant::now(), call));
    }

    fn count(&self, call: Call) -> usize {
        self.times(call).len()
    }

    fn times(&self, call: Call) -> Vec<Instant> {
        let state = lock(&self.state);
        state
            .calls
            .iter()
            .filter(|(_, held)| *held == call)
            .map(|(time, _)| *time)
            .collect()
    }

    fn set_stopped(&self, stopped: bool) {
        let initial = self.script().processes;
        let mut state = lock(&self.state);
        for process in state.processes.get_or_insert(initial) {
            process.stopped = stopped;
        }
    }
}

impl CaseWorld for World {
    fn session_id(&self) -> String {
        SESSION.to_owned()
    }

    fn worker_processes(&self) -> Vec<WorkerProcess> {
        let script = self.script();
        let panics = {
            let mut state = lock(&self.state);
            let panics = script.panic_on_processes && !state.panicked;
            state.panicked |= panics;
            let late = script.identity_panic.is_some_and(|(after, every)| {
                (every || !state.identity_panicked)
                    && state.trigger.is_some_and(|from| from.elapsed() >= after)
            });
            state.identity_panicked |= late;
            panics || late
        };
        assert!(!panics, "scripted panic while matching the worker");
        if std::mem::take(&mut lock(&self.state).successor_at_check) {
            emit(&self.state, successor());
        }
        lock(&self.state)
            .processes
            .clone()
            .unwrap_or(script.processes)
    }

    fn binds_signals(&self) -> bool {
        self.script().binds_signals
    }

    fn start_signal(&self, target: WorkerProcess, signal: Signal) -> oneshot::Receiver<bool> {
        assert_eq!(
            target.pid, WORKER.pid,
            "only the matched worker may be signalled"
        );
        let script = self.script();
        self.record(match signal {
            Signal::Stop => Call::Stop,
            Signal::Continue => Call::Resume,
        });
        if script.replaced_before == Some(signal) {
            replace_process(&self.state, &script.processes);
        }
        let current = lock(&self.state)
            .processes
            .clone()
            .unwrap_or_else(|| script.processes.clone());
        // A bound signal reaches exactly the matched instance or nobody.
        if !current
            .iter()
            .any(|process| process.start_time == target.start_time)
        {
            return ready(false);
        }
        // A delayed stop is delivered only when and if it lands.
        if !(signal == Signal::Stop && script.stop_lands_after > Duration::ZERO) {
            lock(&self.state)
                .delivered
                .push((target.start_time, signal));
        }
        let reply = match signal {
            Signal::Stop if script.stop_lands_after > Duration::ZERO => {
                let (sender, receiver) = oneshot::channel();
                let state = Arc::clone(&self.state);
                tokio::spawn(async move {
                    sleep(script.stop_lands_after).await;
                    // An abandoned command can no longer land.
                    if sender.is_closed() {
                        return;
                    }
                    if !stop_instance(&state, &script.processes, target.start_time) {
                        let _ = sender.send(false);
                        return;
                    }
                    lock(&state)
                        .delivered
                        .push((target.start_time, Signal::Stop));
                    let from = Instant::now();
                    lock(&state).trigger = Some(from);
                    tokio::spawn(play(Arc::clone(&state), script.clone(), from, 0));
                    let _ = sender.send(true);
                });
                return receiver;
            }
            Signal::Stop => {
                if script.seen_stopped_after > Duration::ZERO {
                    let state = Arc::clone(&self.state);
                    let (after, initial) = (script.seen_stopped_after, script.processes.clone());
                    tokio::spawn(async move {
                        sleep(after).await;
                        if !lock(&state).resumed {
                            stop_instance(&state, &initial, target.start_time);
                        }
                    });
                } else if script.stop != Reply::Ineffective {
                    self.set_stopped(true);
                }
                if let Some(after) = script.revive_after {
                    let state = Arc::clone(&self.state);
                    let initial = script.processes.clone();
                    tokio::spawn(async move {
                        sleep(after).await;
                        set_stopped(&state, &initial, false);
                    });
                }
                if script.restart_after_stop {
                    for process in lock(&self.state).processes.iter_mut().flatten() {
                        process.start_time += 1;
                    }
                }
                assert!(!script.panic_on_stop, "scripted panic during SIGSTOP");
                let from = Instant::now();
                lock(&self.state).trigger = Some(from);
                tokio::spawn(play(Arc::clone(&self.state), script.clone(), from, 0));
                script.stop
            }
            Signal::Continue => {
                lock(&self.state).resumed = true;
                match script.successor_after_resume {
                    Some(Duration::ZERO) => emit(&self.state, successor()),
                    Some(delay) => {
                        let state = Arc::clone(&self.state);
                        tokio::spawn(async move {
                            sleep(delay).await;
                            emit(&state, successor());
                        });
                    }
                    None => {}
                }
                if script.resume == Reply::Works {
                    self.set_stopped(false);
                    if matches!(script.after, After::ReplacesOnResume) {
                        let state = Arc::clone(&self.state);
                        tokio::spawn(async move {
                            sleep(secs(2)).await;
                            emit(&state, data(1, 2, true, "running"));
                        });
                    }
                }
                script.resume
            }
        };
        match reply {
            Reply::Works | Reply::Ineffective => ready(true),
            Reply::Fails => ready(false),
            Reply::Never => {
                let (sender, receiver) = oneshot::channel();
                lock(&self.state).held.push(sender);
                receiver
            }
        }
    }

    fn start_stream(&self) -> StreamHandle {
        self.record(Call::Stream);
        let (events_sender, events) = mpsc::unbounded_channel();
        let (end_sender, end) = oneshot::channel();
        let mut state = lock(&self.state);
        state.streams += 1;
        state.trigger = None;
        state.resumed = false;
        state.successor_at_check = false;
        state.events = Some(events_sender.clone());
        state.end = Some(end_sender);
        drop(state);
        let script = self.script();
        let first = data(0, 1, true, "running");
        if script.first_after > Duration::ZERO {
            tokio::spawn(async move {
                sleep(script.first_after).await;
                let _ = events_sender.send(first);
            });
        } else if !script.silent_start {
            let _ = events_sender.send(first);
        }
        StreamHandle { events, end }
    }

    fn stop_stream(&self) -> bool {
        self.record(Call::StopStream);
        let script = self.script();
        if matches!(script.on_stop, OnStop::Rejects) {
            return false;
        }
        let sender = lock(&self.state).end.take();
        let Some(sender) = sender else {
            return false;
        };
        tokio::spawn(async move {
            sleep(script.cancel_delay).await;
            let _ = sender.send(End::Cancelled);
        });
        true
    }

    fn shutdown_stream(&self) -> oneshot::Receiver<()> {
        self.record(Call::ShutdownStream);
        if !self.script().stream_shutdown_hangs {
            return ready(());
        }
        let (sender, receiver) = oneshot::channel();
        lock(&self.state).held_units.push(sender);
        receiver
    }

    fn start_probe(&self) -> oneshot::Receiver<Probe> {
        self.record(Call::Probe);
        let script = self.script();
        let stopped = self.worker_stopped();
        let now = Instant::now();
        let up = {
            let state = lock(&self.state);
            let since = state.trigger.map(|from| now - from);
            !stopped && since.is_none_or(|since| since >= script.down)
        };
        ready(Probe {
            fresh: up,
            running: up,
        })
    }

    fn shutdown_probe(&self) -> oneshot::Receiver<()> {
        self.record(Call::ShutdownProbe);
        if !self.script().probe_shutdown_hangs {
            return ready(());
        }
        let (sender, receiver) = oneshot::channel();
        lock(&self.state).held_units.push(sender);
        receiver
    }

    fn work_gate(&self) -> oneshot::Receiver<()> {
        if !self.script().work_gate_hangs {
            return ready(());
        }
        let (sender, receiver) = oneshot::channel();
        lock(&self.state).held_units.push(sender);
        receiver
    }
}

impl World {
    fn worker_stopped(&self) -> bool {
        lock(&self.state)
            .processes
            .iter()
            .flatten()
            .any(|process| process.stopped)
    }
}

/// Temporary in A: the stall, signal, probe and shutdown half of
/// `scripted_world_control`, which B restores.
#[tokio::test(start_paused = true)]
async fn scripted_world_stall_control() {
    let world = World::new(vec![stall()]);
    let dynamic: Arc<dyn CaseWorld> = Arc::clone(&world) as _;
    assert_eq!(dynamic.session_id(), SESSION);
    assert_eq!(dynamic.worker_processes(), vec![WORKER]);
    assert!(dynamic.binds_signals());
    let mut stream = dynamic.start_stream();
    let start = Instant::now();
    assert_eq!(dynamic.start_signal(WORKER, Signal::Stop).await, Ok(true));
    assert!(world.worker_stopped());
    assert_eq!(
        dynamic.start_probe().await.map(|probe| probe.fresh),
        Ok(false)
    );
    assert_eq!(
        stream.end.await,
        Ok(End::Failed("TALOS_UNAVAILABLE".to_owned()))
    );
    assert_eq!(start.elapsed(), secs(80));
    let states = std::iter::from_fn(|| stream.events.try_recv().ok())
        .map(|event| event.state)
        .collect::<Vec<_>>();
    assert_eq!(states.len(), 2);
    assert_eq!(states.last(), Some(&TalosProbeState::Stale));
    assert_eq!(
        dynamic.start_signal(WORKER, Signal::Continue).await,
        Ok(true)
    );
    assert!(!world.worker_stopped());
    let probe = dynamic.start_probe().await;
    assert_eq!(probe.map(|probe| probe.running), Ok(true));
    assert!(!dynamic.stop_stream());
    assert_eq!(dynamic.shutdown_stream().await, Ok(()));
    assert_eq!(dynamic.shutdown_probe().await, Ok(()));
    assert_eq!(dynamic.work_gate().await, Ok(()));
    assert_eq!(world.count(Call::Probe), 2);
}

// ---------------------------------------------------------------------------
// Case runners and cleanup ownership
// ---------------------------------------------------------------------------

async fn run(world: &Arc<World>, case: Case) -> (Vec<RunReport>, Duration) {
    let start = Instant::now();
    let reports = run_case(Arc::clone(world) as _, case).await;
    (reports, start.elapsed())
}

async fn one(world: &Arc<World>, case: Case) -> (RunReport, Duration) {
    let (mut reports, elapsed) = run(world, case).await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    let report = reports.remove(0);
    assert_eq!((report.case, report.run), (case, 1));
    (report, elapsed)
}

#[track_caller]
fn assert_clean(report: &RunReport, verdict: Verdict) {
    assert_eq!(report.verdict, verdict, "{report:?}");
    assert_eq!(report.cleanup.state, CleanupState::Resolved, "{report:?}");
    assert!(report.cleanup.failures.is_empty(), "{report:?}");
}

#[track_caller]
fn assert_unresolved(report: &RunReport, failure: Cause) {
    assert_ne!(report.verdict, Verdict::Pass, "{report:?}");
    assert_eq!(report.cleanup.state, CleanupState::Unresolved, "{report:?}");
    assert!(report.cleanup.failures.contains(&failure), "{report:?}");
    assert!(report.cleanup.failures.len() <= 6, "{report:?}");
}

#[tokio::test(start_paused = true)]
async fn stall_exhaustion_runs_and_resumes_the_worker_once() {
    let world = World::new(vec![stall()]);
    let (report, elapsed) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Pass);
    assert_eq!(report.cause, Cause::None);
    for (name, value) in [("marker", 40_000), ("terminal", 80_000)] {
        let measured = report.millis.get(name).copied().unwrap_or_default();
        assert!(
            (value..=value + 100).contains(&measured),
            "{name} {measured}"
        );
    }
    assert!(report.millis.contains_key("scheduling_delay"));
    assert_eq!((world.count(Call::Stop), world.count(Call::Resume)), (1, 1));
    assert!(!world.worker_stopped());
    assert!(world.count(Call::Probe) >= 1);
    assert_eq!(world.count(Call::ShutdownStream), 1);
    assert!(elapsed <= secs(420));
}

#[tokio::test(start_paused = true)]
async fn stall_resume_runs_to_a_replacement_and_cancels() {
    let world = World::new(vec![Script {
        after: After::ReplacesOnResume,
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallResume).await;
    assert_clean(&report, Verdict::Pass);
    assert_eq!((world.count(Call::Stop), world.count(Call::Resume)), (1, 1));
    assert!(world.count(Call::StopStream) >= 1);
}

#[tokio::test(start_paused = true)]
async fn stall_resume_without_a_replacement_fails_and_still_resumes() {
    let world = World::new(vec![Script {
        after: After::Nothing,
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallResume).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!(world.count(Call::Resume), 1);
}

#[tokio::test(start_paused = true)]
async fn a_late_marker_fails_and_still_resumes() {
    let world = World::new(vec![Script {
        marker: secs(51),
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!(world.count(Call::Resume), 1);
}

#[tokio::test(start_paused = true)]
async fn idle_observes_silence_then_cancels() {
    let world = World::new(vec![stall()]);
    let (report, elapsed) = one(&world, Case::Idle).await;
    assert_clean(&report, Verdict::Pass);
    assert_eq!(world.count(Call::Stop), 0);
    let stops = world.times(Call::StopStream);
    let streams = world.times(Call::Stream);
    assert!(!stops.is_empty() && streams.len() == 1);
    assert!(stops[0] - streams[0] >= secs(65));
    assert!(elapsed <= secs(120));
}

#[tokio::test(start_paused = true)]
async fn no_signal_without_exactly_one_running_worker() {
    let stopped = WorkerProcess {
        stopped: true,
        ..WORKER
    };
    let second = WorkerProcess {
        pid: 4_243,
        ..WORKER
    };
    for (processes, cause) in [
        (vec![], Cause::IdentityMismatch),
        (vec![WORKER, second], Cause::IdentityMismatch),
        (vec![stopped], Cause::AlreadyStopped),
    ] {
        let world = World::new(vec![Script {
            processes,
            ..stall()
        }]);
        let (report, _) = one(&world, Case::StallExhaustion).await;
        assert_eq!(report.verdict, Verdict::Failed, "{report:?}");
        assert_eq!(report.cause, cause);
        assert_eq!((world.count(Call::Stop), world.count(Call::Resume)), (0, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn a_changed_start_time_gets_no_signal() {
    let world = World::new(vec![Script {
        restart_after_stop: true,
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_unresolved(&report, Cause::IdentityChanged);
    assert_eq!(world.count(Call::Resume), 0);
}

#[tokio::test(start_paused = true)]
async fn a_panic_before_the_signal_sends_none() {
    let world = World::new(vec![Script {
        panic_on_processes: true,
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_eq!(report.verdict, Verdict::Failed);
    assert_eq!(report.cause, Cause::WorkPanicked);
    assert_eq!((world.count(Call::Stop), world.count(Call::Resume)), (0, 0));
}

#[tokio::test(start_paused = true)]
async fn a_panic_during_sigstop_resumes_once_and_is_confirmed() {
    let world = World::new(vec![Script {
        panic_on_stop: true,
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!(report.cause, Cause::WorkPanicked);
    assert_eq!(world.count(Call::Resume), 1);
    assert!(!world.worker_stopped());
}

#[tokio::test(start_paused = true)]
async fn a_failed_stop_command_still_resumes() {
    let world = World::new(vec![Script {
        stop: Reply::Fails,
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!(report.cause, Cause::ActionFailed);
    assert_eq!(world.count(Call::Resume), 1);
}

#[tokio::test(start_paused = true)]
async fn a_blocked_stop_command_stays_unresolved_after_the_resume() {
    let world = World::new(vec![Script {
        stop: Reply::Never,
        ..stall()
    }]);
    let (report, elapsed) = one(&world, Case::StallExhaustion).await;
    assert_unresolved(&report, Cause::StopCommandPending);
    assert_eq!(world.count(Call::Resume), 1);
    assert!(elapsed <= secs(420));
}

#[tokio::test(start_paused = true)]
async fn an_unconfirmed_resume_is_reported_with_the_first_failure() {
    for (resume, failure) in [
        (Reply::Never, Cause::ResumeCommandPending),
        (Reply::Fails, Cause::ResumeFailed),
        (Reply::Ineffective, Cause::ResumeUnconfirmed),
    ] {
        let world = World::new(vec![Script {
            marker: secs(51),
            resume,
            ..stall()
        }]);
        let (report, elapsed) = one(&world, Case::StallExhaustion).await;
        assert_unresolved(&report, failure);
        assert!(
            matches!(report.cause, Cause::MarkerMissing | Cause::BadResult),
            "the original failure must survive cleanup: {report:?}"
        );
        assert_eq!(world.count(Call::Resume), 1);
        assert!(elapsed <= secs(420));
    }
}

#[tokio::test(start_paused = true)]
async fn a_blocked_service_shutdown_is_bounded_and_reported() {
    for (stream_hangs, probe_hangs, failure) in [
        (true, false, Cause::StreamShutdownTimeout),
        (false, true, Cause::ProbeShutdownTimeout),
    ] {
        let world = World::new(vec![Script {
            stream_shutdown_hangs: stream_hangs,
            probe_shutdown_hangs: probe_hangs,
            ..stall()
        }]);
        let (report, elapsed) = one(&world, Case::StallExhaustion).await;
        assert_unresolved(&report, failure);
        assert!(elapsed <= secs(420));
    }
}

#[tokio::test(start_paused = true)]
async fn dropping_the_owner_starts_one_resume() {
    let world = World::new(vec![stall()]);
    let task = tokio::spawn(run_case(Arc::clone(&world) as _, Case::StallExhaustion));
    sleep(secs(10)).await;
    assert!(
        world.worker_stopped(),
        "the case must have stopped the worker"
    );
    task.abort();
    assert!(task.await.is_err_and(|error| error.is_cancelled()));
    assert_eq!(world.count(Call::Resume), 1);
    sleep(secs(10)).await;
    assert!(!world.worker_stopped());
}

/// Temporary in A: its runner refuses both cases; B restores
/// `unobservable_cases_are_pending_before_any_action`.
#[tokio::test(start_paused = true)]
async fn reboot_and_cancellation_are_pending_before_any_action() {
    for case in [Case::Reboot, Case::Cancellation] {
        let world = World::new(vec![stall()]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Pending);
        assert_eq!(report.stage, Stage::Preflight);
        assert_eq!(report.cause, Cause::AttemptsUnobserved);
        assert!(lock(&world.state).calls.is_empty(), "no action is allowed");
    }
}

#[tokio::test(start_paused = true)]
async fn an_early_stream_end_fails_and_still_cleans_up() {
    let world = World::new(vec![Script {
        after: After::Ends(secs(5)),
        ..stall()
    }]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!(world.count(Call::Resume), 1);
}

#[tokio::test(start_paused = true)]
async fn no_first_projection_fails_before_any_signal() {
    let world = World::new(vec![Script {
        silent_start: true,
        ..stall()
    }]);
    let (report, elapsed) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!((world.count(Call::Stop), world.count(Call::Resume)), (0, 0));
    assert!(elapsed >= secs(30), "{elapsed:?}");
}

#[tokio::test(start_paused = true)]
async fn a_slow_cancel_after_observation_or_recovery_fails() {
    let resumed = Script {
        after: After::ReplacesOnResume,
        ..stall()
    };
    for (case, script) in [(Case::Idle, stall()), (Case::StallResume, resumed)] {
        let world = World::new(vec![Script {
            cancel_delay: ms(5_010),
            ..script
        }]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Failed);
    }
}

/// The work timer fired: the report says so and nothing else.
#[track_caller]
fn assert_work_timeout(report: &RunReport) {
    assert_eq!(report.verdict, Verdict::Failed, "{report:?}");
    assert_eq!(report.stage, Stage::Work, "{report:?}");
    assert_eq!(report.cause, Cause::WorkTimeout, "{report:?}");
}

#[track_caller]
fn assert_about(actual: Duration, expected: Duration) {
    assert!(
        actual >= expected && actual <= expected + ms(10),
        "{actual:?}, expected {expected:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn each_work_timer_fires_at_its_limit_and_the_owner_cleans_up() {
    for (case, script, limit) in [
        (Case::StallExhaustion, stall(), secs(140)),
        (Case::StallResume, stall(), secs(140)),
        (Case::Idle, stall(), secs(105)),
    ] {
        let world = World::new(vec![Script {
            work_gate_hangs: true,
            ..script
        }]);
        let start = Instant::now();
        let (report, _) = one(&world, case).await;
        assert_work_timeout(&report);
        assert_eq!(report.cleanup.state, CleanupState::Resolved, "{report:?}");
        let resumes = world.times(Call::Resume);
        assert_eq!(resumes.len(), world.count(Call::Stop), "{case:?}");
        assert!(!world.worker_stopped());
        let shutdowns = world.times(Call::ShutdownStream);
        assert_eq!(shutdowns.len(), 1, "{case:?}");
        let cleanup_began = resumes.first().unwrap_or(&shutdowns[0]);
        assert_about(*cleanup_began - start, limit);
    }
}

/// Work limit, then the worker is running again only near the end of the
/// reserved cleanup time (`inside`), or only after it (`!inside`).
#[tokio::test(start_paused = true)]
async fn cleanup_keeps_its_whole_reservation_after_the_work_timer() {
    let late_stall = |down| Script {
        work_gate_hangs: true,
        down,
        ..stall()
    };
    // 140 s work plus 280 s cleanup.
    for (case, script, inside, total) in [
        (
            Case::StallExhaustion,
            late_stall(secs(410)),
            true,
            secs(420),
        ),
        (
            Case::StallExhaustion,
            late_stall(secs(421)),
            false,
            secs(420),
        ),
    ] {
        let down = script.down;
        let world = World::new(vec![script]);
        let (report, elapsed) = one(&world, case).await;
        assert_work_timeout(&report);
        if inside {
            assert_eq!(report.cleanup.state, CleanupState::Resolved, "{report:?}");
            assert!(elapsed >= down, "{elapsed:?}");
        } else {
            assert_unresolved(&report, Cause::WorkerNotRunning);
            assert!(
                elapsed >= total,
                "the whole reservation is used: {elapsed:?}"
            );
        }
        assert!(elapsed <= total + ms(10), "{elapsed:?}");
    }
}

// ---------------------------------------------------------------------------
// Races at the stop, through the runner
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_rejected_stop_on_an_active_stream_fails_and_cleans_up() {
    let resumed = Script {
        after: After::ReplacesOnResume,
        ..stall()
    };
    for (case, script) in [(Case::Idle, stall()), (Case::StallResume, resumed)] {
        let world = World::new(vec![Script {
            on_stop: OnStop::Rejects,
            ..script
        }]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Failed);
        assert_eq!(world.count(Call::ShutdownStream), 1, "{case:?}");
    }
}

// ---------------------------------------------------------------------------
// Concurrent cleanup failures, the third run's reservation, first projection
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn every_concurrent_cleanup_failure_survives_with_the_first_one() {
    let stalled = Script {
        marker: secs(51),
        down: secs(10_000),
        stream_shutdown_hangs: true,
        probe_shutdown_hangs: true,
        ..stall()
    };
    for (case, script, failures, total) in std::iter::once((
        Case::StallExhaustion,
        stalled,
        &[
            Cause::StreamShutdownTimeout,
            Cause::ProbeShutdownTimeout,
            Cause::WorkerNotRunning,
        ][..],
        secs(420),
    )) {
        let world = World::new(vec![script]);
        let (report, elapsed) = one(&world, case).await;
        // A late stall marker may be reported as missing or as a bad result.
        assert!(
            matches!(report.cause, Cause::MarkerMissing | Cause::BadResult),
            "the original failure must survive cleanup: {report:?}"
        );
        for &failure in failures {
            assert_unresolved(&report, failure);
        }
        assert!(elapsed <= total + ms(10), "{elapsed:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_first_projection_is_due_within_thirty_seconds() {
    let after = |delay| Script {
        first_after: ms(delay),
        ..stall()
    };
    let world = World::new(vec![after(29_990)]);
    let (report, _) = one(&world, Case::StallExhaustion).await;
    assert_clean(&report, Verdict::Pass);

    for script in [
        after(30_010),
        Script {
            silent_start: true,
            ..stall()
        },
    ] {
        let world = World::new(vec![script]);
        let (report, elapsed) = one(&world, Case::StallExhaustion).await;
        assert_clean(&report, Verdict::Failed);
        assert_eq!(world.count(Call::Stop), 0);
        assert_about(elapsed, secs(30));
    }
}

/// Passing control: the fake's races, margins, outages and delays behave as
/// scripted, including an end exactly 5.000 s after the stop.
#[tokio::test(start_paused = true)]
async fn scripted_world_race_controls() {
    for (on_stop, accepted, end) in [
        (OnStop::Cancels, true, Some(End::Cancelled)),
        (OnStop::Rejects, false, None),
    ] {
        let world = World::new(vec![Script {
            on_stop,
            cancel_delay: secs(5),
            ..stall()
        }]);
        let mut stream = world.start_stream();
        sleep(ms(1_200)).await;
        let stopped = Instant::now();
        assert_eq!(world.stop_stream(), accepted);
        match end {
            Some(end) => {
                assert_eq!((&mut stream.end).await, Ok(end));
                if accepted && matches!(on_stop, OnStop::Cancels) {
                    assert_eq!(stopped.elapsed(), secs(5));
                }
            }
            None => assert!(stream.end.try_recv().is_err()),
        }
        let events = std::iter::from_fn(|| stream.events.try_recv().ok()).count();
        let expected = 1;
        assert_eq!(events, expected);
    }
}

// ---------------------------------------------------------------------------
// Signal safety (rows 11 to 15)
// ---------------------------------------------------------------------------

/// Passing control: the fake delays, replaces and ignores signals, hides and
/// ends a suspension, and fails matching exactly as scripted.
#[tokio::test(start_paused = true)]
async fn signal_safety_control() {
    let world_with = |script: Script| {
        let world = World::new(vec![script]);
        let _stream = world.start_stream();
        world
    };
    let late = world_with(Script {
        stop_lands_after: secs(3),
        ..stall()
    });
    let start = Instant::now();
    let pending = late.start_signal(WORKER, Signal::Stop);
    sleep(ms(2_999)).await;
    assert!(!late.worker_stopped());
    assert_eq!(pending.await, Ok(true));
    assert_eq!(start.elapsed(), secs(3));
    assert!(late.worker_stopped());
    assert_eq!(
        lock(&late.state).delivered,
        [(WORKER.start_time, Signal::Stop)]
    );

    // Dropping the receiver withdraws a stop that has not landed.
    let abandoned = world_with(Script {
        stop_lands_after: secs(3),
        ..stall()
    });
    let pending = abandoned.start_signal(WORKER, Signal::Stop);
    sleep(ms(2_999)).await;
    drop(pending);
    sleep(secs(10)).await;
    assert!(!abandoned.worker_stopped());
    assert!(lock(&abandoned.state).delivered.is_empty());

    // A retained stop lands after an earlier resume: one resume was sent, yet
    // the worker ends stopped.
    let retained = world_with(Script {
        stop_lands_after: secs(3),
        ..stall()
    });
    let pending = retained.start_signal(WORKER, Signal::Stop);
    sleep(secs(1)).await;
    assert_eq!(
        retained.start_signal(WORKER, Signal::Continue).await,
        Ok(true)
    );
    assert_eq!(pending.await, Ok(true));
    assert_eq!(retained.count(Call::Resume), 1);
    assert!(retained.worker_stopped());

    // The instance is checked again where the delayed stop lands.
    let swapped = world_with(Script {
        stop_lands_after: secs(3),
        ..stall()
    });
    let pending = swapped.start_signal(WORKER, Signal::Stop);
    sleep(secs(1)).await;
    replace_process(&swapped.state, &[WORKER]);
    assert_eq!(pending.await, Ok(false));
    assert!(!swapped.worker_stopped());
    assert!(lock(&swapped.state).delivered.is_empty());

    let lagging = world_with(Script {
        seen_stopped_after: ms(1_900),
        ..stall()
    });
    assert_eq!(lagging.start_signal(WORKER, Signal::Stop).await, Ok(true));
    replace_process(&lagging.state, &[WORKER]);
    sleep(secs(2)).await;
    assert!(!lagging.worker_stopped());

    for signal in [Signal::Stop, Signal::Continue] {
        let world = world_with(Script {
            replaced_before: Some(signal),
            ..stall()
        });
        assert_eq!(world.start_signal(WORKER, signal).await, Ok(false));
        assert!(lock(&world.state).delivered.is_empty());
        assert_eq!(
            world.worker_processes(),
            vec![WorkerProcess {
                start_time: WORKER.start_time + 1,
                ..WORKER
            }]
        );
    }

    let ignored = world_with(Script {
        stop: Reply::Ineffective,
        ..stall()
    });
    assert_eq!(ignored.start_signal(WORKER, Signal::Stop).await, Ok(true));
    assert!(!ignored.worker_stopped());
    assert_eq!(
        lock(&ignored.state).delivered,
        [(WORKER.start_time, Signal::Stop)]
    );

    let slow = world_with(Script {
        seen_stopped_after: ms(1_900),
        ..stall()
    });
    assert_eq!(slow.start_signal(WORKER, Signal::Stop).await, Ok(true));
    sleep(ms(1_899)).await;
    assert!(!slow.worker_stopped());
    sleep(ms(2)).await;
    assert!(slow.worker_stopped());

    let revived = world_with(Script {
        revive_after: Some(secs(20)),
        ..stall()
    });
    assert_eq!(revived.start_signal(WORKER, Signal::Stop).await, Ok(true));
    assert!(revived.worker_stopped());
    sleep(secs(21)).await;
    assert!(!revived.worker_stopped());

    for (every, second) in [(false, false), (true, true)] {
        let world = world_with(Script {
            identity_panic: Some((secs(5), every)),
            binds_signals: false,
            ..stall()
        });
        assert!(!world.binds_signals());
        assert_eq!(world.start_signal(WORKER, Signal::Stop).await, Ok(true));
        let matching =
            || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.worker_processes()));
        assert!(matching().is_ok());
        sleep(secs(5)).await;
        assert!(matching().is_err());
        assert_eq!(matching().is_err(), second);
    }
}

/// The work gate holds the work, so matching fails only once the work timer has
/// fired and cleanup runs.
fn panicking_cleanup(every: bool) -> Script {
    Script {
        work_gate_hangs: true,
        identity_panic: Some((secs(139), every)),
        ..stall()
    }
}

#[tokio::test(start_paused = true)]
async fn a_panic_in_the_cleanup_identity_check_keeps_the_resume_duty() {
    for (every, resumes) in [(false, 1), (true, 0)] {
        let world = World::new(vec![panicking_cleanup(every)]);
        let (report, elapsed) = one(&world, Case::StallExhaustion).await;
        assert_work_timeout(&report);
        assert_eq!(report.cleanup.state, CleanupState::Unresolved, "{report:?}");
        assert_eq!(world.count(Call::Resume), resumes, "every: {every}");
        assert_eq!(world.worker_stopped(), every);
        assert_eq!(world.count(Call::ShutdownStream), 1);
        assert!(elapsed <= secs(420));
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_stop_settles_before_the_one_resume() {
    for lands in [secs(3), secs(100)] {
        let world = World::new(vec![Script {
            stop_lands_after: lands,
            ..stall()
        }]);
        let (report, elapsed) = one(&world, Case::StallExhaustion).await;
        assert_ne!(report.verdict, Verdict::Pass, "{report:?}");
        assert_eq!(world.count(Call::Resume), 1);
        let after = world.times(Call::Resume)[0] - world.times(Call::Stop)[0];
        assert!(after >= lands, "resumed before the stop landed: {after:?}");
        assert!(!world.worker_stopped());
        assert!(elapsed <= secs(420));
        assert_eq!(
            lock(&world.state).delivered,
            [
                (WORKER.start_time, Signal::Stop),
                (WORKER.start_time, Signal::Continue),
            ]
        );
        sleep(secs(1_000)).await;
        assert!(!world.worker_stopped());
    }

    // A stop still pending when cleanup ends is abandoned and never lands.
    let world = World::new(vec![Script {
        stop_lands_after: secs(1_000),
        ..stall()
    }]);
    let (report, elapsed) = one(&world, Case::StallExhaustion).await;
    assert_unresolved(&report, Cause::StopCommandPending);
    assert_eq!(world.count(Call::Resume), 1);
    assert!(elapsed <= secs(420));
    sleep(secs(1_000)).await;
    assert!(!world.worker_stopped());
    assert_eq!(
        lock(&world.state).delivered,
        [(WORKER.start_time, Signal::Continue)]
    );

    // A stop that never returns: the resume goes out 30 s before cleanup ends,
    // and the stream is shut down without waiting for it.
    let world = World::new(vec![Script {
        stop: Reply::Never,
        ..stall()
    }]);
    let start = Instant::now();
    let (report, elapsed) = one(&world, Case::StallExhaustion).await;
    assert_unresolved(&report, Cause::StopCommandPending);
    assert_eq!(world.count(Call::Resume), 1);
    let resumed = world.times(Call::Resume)[0];
    assert!(resumed - start >= secs(250), "{:?}", resumed - start);
    assert!(resumed - start <= secs(390), "{:?}", resumed - start);
    assert!(world.times(Call::ShutdownStream)[0] < resumed);
    assert!(elapsed <= secs(420));
    sleep(secs(1_000)).await;
    assert!(!world.worker_stopped());
}

#[tokio::test(start_paused = true)]
async fn dropping_the_owner_with_a_pending_stop_resumes_at_most_once() {
    // Dropped within the command limit, and after it while still pending.
    for dropped in [secs(1), ms(2_500)] {
        let world = World::new(vec![Script {
            stop_lands_after: secs(3),
            ..stall()
        }]);
        let task = tokio::spawn(run_case(Arc::clone(&world) as _, Case::StallExhaustion));
        sleep(dropped).await;
        assert_eq!(world.count(Call::Stop), 1, "the stop must be pending");
        assert!(lock(&world.state).delivered.is_empty());
        task.abort();
        assert!(task.await.is_err_and(|error| error.is_cancelled()));
        sleep(secs(10)).await;
        assert!(world.count(Call::Resume) <= 1);
        // The late stop must not leave the worker stopped.
        assert!(!world.worker_stopped(), "dropped at {dropped:?}");
        assert!(
            lock(&world.state)
                .delivered
                .iter()
                .all(|&(_, signal)| signal != Signal::Stop),
            "dropped at {dropped:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_replaced_process_gets_no_signal() {
    for replaced in [Signal::Stop, Signal::Continue] {
        let world = World::new(vec![Script {
            replaced_before: Some(replaced),
            ..stall()
        }]);
        let (report, _) = one(&world, Case::StallExhaustion).await;
        assert_eq!(report.verdict, Verdict::Failed, "{report:?}");
        assert_eq!(report.cleanup.state, CleanupState::Unresolved, "{report:?}");
        let replacement = WORKER.start_time + 1;
        assert!(
            lock(&world.state)
                .delivered
                .iter()
                .all(|&(instance, _)| instance != replacement),
            "{replaced:?}"
        );
        assert!(!world.worker_stopped());
        assert!(world.count(Call::Resume) <= 1);
    }

    // Replaced while the stop is pending: it reaches nobody.
    let world = World::new(vec![Script {
        stop_lands_after: secs(3),
        ..stall()
    }]);
    let task = tokio::spawn(run_case(Arc::clone(&world) as _, Case::StallExhaustion));
    sleep(secs(1)).await;
    assert_eq!(world.count(Call::Stop), 1, "the stop must be pending");
    replace_process(&world.state, &[WORKER]);
    let reports = task.await;
    assert!(
        reports.as_ref().is_ok_and(|reports| matches!(
            reports.as_slice(),
            [report] if report.verdict != Verdict::Pass
                && report.cleanup.state == CleanupState::Unresolved
        )),
        "{reports:?}"
    );
    sleep(secs(10)).await;
    assert!(!world.worker_stopped());
    let replacement = WORKER.start_time + 1;
    assert!(
        lock(&world.state)
            .delivered
            .iter()
            .all(|&(instance, signal)| instance != replacement && signal != Signal::Stop)
    );
}

#[tokio::test(start_paused = true)]
async fn a_stop_without_a_seen_suspension_never_passes() {
    for (script, verdict) in [
        (
            Script {
                stop: Reply::Ineffective,
                ..stall()
            },
            Verdict::Failed,
        ),
        (
            Script {
                revive_after: Some(secs(20)),
                ..stall()
            },
            Verdict::Failed,
        ),
        (
            Script {
                seen_stopped_after: ms(1_900),
                ..stall()
            },
            Verdict::Pass,
        ),
        (
            Script {
                seen_stopped_after: ms(2_100),
                ..stall()
            },
            Verdict::Failed,
        ),
    ] {
        let world = World::new(vec![script]);
        let (report, _) = one(&world, Case::StallExhaustion).await;
        assert_eq!(report.verdict, verdict, "{report:?}");
        assert_eq!(world.count(Call::Resume), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn unbound_signals_are_pending_before_any_action() {
    let unbound = Script {
        binds_signals: false,
        ..stall()
    };
    for case in [Case::StallExhaustion, Case::StallResume] {
        let world = World::new(vec![unbound.clone()]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Pending);
        assert_eq!(report.stage, Stage::Preflight);
        assert_eq!(report.cause, Cause::SignalsUnbound);
        assert!(lock(&world.state).calls.is_empty(), "no action is allowed");
    }
    let world = World::new(vec![unbound]);
    let (report, _) = one(&world, Case::Idle).await;
    assert_clean(&report, Verdict::Pass);
}

#[test]
fn the_live_adapter_cannot_bind_signals() {
    assert!(!live_binds_signals());
}

// ---------------------------------------------------------------------------
// Live entry guard (row 17). No test calls a named live function.
// ---------------------------------------------------------------------------

const GUARDED: [(Case, &str, &str); 4] = [
    (Case::StallExhaustion, "stall_exhaustion", "signals_unbound"),
    (Case::StallResume, "stall_resume", "signals_unbound"),
    (Case::Reboot, "reboot", "attempts_unobserved"),
    (Case::Cancellation, "cancellation", "attempts_unobserved"),
];

/// A synthetic body that only counts its calls.
fn counting(count: &Arc<Mutex<u32>>) -> impl FnOnce() -> std::future::Ready<()> + Send + 'static {
    let count = Arc::clone(count);
    move || {
        *count
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        std::future::ready(())
    }
}

fn calls(count: &Mutex<u32>) -> u32 {
    *count
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[tokio::test]
async fn refused_live_entries_never_reach_their_body() {
    let count = Arc::new(Mutex::new(0));
    for (case, name, cause) in GUARDED {
        let live = Capabilities {
            observes_attempts: live_observes_attempts(),
            binds_signals: live_binds_signals(),
        };
        let report = enter_live(case, live, counting(&count))
            .await
            .err()
            .unwrap_or_else(|| panic!("{name} must be refused"));
        assert_eq!((report.case, report.run), (case, 1));
        assert_clean(&report, Verdict::Pending);
        assert_eq!(report.stage, Stage::Preflight);
        assert_eq!(
            serde_json::to_value(report.cause).ok(),
            Some(serde_json::Value::from(cause))
        );

        let failure = tokio::spawn(live_entry(case, counting(&count)))
            .await
            .err()
            .filter(tokio::task::JoinError::is_panic)
            .unwrap_or_else(|| panic!("{name} must fail the test"))
            .into_panic();
        let message = failure
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| failure.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        for token in [name, "preflight", cause] {
            assert!(message.contains(token), "{message}");
        }
    }
    assert_eq!(calls(&count), 0);

    // Controls: each missing capability is the only reason for a refusal.
    let idle = Capabilities {
        observes_attempts: live_observes_attempts(),
        binds_signals: live_binds_signals(),
    };
    assert!(enter_live(Case::Idle, idle, counting(&count)).await.is_ok());
    live_entry(Case::Idle, counting(&count)).await;
    assert_eq!(calls(&count), 2);
    for (case, _, cause) in GUARDED {
        let given = Capabilities {
            observes_attempts: cause == "attempts_unobserved",
            binds_signals: cause == "signals_unbound",
        };
        assert!(enter_live(case, given, counting(&count)).await.is_ok());
    }
    assert_eq!(calls(&count), 6);
}

/// Checks that the named live test in `source` keeps its attributes and that
/// its only statement is the guard call with its case and a named body.
fn only_calls_the_guard(source: &str, name: &str, case: &str) -> Result<(), &'static str> {
    let header = format!(
        "#[tokio::test]\n#[ignore = \"requires the allowlisted disposable Talos fixture\"]\nasync fn {name}() {{\n"
    );
    let body = source
        .split_once(&header)
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body.split_whitespace().collect::<String>())
        .ok_or("must keep its name and attributes")?;
    let arguments = body
        .strip_prefix("live_entry(")
        .and_then(|rest| rest.strip_suffix(").await;"))
        .ok_or("must only call the guard")?;
    let (first, second) = arguments
        .trim_end_matches(',')
        .split_once(',')
        .ok_or("must pass its case and body")?;
    if first != format!("Case::{case}") && first != format!("ownership::Case::{case}") {
        return Err("must pass its own case");
    }
    let named = !second.is_empty()
        && second
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':');
    named
        .then_some(())
        .ok_or("must name its body without running anything")
}

#[test]
fn every_live_entry_only_calls_the_guard() {
    // The check itself, on synthetic sources.
    let wrapper = |body: &str| {
        format!(
            "#[tokio::test]\n#[ignore = \"requires the allowlisted disposable Talos fixture\"]\nasync fn synthetic() {{\n    {body}\n}}\n"
        )
    };
    let check = |body: &str| only_calls_the_guard(&wrapper(body), "synthetic", "Idle").is_ok();
    assert!(check("live_entry(Case::Idle, idle_body).await;"));
    assert!(check(
        "live_entry(\n        ownership::Case::Idle,\n        live::idle,\n    )\n    .await;"
    ));
    for bad in [
        "let fixture = fixture();\n    live_entry(Case::Idle, idle_body).await;",
        "live_entry(Case::Idle, idle_body).await;\n    after();",
        "live_entry(Case::Reboot, idle_body).await;",
        "live_entry(Case::Idle, || idle_body(fixture())).await;",
        "live_entry(Case::Idle, prepare()).await;",
        "idle_body().await;",
    ] {
        assert!(!check(bad), "{bad}");
    }

    let source = include_str!("../talos_fixture.rs");
    for (name, case) in [
        (
            "live_stall_exhausts_while_the_worker_is_suspended",
            "StallExhaustion",
        ),
        ("live_stall_recovers_when_the_worker_resumes", "StallResume"),
        ("live_idle_stream_stays_current", "Idle"),
        (
            "live_reboot_asserts_outcome_against_measured_outage",
            "Reboot",
        ),
        (
            "live_cancellation_during_reconnect_ends_promptly",
            "Cancellation",
        ),
    ] {
        let result = only_calls_the_guard(source, name, case);
        assert_eq!(result, Ok(()), "{name}");
    }
}

// ---------------------------------------------------------------------------
// Receipt order at the resume (row 18)
// ---------------------------------------------------------------------------

fn successor() -> TalosProbeEventDto {
    data(1, 2, true, "running")
}

/// Passing control: the fake queues before, during and after CONT as scripted.
/// The order it proves holds only on the current-thread runtime, where every
/// send here is synchronous and no other thread can add to the queue.
#[tokio::test(start_paused = true)]
async fn receipt_order_control() {
    assert_eq!(
        tokio::runtime::Handle::current().runtime_flavor(),
        tokio::runtime::RuntimeFlavor::CurrentThread
    );
    for queued in [
        BeforeResume::Successor,
        BeforeResume::SuccessorAtCheck,
        BeforeResume::StreamEnd,
    ] {
        let world = World::new(vec![Script {
            before_resume: Some(queued),
            after: After::Nothing,
            ..stall()
        }]);
        let mut stream = world.start_stream();
        assert!(stream.events.recv().await.is_some());
        assert_eq!(world.start_signal(WORKER, Signal::Stop).await, Ok(true));
        let marker = stream.events.recv().await;
        assert_eq!(
            marker.map(|event| event.state),
            Some(TalosProbeState::Stale)
        );
        match queued {
            BeforeResume::Successor => {
                assert_eq!(stream.events.try_recv().ok(), Some(successor()));
                assert!(stream.end.try_recv().is_err());
            }
            BeforeResume::SuccessorAtCheck => {
                assert!(stream.events.try_recv().is_err());
                let _ = world.worker_processes();
                assert_eq!(stream.events.try_recv().ok(), Some(successor()));
                let _ = world.worker_processes();
                assert!(stream.events.try_recv().is_err(), "queued once");
            }
            BeforeResume::StreamEnd => {
                assert!(stream.events.try_recv().is_err());
                assert_eq!(stream.end.try_recv(), Ok(End::Clean));
            }
        }
    }

    for delay in [Duration::ZERO, ms(19_990)] {
        let world = World::new(vec![Script {
            successor_after_resume: Some(delay),
            after: After::Nothing,
            ..stall()
        }]);
        let mut stream = world.start_stream();
        assert!(stream.events.recv().await.is_some());
        assert_eq!(world.start_signal(WORKER, Signal::Stop).await, Ok(true));
        assert!(stream.events.recv().await.is_some());
        assert!(stream.events.try_recv().is_err(), "nothing before CONT");
        let resumed = Instant::now();
        let command = world.start_signal(WORKER, Signal::Continue);
        assert_eq!(
            lock(&world.state).delivered.last(),
            Some(&(WORKER.start_time, Signal::Continue))
        );
        if delay.is_zero() {
            assert_eq!(stream.events.try_recv().ok(), Some(successor()));
        } else {
            assert!(stream.events.try_recv().is_err());
            assert_eq!(stream.events.recv().await, Some(successor()));
        }
        assert_eq!(resumed.elapsed(), delay);
        assert_eq!(command.await, Ok(true));
    }

    let world = World::new(vec![Script {
        current_after_stop: Some(ms(100)),
        seen_stopped_after: ms(1_900),
        marker: ms(45_100),
        ..stall()
    }]);
    let mut stream = world.start_stream();
    assert!(stream.events.recv().await.is_some());
    let stopped = Instant::now();
    assert_eq!(world.start_signal(WORKER, Signal::Stop).await, Ok(true));
    let current = stream.events.recv().await;
    assert_eq!(current.map(|event| event.sequence), Some("1".to_owned()));
    assert_eq!(stopped.elapsed(), ms(100));
    assert!(!world.worker_stopped());
    assert_eq!(stream.events.recv().await, Some(stale(1, 1)));
    assert_eq!(stopped.elapsed(), ms(45_100));
    assert!(world.worker_stopped());
}

#[tokio::test(start_paused = true)]
async fn a_replacement_queued_before_the_resume_never_counts() {
    let mut seen = Vec::new();
    let mut required = Vec::new();
    for (label, queued, after) in [
        ("behind the marker", BeforeResume::Successor, None),
        ("during the check", BeforeResume::SuccessorAtCheck, None),
        ("stream end", BeforeResume::StreamEnd, Some(Duration::ZERO)),
        (
            "good snapshot later",
            BeforeResume::Successor,
            Some(Duration::ZERO),
        ),
    ] {
        let world = World::new(vec![Script {
            before_resume: Some(queued),
            successor_after_resume: after,
            after: After::Nothing,
            ..stall()
        }]);
        let (report, _) = one(&world, Case::StallResume).await;
        let resumes = lock(&world.state)
            .delivered
            .iter()
            .filter(|&&(_, signal)| signal == Signal::Continue)
            .count();
        seen.push((
            label,
            report.verdict,
            report.cause,
            report.cleanup.state,
            resumes,
            world.worker_stopped(),
        ));
        required.push((
            label,
            Verdict::Failed,
            Cause::BadResult,
            CleanupState::Resolved,
            1,
            false,
        ));
    }
    assert_eq!(seen, required);
}

#[tokio::test(start_paused = true)]
async fn a_replacement_after_the_resume_counts() {
    for (delay, verdict) in [
        (Duration::ZERO, Verdict::Pass),
        (ms(19_990), Verdict::Pass),
        (ms(20_010), Verdict::Failed),
    ] {
        let world = World::new(vec![Script {
            successor_after_resume: Some(delay),
            after: After::Nothing,
            ..stall()
        }]);
        let (report, _) = one(&world, Case::StallResume).await;
        assert_clean(&report, verdict);
        assert_eq!(world.count(Call::Resume), 1, "{delay:?}");
        assert!(!world.worker_stopped());
    }
}

#[tokio::test(start_paused = true)]
async fn receipt_time_does_not_wait_for_the_runner() {
    let mut seen = Vec::new();
    let mut measured = Vec::new();
    for silence in [45_000, 45_050] {
        let world = World::new(vec![Script {
            current_after_stop: Some(ms(100)),
            seen_stopped_after: ms(1_900),
            marker: ms(100 + silence),
            ..stall()
        }]);
        let (report, _) = one(&world, Case::StallExhaustion).await;
        assert_eq!(report.cleanup.state, CleanupState::Resolved, "{report:?}");
        let marker = report.millis.get("marker").copied().unwrap_or_default();
        measured.push(marker);
        seen.push((report.verdict, marker.abs_diff(silence) <= 10));
    }
    assert_eq!(
        seen,
        [(Verdict::Pass, true), (Verdict::Review, true)],
        "marker times: {measured:?}"
    );
}
