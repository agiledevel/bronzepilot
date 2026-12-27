//! Locked contract for the offline half of #40 (TP03, TP12). Only the contract
//! author edits this file. All input is synthetic: scripted events, scripted
//! actions and paused Tokio time. Nothing here starts a process or a socket.

use std::{
    ffi::OsString,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use bronzepilot::contracts::{TalosProbeEventDto, TalosProbeState};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, oneshot},
    time::{Instant, sleep, sleep_until},
};

use super::{
    enter_live,
    evidence::{
        Attempt, Cancellation, End, Ended, Expected, MAX_EVENTS, Received, Span, Timeline, Verdict,
        expected_reboot, judge_cancellation, judge_exhaustion, judge_idle, judge_reboot,
        judge_resume,
    },
    live_binds_signals, live_entry, live_observes_attempts,
    ownership::{
        Capabilities, Case, CaseWorld, Cause, Cleanup, CleanupState, MAX_REPORT_BYTES, Observed,
        Probe, REPORT_PREFIX, RebootChild, RunReport, Signal, Stage, StreamHandle, WorkerProcess,
        report_exit, report_line, watch_exit,
    },
    reboot_command, run_case, run_case_from,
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
// Reboot expectation: independent input only
// ---------------------------------------------------------------------------

fn span(from: u64, to: u64) -> Span {
    Span {
        from: ms(from),
        to: ms(to),
    }
}

fn exact(time: u64) -> Span {
    span(time, time)
}

fn attempt(start: u64, failed: Option<u64>) -> Attempt {
    Attempt {
        started: exact(start),
        deadline: Some(exact(start + 15_000)),
        failed: failed.map(exact),
    }
}

/// Three attempts; only the third is still open.
fn log(third: u64) -> [Attempt; 3] {
    [
        attempt(200, Some(400)),
        attempt(800, Some(1_000)),
        attempt(third, None),
    ]
}

fn expect(outage: Span, attempts: &[Attempt]) -> Expected {
    expected_reboot(&[outage], Some(attempts))
}

#[test]
fn reboot_expectation_follows_the_attempt_log_for_one_outage() {
    let outage = span(29_000, 30_000);
    assert_eq!(expect(outage, &log(1_500)), Expected::Exhaustion);
    assert_eq!(expect(outage, &log(31_500)), Expected::Recovery);
    let fast = [
        attempt(200, Some(400)),
        attempt(800, Some(1_000)),
        attempt(1_500, Some(1_700)),
    ];
    assert_eq!(expect(outage, &fast), Expected::Exhaustion);
    assert_eq!(expect(span(10_000, 11_000), &fast), Expected::Unclear);
}

#[test]
fn reboot_expectation_margins_are_five_seconds() {
    // Open third attempt with deadline 46.5 s.
    let open = log(31_500);
    assert_eq!(expect(span(40_000, 41_500), &open), Expected::Recovery);
    assert_eq!(expect(span(40_000, 41_501), &open), Expected::Unclear);
    // Single attempt that failed early at 20 s.
    let early = [attempt(10_000, Some(20_000))];
    assert_eq!(expect(span(14_000, 15_000), &early), Expected::Recovery);
    assert_eq!(expect(span(14_000, 15_001), &early), Expected::Unclear);
    // Exhaustion after the third deadline at 16.5 s.
    let spent = log(1_500);
    assert_eq!(expect(span(21_500, 22_000), &spent), Expected::Exhaustion);
    assert_eq!(expect(span(21_499, 22_000), &spent), Expected::Unclear);
}

#[test]
fn reboot_expectation_widens_with_late_delivery() {
    let late = [Attempt {
        started: span(31_000, 40_000),
        deadline: Some(span(46_000, 55_000)),
        failed: None,
    }];
    assert_eq!(expect(span(40_000, 41_000), &late), Expected::Recovery);
    assert_eq!(expect(span(40_000, 41_001), &late), Expected::Unclear);
    let mut spent = log(1_500);
    spent[2] = Attempt {
        started: span(1_000, 9_000),
        deadline: Some(span(16_000, 24_000)),
        failed: None,
    };
    assert_eq!(expect(span(29_000, 30_000), &spent), Expected::Exhaustion);
    assert_eq!(expect(span(28_999, 30_000), &spent), Expected::Unclear);
}

#[test]
fn reboot_expectation_without_support_is_not_a_result() {
    let outage = span(29_000, 30_000);
    let spent = log(1_500);
    assert_eq!(expect(outage, &spent[..2]), Expected::Unclear);
    assert_eq!(expected_reboot(&[], Some(&spent)), Expected::Unclear);
    assert_eq!(
        expected_reboot(&[outage, span(60_000, 61_000)], Some(&spent)),
        Expected::Unclear
    );
    assert_eq!(expected_reboot(&[outage], None), Expected::Pending);
    let mut unknown = spent;
    unknown[2].deadline = None;
    assert_eq!(expect(outage, &unknown), Expected::Pending);
}

#[test]
fn reboot_expectation_rejects_bad_observations() {
    let outage = span(29_000, 30_000);
    let spent = log(1_500);
    assert_eq!(
        expect(span(30_000, 29_000), &spent),
        Expected::BadObservation
    );
    for bad in [
        Attempt {
            started: span(1_600, 1_500),
            ..spent[2]
        },
        Attempt {
            deadline: Some(exact(16_499)),
            ..spent[2]
        },
        Attempt {
            deadline: Some(exact(16_501)),
            ..spent[2]
        },
    ] {
        let attempts = [spent[0], spent[1], bad];
        assert_eq!(expect(outage, &attempts), Expected::BadObservation);
    }
    let four = [spent[0], spent[1], spent[2], attempt(2_000, None)];
    assert_eq!(expect(outage, &four), Expected::BadObservation);
}

// ---------------------------------------------------------------------------
// Reboot result
// ---------------------------------------------------------------------------

fn reboot_events() -> Vec<Received> {
    vec![
        at(0, data(0, 1, true, "running")),
        at(500, data(1, 1, false, "rebooting")),
        at(1_000, stale(1, 1)),
    ]
}

fn reboot_verdict(events: &[Received], end: Option<&Ended>, expected: Expected) -> Verdict {
    judge_reboot(timeline(events, end), expected)
}

#[test]
fn reboot_result_must_match_the_expectation_and_swapping_it_fails() {
    let mut recovered = reboot_events();
    recovered.push(at(33_000, data(2, 2, true, "booting")));
    let exhausted = reboot_events();
    let end = unavailable(41_000);
    for (expected, recovery, exhaustion) in [
        (Expected::Recovery, Verdict::Pass, Verdict::Failed),
        (Expected::Exhaustion, Verdict::Failed, Verdict::Pass),
        (Expected::Unclear, Verdict::Unclear, Verdict::Unclear),
        (Expected::Pending, Verdict::Pending, Verdict::Pending),
        (Expected::BadObservation, Verdict::Failed, Verdict::Failed),
    ] {
        assert_eq!(reboot_verdict(&recovered, None, expected), recovery);
        assert_eq!(reboot_verdict(&exhausted, Some(&end), expected), exhaustion);
    }
    assert_eq!(
        reboot_verdict(&recovered, Some(&end), Expected::Exhaustion),
        Verdict::Failed
    );
}

#[test]
fn reboot_result_checks_identity_code_and_the_waiting_limit() {
    let recovery = |replacement: TalosProbeEventDto, time: u64| {
        let mut events = reboot_events();
        events.push(at(time, replacement));
        reboot_verdict(&events, None, Expected::Recovery)
    };
    let good = data(2, 2, true, "booting");
    assert_eq!(recovery(good.clone(), 53_000), Verdict::Pass);
    assert_eq!(recovery(good.clone(), 53_001), Verdict::Failed);
    let mut foreign = good;
    foreign.session_id = "talos-session-2".to_owned();
    for wrong in [
        foreign,
        data(2, 1, true, "booting"),
        data(3, 2, true, "booting"),
        data(2, 2, false, "booting"),
    ] {
        assert_eq!(
            recovery(wrong.clone(), 33_000),
            Verdict::Failed,
            "{wrong:?}"
        );
    }
    let events = reboot_events();
    for end in [
        ended(41_000, End::Clean),
        ended(41_000, End::Failed("TALOS_UNAUTHORIZED".to_owned())),
        unavailable(53_001),
    ] {
        assert_eq!(
            reboot_verdict(&events, Some(&end), Expected::Exhaustion),
            Verdict::Failed,
            "{end:?}"
        );
    }
}

#[test]
fn reboot_result_keeps_the_interruption_shape() {
    let end = unavailable(41_000);
    let judge = |events: &[Received]| reboot_verdict(events, Some(&end), Expected::Exhaustion);
    let good = reboot_events();
    assert_eq!(judge(&good), Verdict::Pass, "valid control");
    let one_event = [good[0].clone(), at(1_000, stale(0, 1))];
    let unchanged = [
        good[0].clone(),
        at(500, data(1, 1, false, "running")),
        good[2].clone(),
    ];
    let wrong_sequence = [good[0].clone(), good[1].clone(), at(1_000, stale(2, 1))];
    let wrong_generation = [good[0].clone(), good[1].clone(), at(1_000, stale(1, 2))];
    let mut snapshot_marker = good.clone();
    snapshot_marker[2].event.snapshot = true;
    for events in [
        &one_event[..],
        &unchanged,
        &wrong_sequence,
        &wrong_generation,
        &snapshot_marker,
        &good[..2],
    ] {
        assert_eq!(judge(events), Verdict::Failed, "{events:?}");
    }
}

// ---------------------------------------------------------------------------
// Cancellation rules
// ---------------------------------------------------------------------------

const ENTERED: Cancellation = Cancellation {
    entered: Some(Duration::from_millis(2_000)),
    left: None,
    stop_called: Duration::from_millis(3_000),
    reboot_running_at_stop: true,
};

fn cancellation(events: &[Received], end: Ended, observed: Cancellation) -> Verdict {
    judge_cancellation(timeline(events, Some(&end)), observed)
}

#[test]
fn cancellation_needs_entry_an_explicit_cancel_and_five_seconds() {
    let events = reboot_events();
    let cancelled = || ended(8_000, End::Cancelled);
    assert_eq!(cancellation(&events, cancelled(), ENTERED), Verdict::Pass);
    assert_eq!(
        cancellation(&events, ended(8_001, End::Cancelled), ENTERED),
        Verdict::Failed
    );
    let marker_only = Cancellation {
        entered: None,
        ..ENTERED
    };
    assert_eq!(
        cancellation(&events, cancelled(), marker_only),
        Verdict::Pending
    );
    assert_eq!(
        cancellation(&events, ended(4_000, End::Clean), ENTERED),
        Verdict::Pending
    );
    let early_stop = Cancellation {
        stop_called: ms(1_999),
        ..ENTERED
    };
    assert_eq!(
        cancellation(&events, ended(4_000, End::Cancelled), early_stop),
        Verdict::Failed
    );
    for end in [
        ended(4_000, End::StreamComplete),
        ended(4_000, End::Failed("TALOS_UNAVAILABLE".to_owned())),
    ] {
        assert_eq!(cancellation(&events, end, ENTERED), Verdict::Failed);
    }
}

#[test]
fn cancellation_rejects_late_stops_and_crossed_projections() {
    let events = reboot_events();
    let cancelled = || ended(4_000, End::Cancelled);
    for observed in [
        Cancellation {
            left: Some(ms(2_500)),
            ..ENTERED
        },
        Cancellation {
            reboot_running_at_stop: false,
            ..ENTERED
        },
    ] {
        assert_ne!(
            cancellation(&events, cancelled(), observed),
            Verdict::Pass,
            "{observed:?}"
        );
    }
    let mut crossed = events.clone();
    crossed.push(at(3_500, data(2, 2, true, "booting")));
    assert_eq!(
        cancellation(&crossed, cancelled(), ENTERED),
        Verdict::Unclear
    );
    let mut current = events;
    current.push(at(2_500, data(2, 1, false, "booting")));
    assert_ne!(cancellation(&current, cancelled(), ENTERED), Verdict::Pass);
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
fn reboot_command_is_the_exact_allowlisted_command() {
    let (program, args) = reboot_command(
        Path::new("/synthetic/talosctl"),
        Path::new("/synthetic/talosconfig"),
        "10.79.0.5",
    );
    assert_eq!(program, "sudo");
    let expected = [
        "-n",
        "-E",
        "/synthetic/talosctl",
        "--talosconfig",
        "/synthetic/talosconfig",
        "--nodes",
        "10.79.0.5",
        "reboot",
    ]
    .map(OsString::from);
    assert_eq!(args, expected);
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
    Reboot,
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
    ReplacesAt(Duration),
    ReplacesOnResume,
    /// A replacement this long after the marker.
    ReplacesAfterMarker(Duration, Order),
    /// A terminal `TALOS_UNAVAILABLE` this long after the marker.
    ExhaustsAfterMarker(Duration, Order),
}

#[derive(Clone, Copy)]
enum Entry {
    Attempts(&'static [(u64, Option<u64>)]),
    /// A backoff that is left only after the stop has landed.
    Backoff,
    /// A backoff whose end is already observed together with its entry.
    EndedBackoff,
    /// An attempt whose failure is already observed together with its start.
    EndedAttempt,
    UnknownDeadline,
    /// Attempts as `(start from, start to, deadline from, deadline to)`.
    Bounds(&'static [(u64, u64, u64, u64)]),
    /// One attempt whose start bounds are reversed.
    Reversed,
    /// Delivered with the first fresh probe after a failed one: one attempt
    /// whose deadline is this many milliseconds after that fresh snapshot.
    RecoveryMargin(u64),
    /// Delivered at the same point: three attempts, the third deadline this
    /// many milliseconds before the start of the last failed probe.
    ExhaustionMargin(u64),
    /// Two early failed attempts as usual; the third started this many
    /// milliseconds after the marker and is delivered at the given time after it.
    LateThird(u64, Duration, Order),
}

/// Whether a delivery runs before or after a timer of the same instant that
/// was registered when the marker was received.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Order {
    Before,
    After,
}

/// How the stream answers a stop.
#[derive(Clone, Copy)]
enum OnStop {
    /// Accepted; ends `cancelled` after `cancel_delay`.
    Cancels,
    /// Refused; the stream stays active.
    Rejects,
    /// Accepted, but a terminal error crosses it.
    Errors,
    /// Accepted, but the natural completion crosses it.
    Completes,
    /// Accepted; a replacement snapshot arrives before the `cancelled` end.
    Replaces,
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

/// How a scripted `wait` for the reboot command ends.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Wait {
    #[default]
    Succeeds,
    Nonzero,
    Fails,
}

/// Set when the future that holds it is dropped.
struct Witness(Arc<std::sync::atomic::AtomicBool>);

impl Drop for Witness {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A wait that never returns, and whether it was dropped. No process is behind
/// it.
fn dormant() -> (
    impl Future<Output = std::io::Result<bool>> + Send + 'static,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let dropped = Arc::default();
    let witness = Witness(Arc::clone(&dropped));
    let wait = async move {
        let _held = witness;
        std::future::pending().await
    };
    (wait, dropped)
}

fn was_dropped(dropped: &std::sync::atomic::AtomicBool) -> bool {
    dropped.load(std::sync::atomic::Ordering::SeqCst)
}

/// What becomes of the delayed probe shutdown.
#[derive(Clone, Copy, Debug)]
enum Receipt {
    /// Confirmed this long after the request.
    After(Duration),
    /// The sender is dropped without a confirmation.
    Lost,
}

/// How a scripted stream end reads.
#[derive(Clone, Copy, Debug)]
enum Finish {
    Cancelled,
    Clean,
    Natural,
    Error,
}

impl Finish {
    fn end(self) -> End {
        match self {
            Self::Cancelled => End::Cancelled,
            Self::Clean => End::Clean,
            Self::Natural => End::StreamComplete,
            Self::Error => End::Failed("TALOS_UNAVAILABLE".to_owned()),
        }
    }
}

/// An accepted stop whose end does not follow [`OnStop`].
#[derive(Clone, Copy)]
enum Release {
    /// Ends this long after the stop call.
    Ends(Finish, Duration, Order),
    /// Never ends.
    Silent,
}

/// Teardown behaviour that rows 19 to 23 script.
#[derive(Clone, Copy, Default)]
struct Teardown {
    /// Delays the first probe shutdown requested this long after the marker or
    /// later. A repeated request is confirmed at once, like the live adapter.
    receipt: Option<(Duration, Receipt)>,
    /// Current projections right before the marker.
    fillers: u64,
    /// One more current projection, after the replacement, at the first time
    /// past the evidence horizon.
    late_projection: Option<Order>,
    release: Option<Release>,
    /// The stream ends by itself at the first time past the evidence horizon.
    early_end: Option<Finish>,
    wait: Wait,
    /// Standard error stays open this long after the exit; `Some(None)`
    /// never closes it.
    tail: Option<Option<Duration>>,
    /// The wait never returns and is watched through [`watch_exit`].
    dormant: bool,
}

/// What the fake saw of the teardown in the current run.
#[derive(Default)]
struct Seen {
    requested: Option<Instant>,
    receipt_open: bool,
    probes_while_open: usize,
    exit_at: Option<Instant>,
    /// When standard error was read to its end or its reader was dropped.
    reader_done: Option<Instant>,
    held_ends: Vec<oneshot::Sender<End>>,
    /// The watcher of a dormant wait and its drop witness.
    waiter: Option<(
        tokio::task::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicBool>,
    )>,
    /// Standard error of a command that never exits.
    open_pipes: Vec<tokio::io::DuplexStream>,
}

/// The reboot command's standard error, watched from the reading side.
struct Watched {
    pipe: tokio::io::DuplexStream,
    state: Arc<Mutex<State>>,
}

impl Watched {
    fn done(&self) {
        lock(&self.state)
            .seen
            .reader_done
            .get_or_insert_with(Instant::now);
    }
}

impl tokio::io::AsyncRead for Watched {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let had_room = buffer.remaining() > 0;
        let poll = std::pin::Pin::new(&mut self.pipe).poll_read(context, buffer);
        if matches!(poll, std::task::Poll::Ready(Ok(())))
            && had_room
            && buffer.filled().len() == before
        {
            self.done();
        }
        poll
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.done();
    }
}

#[derive(Clone)]
struct Script {
    observes: bool,
    processes: Vec<WorkerProcess>,
    stop: Reply,
    resume: Reply,
    restart_after_stop: bool,
    panic_on_processes: bool,
    panic_on_stop: bool,
    silent_start: bool,
    marker: Duration,
    after: After,
    entry: Entry,
    cancel_delay: Duration,
    down: Duration,
    child_exit: Option<Duration>,
    stderr_bytes: usize,
    running_after_exit: bool,
    stream_shutdown_hangs: bool,
    probe_shutdown_hangs: bool,
    work_gate_hangs: bool,
    on_stop: OnStop,
    /// Delay of the first projection.
    first_after: Duration,
    /// A further outage as `(from, to)` after the trigger.
    second_outage: Option<(Duration, Duration)>,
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
    /// Times after the marker: probes started from the first one are answered
    /// fresh at the second one; earlier probes see nothing.
    held_fresh: Option<(Duration, Duration, Order)>,
    teardown: Teardown,
}

const WORKER: WorkerProcess = WorkerProcess {
    pid: 4_242,
    start_time: 7,
    stopped: false,
};
const SPENT: &[(u64, Option<u64>)] = &[(200, Some(400)), (800, Some(1_000)), (1_500, None)];
const OPEN: &[(u64, Option<u64>)] = &[(200, Some(400)), (16_000, Some(16_200)), (31_500, None)];
const SHORT: &[(u64, Option<u64>)] = &[(200, Some(400)), (800, Some(1_000))];
const FAST: &[(u64, Option<u64>)] = &[(200, Some(400)), (800, Some(1_000)), (1_500, Some(1_700))];

fn stall() -> Script {
    Script {
        observes: false,
        processes: vec![WORKER],
        stop: Reply::Works,
        resume: Reply::Works,
        restart_after_stop: false,
        panic_on_processes: false,
        panic_on_stop: false,
        silent_start: false,
        marker: secs(40),
        after: After::Exhausts(secs(80)),
        entry: Entry::Attempts(&[]),
        cancel_delay: ms(10),
        down: Duration::ZERO,
        child_exit: None,
        stderr_bytes: 0,
        running_after_exit: true,
        stream_shutdown_hangs: false,
        probe_shutdown_hangs: false,
        work_gate_hangs: false,
        on_stop: OnStop::Cancels,
        first_after: Duration::ZERO,
        second_outage: None,
        binds_signals: true,
        stop_lands_after: Duration::ZERO,
        seen_stopped_after: Duration::ZERO,
        revive_after: None,
        replaced_before: None,
        identity_panic: None,
        before_resume: None,
        successor_after_resume: None,
        current_after_stop: None,
        held_fresh: None,
        teardown: Teardown::default(),
    }
}

/// Outage about 29 to 30 s after a marker sent 1 s after the reboot.
fn reboot(attempts: &'static [(u64, Option<u64>)], after: After) -> Script {
    Script {
        observes: true,
        marker: secs(1),
        after,
        entry: Entry::Attempts(attempts),
        down: ms(30_500),
        child_exit: Some(secs(60)),
        ..stall()
    }
}

fn exhausting_reboot() -> Script {
    reboot(SPENT, After::Exhausts(secs(41)))
}

fn unclear_reboot() -> Script {
    reboot(SHORT, After::Exhausts(secs(41)))
}

fn cancel() -> Script {
    Script {
        cancel_delay: ms(4_990),
        down: secs(110),
        child_exit: Some(secs(100)),
        ..reboot(&[(200, None)], After::Nothing)
    }
}

#[derive(Default)]
struct State {
    calls: Vec<(Instant, Call)>,
    streams: usize,
    processes: Option<Vec<WorkerProcess>>,
    trigger: Option<Instant>,
    exited: bool,
    panicked: bool,
    failed_probe: Option<Instant>,
    /// Start of every probe and whether it saw a fresh snapshot.
    probes: Vec<(Instant, bool)>,
    marker: Option<Instant>,
    held_probe: Option<oneshot::Sender<Probe>>,
    /// Start time of every instance that received a signal.
    delivered: Vec<(u64, Signal)>,
    resumed: bool,
    successor_at_check: bool,
    identity_panicked: bool,
    margin_sent: bool,
    events: Option<mpsc::UnboundedSender<TalosProbeEventDto>>,
    end: Option<oneshot::Sender<End>>,
    observed: Option<mpsc::UnboundedSender<Observed>>,
    /// Keeps the senders of commands that never return.
    held: Vec<oneshot::Sender<bool>>,
    held_units: Vec<oneshot::Sender<()>>,
    seen: Seen,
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

fn observe(state: &Mutex<State>, observed: Observed) {
    if let Some(sender) = &lock(state).observed {
        let _ = sender.send(observed);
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

/// Returns at `time`. `Before` returns before any timer due then has fired: it
/// moves the paused clock over the last millisecond itself and does not yield,
/// so the timer driver has not run. `After` yields until those timers' tasks
/// have run. Neither depends on the order of timers within one tick.
async fn at_instant(time: Instant, order: Order) {
    match order {
        Order::Before => {
            sleep_until(time - ms(1)).await;
            let rest = time.saturating_duration_since(Instant::now());
            if !rest.is_zero() {
                let mut advance = std::pin::pin!(tokio::time::advance(rest));
                std::future::poll_fn(|context| {
                    // The first poll moves the clock; its yield is abandoned.
                    let _ = std::future::Future::poll(advance.as_mut(), context);
                    std::task::Poll::Ready(())
                })
                .await;
            }
        }
        Order::After => {
            sleep_until(time).await;
            for _ in 0..4 {
                tokio::task::yield_now().await;
            }
        }
    }
}

/// Schedules every marker-relative delivery.
fn schedule_after_marker(
    state: &Arc<Mutex<State>>,
    script: &Script,
    marker: Instant,
    sequence: u64,
) {
    match script.after {
        After::ReplacesAfterMarker(delay, order) => {
            let state = Arc::clone(state);
            tokio::spawn(async move {
                at_instant(marker + delay, order).await;
                emit(&state, data(sequence + 1, 2, true, "booting"));
            });
        }
        After::ExhaustsAfterMarker(delay, order) => {
            let state = Arc::clone(state);
            tokio::spawn(async move {
                at_instant(marker + delay, order).await;
                finish(&state, End::Failed("TALOS_UNAVAILABLE".to_owned()));
            });
        }
        _ => {}
    }
    if let Entry::LateThird(start, delay, order) = script.entry {
        let state = Arc::clone(state);
        tokio::spawn(async move {
            at_instant(marker + delay, order).await;
            let started = marker + ms(start);
            observe(
                &state,
                Observed::AttemptStarted {
                    started: (started, started),
                    deadline: Some((started + secs(15), started + secs(15))),
                },
            );
        });
    }
    if let Some((_, delay, order)) = script.held_fresh {
        let state = Arc::clone(state);
        tokio::spawn(async move {
            at_instant(marker + delay, order).await;
            let held = lock(&state).held_probe.take();
            if let Some(sender) = held {
                let _ = sender.send(Probe {
                    fresh: true,
                    running: true,
                });
            }
        });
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
    for _ in 0..script.teardown.fillers {
        last += 1;
        emit(&state, data(last, 1, false, "rebooting"));
    }
    let marker = Instant::now();
    lock(&state).marker = Some(marker);
    schedule_after_marker(&state, &script, marker, sequence);
    if let Some(order) = script.teardown.late_projection {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            at_instant(marker + PAST, order).await;
            emit(&state, data(last + 2, 2, false, "running"));
        });
    }
    if let Some(finished) = script.teardown.early_end {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            at_instant(marker + PAST, Order::Before).await;
            finish(&state, finished.end());
        });
    }
    emit(&state, stale(last, 1));
    match script.before_resume {
        Some(BeforeResume::Successor) => emit(&state, successor()),
        Some(BeforeResume::SuccessorAtCheck) => lock(&state).successor_at_check = true,
        Some(BeforeResume::StreamEnd) => finish(&state, End::Clean),
        None => {}
    }
    let exact = |time: Instant| (time, time);
    let observations = Arc::clone(&state);
    let entry = script.entry;
    tokio::spawn(async move {
        match entry {
            Entry::RecoveryMargin(_) | Entry::ExhaustionMargin(_) => {}
            Entry::LateThird(..) => {
                for (start, failed) in [(200, 400), (800, 1_000)] {
                    sleep_until(marker + ms(failed)).await;
                    let started = exact(marker + ms(start));
                    observe(
                        &observations,
                        Observed::AttemptStarted {
                            started,
                            deadline: Some(exact(marker + ms(start) + secs(15))),
                        },
                    );
                    observe(
                        &observations,
                        Observed::AttemptFailed {
                            at: exact(marker + ms(failed)),
                        },
                    );
                }
            }
            Entry::Reversed => {
                sleep(ms(200)).await;
                let now = Instant::now();
                observe(
                    &observations,
                    Observed::AttemptStarted {
                        started: (now + ms(100), now),
                        deadline: Some(exact(now + secs(15))),
                    },
                );
            }
            Entry::Bounds(attempts) => {
                for &(from, to, deadline_from, deadline_to) in attempts {
                    sleep_until(marker + ms(to)).await;
                    observe(
                        &observations,
                        Observed::AttemptStarted {
                            started: (marker + ms(from), marker + ms(to)),
                            deadline: Some((marker + ms(deadline_from), marker + ms(deadline_to))),
                        },
                    );
                }
            }
            Entry::Backoff => {
                sleep(ms(200)).await;
                observe(&observations, Observed::BackoffEntered);
            }
            Entry::EndedBackoff => {
                sleep(ms(200)).await;
                observe(&observations, Observed::BackoffEntered);
                observe(&observations, Observed::BackoffLeft);
            }
            Entry::EndedAttempt => {
                sleep(ms(200)).await;
                let started = Instant::now();
                observe(
                    &observations,
                    Observed::AttemptStarted {
                        started: exact(started),
                        deadline: Some(exact(started + secs(15))),
                    },
                );
                observe(
                    &observations,
                    Observed::AttemptFailed { at: exact(started) },
                );
            }
            Entry::UnknownDeadline => {
                sleep(ms(200)).await;
                let started = exact(Instant::now());
                observe(
                    &observations,
                    Observed::AttemptStarted {
                        started,
                        deadline: None,
                    },
                );
            }
            Entry::Attempts(attempts) => {
                for &(start, failed) in attempts {
                    let started = marker + ms(start);
                    sleep_until(started).await;
                    observe(
                        &observations,
                        Observed::AttemptStarted {
                            started: exact(started),
                            deadline: Some(exact(started + secs(15))),
                        },
                    );
                    if let Some(failed) = failed {
                        sleep_until(marker + ms(failed)).await;
                        observe(
                            &observations,
                            Observed::AttemptFailed {
                                at: exact(marker + ms(failed)),
                            },
                        );
                    }
                }
            }
        }
    });
    match script.after {
        After::Nothing
        | After::ReplacesOnResume
        | After::Ends(_)
        | After::ReplacesAfterMarker(..)
        | After::ExhaustsAfterMarker(..) => {}
        After::Exhausts(offset) => {
            sleep_until(from + offset).await;
            finish(&state, End::Failed("TALOS_UNAVAILABLE".to_owned()));
        }
        After::ReplacesAt(offset) => {
            sleep_until(from + offset).await;
            emit(&state, data(last + 1, 2, true, "booting"));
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

    fn start_reboot(&self) -> RebootChild {
        self.record(Call::Reboot);
        let script = self.script();
        let from = Instant::now();
        {
            let mut state = lock(&self.state);
            state.trigger = Some(from);
            state.exited = false;
        }
        tokio::spawn(play(Arc::clone(&self.state), script.clone(), from, 1));
        let events = lock(&self.state).events.clone();
        if let Some(events) = events {
            let _ = events.send(data(1, 1, false, "rebooting"));
        }
        let (mut writer, stderr) = tokio::io::duplex(64);
        let (exit, exited) = oneshot::channel();
        if script.teardown.dormant {
            let (wait, dropped) = dormant();
            let waiter = tokio::spawn(watch_exit(wait, exit));
            let mut state = lock(&self.state);
            state.seen.waiter = Some((waiter, dropped));
            state.seen.open_pipes.push(writer);
            return RebootChild {
                stderr: Box::new(stderr),
                exited,
            };
        }
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            // A child blocked on a full pipe never exits.
            let written = writer.write_all(&vec![b'x'; script.stderr_bytes]).await;
            match (written, script.child_exit) {
                (Ok(()), Some(after)) => {
                    sleep_until(from + after).await;
                    {
                        let mut state = lock(&state);
                        state.exited = true;
                        state.seen.exit_at = Some(Instant::now());
                    }
                    match script.teardown.tail {
                        None => drop(writer),
                        Some(tail) => {
                            tokio::spawn(async move {
                                match tail {
                                    Some(open) => sleep(open).await,
                                    None => std::future::pending().await,
                                }
                                drop(writer);
                            });
                        }
                    }
                    match script.teardown.wait {
                        Wait::Succeeds => drop(exit.send(true)),
                        Wait::Nonzero => drop(exit.send(false)),
                        Wait::Fails => drop(exit),
                    }
                }
                _ => std::future::pending::<()>().await,
            }
        });
        RebootChild {
            stderr: Box::new(Watched {
                pipe: stderr,
                state: Arc::clone(&self.state),
            }),
            exited,
        }
    }

    fn start_stream(&self) -> StreamHandle {
        self.record(Call::Stream);
        let (events_sender, events) = mpsc::unbounded_channel();
        let (end_sender, end) = oneshot::channel();
        let mut state = lock(&self.state);
        state.streams += 1;
        state.trigger = None;
        state.failed_probe = None;
        state.margin_sent = false;
        state.marker = None;
        state.held_probe = None;
        state.resumed = false;
        state.successor_at_check = false;
        state.seen = Seen::default();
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
        if matches!(self.script().entry, Entry::Backoff) {
            let state = Arc::clone(&self.state);
            tokio::spawn(async move {
                sleep(ms(10)).await;
                observe(&state, Observed::BackoffLeft);
            });
        }
        let script = self.script();
        if matches!(script.on_stop, OnStop::Rejects) {
            return false;
        }
        let sender = lock(&self.state).end.take();
        let Some(sender) = sender else {
            return false;
        };
        match script.teardown.release {
            Some(Release::Silent) => {
                lock(&self.state).seen.held_ends.push(sender);
                return true;
            }
            Some(Release::Ends(finished, after, order)) => {
                let due = Instant::now() + after;
                tokio::spawn(async move {
                    at_instant(due, order).await;
                    let _ = sender.send(finished.end());
                });
                return true;
            }
            None => {}
        }
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            let (delay, end) = match script.on_stop {
                OnStop::Errors => (ms(10), End::Failed("TALOS_UNAVAILABLE".to_owned())),
                OnStop::Completes => (ms(10), End::StreamComplete),
                OnStop::Replaces => {
                    sleep(ms(10)).await;
                    emit(&state, data(2, 2, true, "booting"));
                    (script.cancel_delay - ms(10), End::Cancelled)
                }
                OnStop::Cancels | OnStop::Rejects => (script.cancel_delay, End::Cancelled),
            };
            sleep(delay).await;
            let _ = sender.send(end);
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
        {
            let mut state = lock(&self.state);
            if state.seen.receipt_open {
                state.seen.probes_while_open += 1;
            }
        }
        let script = self.script();
        let stopped = self.worker_stopped();
        let now = Instant::now();
        if let Some((from, deliver, _)) = script.held_fresh {
            let mut state = lock(&self.state);
            let since_marker = state.marker.map(|marker| now - marker);
            match since_marker {
                None if state.trigger.is_some() => {
                    state.probes.push((now, false));
                    return ready(Probe {
                        fresh: false,
                        running: false,
                    });
                }
                Some(since) if since < from => {
                    state.probes.push((now, false));
                    return ready(Probe {
                        fresh: false,
                        running: false,
                    });
                }
                Some(since) if since <= deliver => {
                    state.probes.push((now, true));
                    let (sender, receiver) = oneshot::channel();
                    state.held_probe = Some(sender);
                    return receiver;
                }
                _ => {}
            }
        }
        let (up, running, margin) = {
            let mut state = lock(&self.state);
            let since = state.trigger.map(|from| now - from);
            let up = !stopped
                && since.is_none_or(|since| {
                    since >= script.down
                        && script
                            .second_outage
                            .is_none_or(|(from, to)| since < from || since >= to)
                });
            let margin = match state.failed_probe {
                Some(failed) if up && !state.margin_sent => {
                    state.margin_sent = true;
                    Some(failed)
                }
                _ => None,
            };
            if !up && since.is_some() {
                state.failed_probe = Some(now);
            }
            let running = up && (script.running_after_exit || !state.exited);
            state.probes.push((now, up));
            (up, running, margin)
        };
        if let Some(failed) = margin {
            self.observe_margin(script.entry, failed, now);
        }
        ready(Probe { fresh: up, running })
    }

    fn shutdown_probe(&self) -> oneshot::Receiver<()> {
        self.record(Call::ShutdownProbe);
        if let Some(delayed) = self.delayed_shutdown() {
            return delayed;
        }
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

    fn observe_attempts(&self) -> Option<mpsc::UnboundedReceiver<Observed>> {
        if !self.script().observes {
            return None;
        }
        let (sender, receiver) = mpsc::unbounded_channel();
        lock(&self.state).observed = Some(sender);
        Some(receiver)
    }
}

impl World {
    /// The scripted slow shutdown, if this request is the one it applies to.
    fn delayed_shutdown(&self) -> Option<oneshot::Receiver<()>> {
        let (from, receipt) = self.script().teardown.receipt?;
        let now = Instant::now();
        {
            let mut state = lock(&self.state);
            let due = state.marker.is_some_and(|marker| now >= marker + from);
            if !due || state.seen.requested.is_some() {
                return None;
            }
            state.seen.requested = Some(now);
            state.seen.receipt_open = true;
        }
        let (sender, receiver) = oneshot::channel();
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            match receipt {
                Receipt::After(after) => {
                    sleep(after).await;
                    lock(&state).seen.receipt_open = false;
                    let _ = sender.send(());
                }
                // Dropped after the evidence horizon; it never confirms.
                Receipt::Lost => {
                    sleep(secs(3)).await;
                    drop(sender);
                }
            }
        });
        Some(receiver)
    }

    fn observe_margin(&self, entry: Entry, failed: Instant, fresh: Instant) {
        let attempt = |deadline: Instant, early: bool| {
            let started = deadline - secs(15);
            observe(
                &self.state,
                Observed::AttemptStarted {
                    started: (started, started),
                    deadline: Some((deadline, deadline)),
                },
            );
            if early {
                let at = started + ms(200);
                observe(&self.state, Observed::AttemptFailed { at: (at, at) });
            }
        };
        match entry {
            Entry::RecoveryMargin(margin) => attempt(fresh + ms(margin), false),
            Entry::ExhaustionMargin(margin) => {
                let third = failed - ms(margin);
                attempt(third - ms(1_400), true);
                attempt(third - ms(800), true);
                attempt(third, false);
            }
            _ => {}
        }
    }

    fn worker_stopped(&self) -> bool {
        lock(&self.state)
            .processes
            .iter()
            .flatten()
            .any(|process| process.stopped)
    }
}

/// Passing control: the scripted world itself behaves as scripted.
#[tokio::test(start_paused = true)]
async fn scripted_world_control() {
    let world = World::new(vec![reboot(SPENT, After::Exhausts(secs(41)))]);
    let dynamic: Arc<dyn CaseWorld> = Arc::clone(&world) as _;
    assert_eq!(dynamic.session_id(), SESSION);
    assert_eq!(dynamic.worker_processes(), vec![WORKER]);
    assert!(dynamic.binds_signals());
    let mut observed = dynamic
        .observe_attempts()
        .unwrap_or_else(|| panic!("observations"));
    let mut stream = dynamic.start_stream();
    let mut child = dynamic.start_reboot();
    let start = Instant::now();
    assert_eq!(
        dynamic.start_probe().await.map(|probe| probe.fresh),
        Ok(false)
    );
    let mut stderr = Vec::new();
    assert!(child.stderr.read_to_end(&mut stderr).await.is_ok());
    assert_eq!(child.exited.await, Ok(true));
    assert_eq!(start.elapsed(), secs(60));
    assert_eq!(
        stream.end.await,
        Ok(End::Failed("TALOS_UNAVAILABLE".to_owned()))
    );
    let states = std::iter::from_fn(|| stream.events.try_recv().ok())
        .map(|event| event.state)
        .collect::<Vec<_>>();
    assert_eq!(states.len(), 3);
    assert_eq!(states.last(), Some(&TalosProbeState::Stale));
    assert!(matches!(
        observed.try_recv(),
        Ok(Observed::AttemptStarted { .. })
    ));
    let probe = dynamic.start_probe().await;
    assert_eq!(probe.map(|probe| probe.running), Ok(true));
    assert!(!dynamic.stop_stream());
    assert_eq!(dynamic.shutdown_stream().await, Ok(()));
    assert_eq!(dynamic.shutdown_probe().await, Ok(()));
    assert_eq!(dynamic.work_gate().await, Ok(()));
    assert_eq!(dynamic.start_signal(WORKER, Signal::Stop).await, Ok(true));
    assert!(world.worker_stopped());
    assert_eq!(
        dynamic.start_signal(WORKER, Signal::Continue).await,
        Ok(true)
    );
    assert!(!world.worker_stopped());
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

#[tokio::test(start_paused = true)]
async fn unobservable_cases_are_pending_before_any_action() {
    for case in [Case::Reboot, Case::Cancellation] {
        let world = World::new(vec![Script {
            observes: false,
            ..exhausting_reboot()
        }]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Pending);
        assert_eq!(report.stage, Stage::Preflight);
        assert_eq!(report.cause, Cause::AttemptsUnobserved);
        assert!(lock(&world.state).calls.is_empty(), "no action is allowed");
    }
}

#[tokio::test(start_paused = true)]
async fn reboot_runner_passes_only_the_expected_result() {
    for (attempts, after, verdict) in [
        (SPENT, After::Exhausts(secs(41)), Verdict::Pass),
        (SPENT, After::ReplacesAt(secs(34)), Verdict::Failed),
        (OPEN, After::ReplacesAt(secs(34)), Verdict::Pass),
        (OPEN, After::Exhausts(secs(41)), Verdict::Failed),
    ] {
        let world = World::new(vec![reboot(attempts, after)]);
        let (report, elapsed) = one(&world, Case::Reboot).await;
        assert_clean(&report, verdict);
        assert_eq!(world.count(Call::Reboot), 1);
        assert!(elapsed >= secs(60), "the child exit must be observed");
        assert!(elapsed <= secs(600));
    }
}

#[tokio::test(start_paused = true)]
async fn two_unclear_runs_then_a_pass_start_three_reboots() {
    let world = World::new(vec![
        unclear_reboot(),
        unclear_reboot(),
        exhausting_reboot(),
    ]);
    let (reports, _) = run(&world, Case::Reboot).await;
    let summary = reports
        .iter()
        .map(|report| (report.run, report.verdict))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            (1, Verdict::Unclear),
            (2, Verdict::Unclear),
            (3, Verdict::Pass)
        ]
    );
    assert_eq!(world.count(Call::Reboot), 3);
}

#[tokio::test(start_paused = true)]
async fn a_third_unclear_run_fails_as_inconclusive() {
    let world = World::new(vec![unclear_reboot()]);
    let (reports, elapsed) = run(&world, Case::Reboot).await;
    let verdicts = reports
        .iter()
        .map(|report| report.verdict)
        .collect::<Vec<_>>();
    assert_eq!(
        verdicts,
        [Verdict::Unclear, Verdict::Unclear, Verdict::Failed]
    );
    assert_eq!(reports[2].cause, Cause::UnclearOutage);
    assert_eq!(world.count(Call::Reboot), 3);
    assert!(elapsed <= secs(1_800));
}

#[tokio::test(start_paused = true)]
async fn failed_pending_and_unresolved_runs_are_not_repeated() {
    let failed = reboot(OPEN, After::Exhausts(secs(41)));
    let pending = Script {
        entry: Entry::UnknownDeadline,
        ..exhausting_reboot()
    };
    let unresolved = Script {
        probe_shutdown_hangs: true,
        ..unclear_reboot()
    };
    for script in [failed, pending, unresolved] {
        let world = World::new(vec![script]);
        let (report, _) = one(&world, Case::Reboot).await;
        assert_ne!(report.verdict, Verdict::Pass);
        assert_eq!(world.count(Call::Reboot), 1, "{report:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_full_stderr_pipe_does_not_block_the_child() {
    let world = World::new(vec![Script {
        stderr_bytes: 64 * 1024,
        ..exhausting_reboot()
    }]);
    let (report, _) = one(&world, Case::Reboot).await;
    assert_clean(&report, Verdict::Pass);
}

#[tokio::test(start_paused = true)]
async fn a_child_that_never_exits_is_not_reaped_and_stops_repeats() {
    let world = World::new(vec![Script {
        child_exit: None,
        ..unclear_reboot()
    }]);
    let (report, elapsed) = one(&world, Case::Reboot).await;
    assert_unresolved(&report, Cause::RebootClientRunning);
    assert!(
        elapsed >= secs(300),
        "the child has until 300 s: {elapsed:?}"
    );
    assert!(elapsed <= secs(600));
}

#[tokio::test(start_paused = true)]
async fn running_counts_only_after_the_reboot_child_exited() {
    let world = World::new(vec![Script {
        running_after_exit: false,
        ..exhausting_reboot()
    }]);
    let (report, elapsed) = one(&world, Case::Reboot).await;
    assert_unresolved(&report, Cause::WorkerNotRunning);
    assert!(elapsed <= secs(600));
}

#[tokio::test(start_paused = true)]
async fn a_late_third_run_keeps_its_whole_cleanup_time() {
    let slow = Script {
        child_exit: Some(secs(295)),
        ..unclear_reboot()
    };
    let last = Script {
        marker: secs(179),
        after: After::Nothing,
        down: secs(540),
        child_exit: Some(secs(299)),
        ..exhausting_reboot()
    };
    let world = World::new(vec![slow.clone(), slow, last]);
    let (reports, elapsed) = run(&world, Case::Reboot).await;
    assert_eq!(reports.len(), 3, "{reports:?}");
    assert_clean(&reports[2], Verdict::Failed);
    assert!(elapsed >= secs(1_130), "{elapsed:?}");
    assert!(elapsed <= secs(1_800), "{elapsed:?}");
}

#[tokio::test(start_paused = true)]
async fn a_marker_after_180_seconds_of_reboot_fails() {
    let world = World::new(vec![Script {
        marker: secs(181),
        after: After::Exhausts(secs(221)),
        down: secs(210),
        child_exit: Some(secs(220)),
        ..exhausting_reboot()
    }]);
    let (report, _) = one(&world, Case::Reboot).await;
    assert_clean(&report, Verdict::Failed);
    assert_eq!(report.cause, Cause::MarkerMissing);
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
async fn cancellation_stops_inside_the_entry_while_the_reboot_runs() {
    for entry in [cancel().entry, Entry::Backoff] {
        let world = World::new(vec![Script { entry, ..cancel() }]);
        let (report, elapsed) = one(&world, Case::Cancellation).await;
        assert_clean(&report, Verdict::Pass);
        let reboot = world.times(Call::Reboot);
        let stop = world.times(Call::StopStream);
        assert!(reboot.len() == 1 && !stop.is_empty());
        let after = stop[0] - reboot[0];
        // The entry is observed 1.2 s after the reboot; the child exits at 100 s.
        assert!(after >= ms(1_200) && after <= ms(1_300), "{after:?}");
        assert!(
            elapsed >= secs(100),
            "the reboot child must still be reaped"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_slower_than_five_seconds_fails() {
    let world = World::new(vec![Script {
        cancel_delay: ms(5_010),
        ..cancel()
    }]);
    let (report, _) = one(&world, Case::Cancellation).await;
    assert_clean(&report, Verdict::Failed);
}

#[tokio::test(start_paused = true)]
async fn cancellation_without_an_observed_entry_is_pending() {
    let world = World::new(vec![Script {
        entry: Entry::Attempts(&[]),
        ..cancel()
    }]);
    let (report, _) = one(&world, Case::Cancellation).await;
    assert_clean(&report, Verdict::Pending);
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
    for (case, script) in [
        (Case::Idle, stall()),
        (Case::StallResume, resumed),
        (Case::Reboot, reboot(OPEN, After::ReplacesAt(secs(34)))),
    ] {
        let world = World::new(vec![Script {
            cancel_delay: ms(5_010),
            ..script
        }]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Failed);
    }
}

#[tokio::test(start_paused = true)]
async fn an_entry_that_already_ended_is_never_a_pass() {
    for entry in [Entry::EndedBackoff, Entry::EndedAttempt] {
        let world = World::new(vec![Script { entry, ..cancel() }]);
        let (report, _) = one(&world, Case::Cancellation).await;
        assert_ne!(report.verdict, Verdict::Pass, "{report:?}");
        assert_eq!(report.cleanup.state, CleanupState::Resolved, "{report:?}");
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
        (Case::Reboot, exhausting_reboot(), secs(270)),
        (Case::Cancellation, cancel(), secs(270)),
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
    let late_reboot = |down| Script {
        work_gate_hangs: true,
        down,
        child_exit: Some(secs(299)),
        ..exhausting_reboot()
    };
    // 140 s work plus 280 s cleanup, and 270 s work plus 330 s cleanup.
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
        (Case::Reboot, late_reboot(secs(590)), true, secs(600)),
        (Case::Reboot, late_reboot(secs(601)), false, secs(600)),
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

#[tokio::test(start_paused = true)]
async fn a_third_run_stopped_by_the_work_timer_keeps_330_seconds() {
    let slow = Script {
        child_exit: Some(secs(295)),
        ..unclear_reboot()
    };
    let last = Script {
        work_gate_hangs: true,
        down: secs(590),
        child_exit: Some(secs(299)),
        ..exhausting_reboot()
    };
    let world = World::new(vec![slow.clone(), slow, last]);
    let (reports, elapsed) = run(&world, Case::Reboot).await;
    assert_eq!(reports.len(), 3, "{reports:?}");
    assert_work_timeout(&reports[2]);
    assert_eq!(reports[2].cleanup.state, CleanupState::Resolved);
    assert!(elapsed >= secs(1_180), "{elapsed:?}");
    assert!(elapsed <= secs(1_800), "{elapsed:?}");
}

// ---------------------------------------------------------------------------
// Paired reboot outcomes: every evidence script, both stream results
// ---------------------------------------------------------------------------

/// The "two outages" script is down again from 24 to 36 s after the reboot. Both
/// that second outage and the recovery from it must have been probed.
fn saw_second_outage(probes: &[(Instant, bool)], reboot: Instant) -> bool {
    let inside = |from: u64, to: u64, fresh: bool| {
        probes
            .iter()
            .any(|&(at, seen)| seen == fresh && at >= reboot + secs(from) && at < reboot + secs(to))
    };
    inside(24, 36, false) && inside(36, 52, true)
}

#[tokio::test(start_paused = true)]
async fn every_reboot_script_is_judged_with_both_stream_results() {
    use Verdict::{Failed, Pass, Pending, Unclear};
    let with = |entry| Script {
        entry,
        ..reboot(SPENT, After::Nothing)
    };
    let attempts = |log| with(Entry::Attempts(log));
    let bounds = |log| with(Entry::Bounds(log));
    let cases: [(&str, Script, Verdict, Verdict); 15] = [
        ("open third", attempts(OPEN), Pass, Failed),
        ("spent third", attempts(SPENT), Failed, Pass),
        ("fast failures", attempts(FAST), Failed, Pass),
        (
            "late, open",
            bounds(&[(25_000, 40_000, 40_000, 55_000)]),
            Pass,
            Failed,
        ),
        (
            "late, spent",
            bounds(&[
                (200, 200, 15_200, 15_200),
                (800, 800, 15_800, 15_800),
                (1_000, 4_000, 16_000, 19_000),
            ]),
            Failed,
            Pass,
        ),
        (
            "late, ambiguous",
            bounds(&[
                (200, 200, 15_200, 15_200),
                (800, 800, 15_800, 15_800),
                (1_000, 11_000, 16_000, 26_000),
            ]),
            Unclear,
            Unclear,
        ),
        (
            "unknown deadline",
            with(Entry::UnknownDeadline),
            Pending,
            Pending,
        ),
        ("missing third", attempts(SHORT), Unclear, Unclear),
        (
            "no outage",
            Script {
                down: Duration::ZERO,
                ..attempts(SPENT)
            },
            Unclear,
            Unclear,
        ),
        (
            "two outages",
            Script {
                down: secs(12),
                second_outage: Some((secs(24), secs(36))),
                ..attempts(SPENT)
            },
            Unclear,
            Unclear,
        ),
        ("reversed", with(Entry::Reversed), Failed, Failed),
        (
            "recovery 5.000",
            with(Entry::RecoveryMargin(5_000)),
            Pass,
            Failed,
        ),
        (
            "recovery 4.999",
            with(Entry::RecoveryMargin(4_999)),
            Unclear,
            Unclear,
        ),
        (
            "exhaustion 5.000",
            with(Entry::ExhaustionMargin(5_000)),
            Failed,
            Pass,
        ),
        (
            "exhaustion 4.999",
            with(Entry::ExhaustionMargin(4_999)),
            Unclear,
            Unclear,
        ),
    ];
    for (name, script, recovery, exhaustion) in cases {
        // The result arrives before the outage and the late observations are
        // over (14 s), after them (44 s) or near the waiting limit (52 s). The
        // evidence is the same, so the verdict for each result is too.
        for (after, expected) in [14, 44, 52].into_iter().flat_map(|at| {
            [
                (After::ReplacesAt(secs(at)), recovery),
                (After::Exhausts(secs(at)), exhaustion),
            ]
        }) {
            let world = World::new(vec![Script {
                after,
                ..script.clone()
            }]);
            let (reports, _) = run(&world, Case::Reboot).await;
            assert_eq!(
                reports.first().map(|report| report.verdict),
                Some(expected),
                "{name}: {reports:?}"
            );
            let runs = if expected == Unclear { 3 } else { 1 };
            assert_eq!(reports.len(), runs, "{name}: {reports:?}");
            if name == "two outages" {
                let probes = lock(&world.state).probes.clone();
                for reboot in world.times(Call::Reboot) {
                    assert!(
                        saw_second_outage(&probes, reboot),
                        "probing must continue through the second outage"
                    );
                }
            }
            if expected != Pass {
                assert!(
                    reports.iter().all(|report| report.verdict != Pass),
                    "{name}: {reports:?}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Races at the stop, through the runner
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_crossed_error_or_completion_at_the_stop_fails() {
    for on_stop in [OnStop::Errors, OnStop::Completes] {
        let world = World::new(vec![Script {
            on_stop,
            ..cancel()
        }]);
        let (report, _) = one(&world, Case::Cancellation).await;
        assert_clean(&report, Verdict::Failed);
    }
}

#[tokio::test(start_paused = true)]
async fn a_replacement_crossing_the_stop_is_unclear_and_bounded() {
    let world = World::new(vec![Script {
        on_stop: OnStop::Replaces,
        ..cancel()
    }]);
    let (reports, _) = run(&world, Case::Cancellation).await;
    let verdicts = reports
        .iter()
        .map(|report| report.verdict)
        .collect::<Vec<_>>();
    assert_eq!(
        verdicts,
        [Verdict::Unclear, Verdict::Unclear, Verdict::Failed]
    );
    assert_eq!(world.count(Call::Reboot), 3);
}

#[tokio::test(start_paused = true)]
async fn a_rejected_stop_on_an_active_stream_fails_and_cleans_up() {
    let resumed = Script {
        after: After::ReplacesOnResume,
        ..stall()
    };
    for (case, script) in [
        (Case::Idle, stall()),
        (Case::StallResume, resumed),
        (Case::Cancellation, cancel()),
    ] {
        let world = World::new(vec![Script {
            on_stop: OnStop::Rejects,
            ..script
        }]);
        let (report, _) = one(&world, case).await;
        assert_clean(&report, Verdict::Failed);
        assert_eq!(world.count(Call::ShutdownStream), 1, "{case:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_cancellation_cutoff_is_exactly_five_seconds_in_the_runner() {
    for (delay, verdict) in [(5_000, Verdict::Pass), (5_001, Verdict::Failed)] {
        let world = World::new(vec![Script {
            cancel_delay: ms(delay),
            ..cancel()
        }]);
        let (report, _) = one(&world, Case::Cancellation).await;
        assert_clean(&report, verdict);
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
    let rebooted = Script {
        marker: secs(181),
        after: After::Nothing,
        child_exit: None,
        stream_shutdown_hangs: true,
        ..exhausting_reboot()
    };
    for (case, script, failures, total) in [
        (
            Case::StallExhaustion,
            stalled,
            &[
                Cause::StreamShutdownTimeout,
                Cause::ProbeShutdownTimeout,
                Cause::WorkerNotRunning,
            ][..],
            secs(420),
        ),
        (
            Case::Reboot,
            rebooted,
            &[Cause::RebootClientRunning, Cause::StreamShutdownTimeout][..],
            secs(600),
        ),
    ] {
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
async fn the_third_run_gets_exactly_330_seconds_after_the_work_timer() {
    let slow = Script {
        child_exit: Some(secs(295)),
        ..unclear_reboot()
    };
    let last = Script {
        work_gate_hangs: true,
        down: secs(10_000),
        child_exit: Some(secs(299)),
        ..exhausting_reboot()
    };
    let world = World::new(vec![slow.clone(), slow, last]);
    let (reports, _) = run(&world, Case::Reboot).await;
    let end = Instant::now();
    assert_eq!(reports.len(), 3, "{reports:?}");
    assert_work_timeout(&reports[2]);
    assert_unresolved(&reports[2], Cause::WorkerNotRunning);
    let third = world.times(Call::Stream)[2];
    assert_about(end - third, secs(600));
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
        (
            OnStop::Errors,
            true,
            Some(End::Failed("TALOS_UNAVAILABLE".to_owned())),
        ),
        (OnStop::Completes, true, Some(End::StreamComplete)),
        (OnStop::Replaces, true, Some(End::Cancelled)),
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
                if accepted && matches!(on_stop, OnStop::Cancels | OnStop::Replaces) {
                    assert_eq!(stopped.elapsed(), secs(5));
                }
            }
            None => assert!(stream.end.try_recv().is_err()),
        }
        let events = std::iter::from_fn(|| stream.events.try_recv().ok()).count();
        let expected = if matches!(on_stop, OnStop::Replaces) {
            2
        } else {
            1
        };
        assert_eq!(events, expected);
    }

    let world = World::new(vec![Script {
        down: secs(12),
        second_outage: Some((secs(24), secs(36))),
        entry: Entry::ExhaustionMargin(5_000),
        first_after: ms(29_990),
        ..reboot(SPENT, After::Nothing)
    }]);
    let mut observed = world
        .observe_attempts()
        .unwrap_or_else(|| panic!("observations"));
    let mut stream = world.start_stream();
    let start = Instant::now();
    assert!(stream.events.recv().await.is_some());
    assert_eq!(start.elapsed(), ms(29_990));
    let _child = world.start_reboot();
    let from = Instant::now();
    let mut fresh = Vec::new();
    for offset in [1, 13, 25, 37] {
        sleep_until(from + secs(offset)).await;
        fresh.push(world.start_probe().await.map(|probe| probe.fresh));
    }
    assert_eq!(fresh, [Ok(false), Ok(true), Ok(false), Ok(true)]);
    let third = std::iter::from_fn(|| observed.try_recv().ok())
        .filter_map(|seen| match seen {
            Observed::AttemptStarted { deadline, .. } => deadline,
            _ => None,
        })
        .last();
    let expected = from + secs(1) - secs(5);
    assert_eq!(third, Some((expected, expected)));
}

/// Passing control: the second-outage check rejects a prober that stops after
/// the first recovery, or during the second outage, and accepts one that
/// continues.
#[tokio::test(start_paused = true)]
async fn second_outage_probe_control() {
    for (offsets, seen) in [
        (&[1, 15][..], false),
        (&[1, 15, 25], false),
        (&[1, 15, 37], false),
        (&[1, 15, 25, 37], true),
    ] {
        let world = World::new(vec![Script {
            down: secs(12),
            second_outage: Some((secs(24), secs(36))),
            ..reboot(SPENT, After::Nothing)
        }]);
        let _stream = world.start_stream();
        let _child = world.start_reboot();
        let from = Instant::now();
        for &offset in offsets {
            sleep_until(from + secs(offset)).await;
            assert!(world.start_probe().await.is_ok());
        }
        let probes = lock(&world.state).probes.clone();
        assert_eq!(saw_second_outage(&probes, from), seen, "{offsets:?}");
    }
}

/// Passing control: moving the stream result changes neither the probe answers
/// nor the attempt observations.
#[tokio::test(start_paused = true)]
async fn outcome_timing_control() {
    let mut evidence = Vec::new();
    for at in [14, 44, 52] {
        for after in [After::ReplacesAt(secs(at)), After::Exhausts(secs(at))] {
            let world = World::new(vec![reboot(OPEN, after)]);
            let mut observed = world
                .observe_attempts()
                .unwrap_or_else(|| panic!("observations"));
            let mut stream = world.start_stream();
            let from = Instant::now();
            let _child = world.start_reboot();
            match after {
                After::ReplacesAt(_) => loop {
                    let event = stream.events.recv().await;
                    if event.is_none_or(|event| event.generation == "2") {
                        break;
                    }
                },
                _ => assert!((&mut stream.end).await.is_ok()),
            }
            assert_eq!(from.elapsed(), secs(at), "the result arrives when scripted");
            let mut probes = Vec::new();
            for offset in [53, 55] {
                sleep_until(from + secs(offset)).await;
                probes.push(world.start_probe().await.map(|probe| probe.fresh));
            }
            let attempts = std::iter::from_fn(|| observed.try_recv().ok())
                .map(|seen| match seen {
                    Observed::AttemptStarted { started, .. } => started.0 - from,
                    Observed::AttemptFailed { at } => at.0 - from,
                    Observed::BackoffEntered | Observed::BackoffLeft => Duration::ZERO,
                })
                .collect::<Vec<_>>();
            evidence.push((probes, attempts));
        }
    }
    assert_eq!(evidence[0].1.len(), 5);
    assert!(
        evidence.windows(2).all(|pair| pair[0] == pair[1]),
        "{evidence:?}"
    );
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
// Reboot evidence horizon (row 16): 52 s after the marker
// ---------------------------------------------------------------------------

const MARKERS: [u64; 3] = [1, 20, 179];
const HORIZON: Duration = Duration::from_millis(52_000);
const PAST: Duration = Duration::from_millis(52_001);
/// Like [`OPEN`], with a third attempt late enough to cover a late recovery.
const LATER: &[(u64, Option<u64>)] = &[(200, Some(400)), (16_000, Some(16_200)), (45_000, None)];

/// The marker comes `marker` seconds after the reboot; outage and attempts move
/// with it.
fn at_horizon(marker: u64, entry: Entry, after: After) -> Script {
    Script {
        marker: secs(marker),
        entry,
        down: secs(marker) + ms(29_500),
        child_exit: Some(secs(marker + 59)),
        ..reboot(SPENT, after)
    }
}

/// The result that matches the evidence, then the one that contradicts it.
fn paired(exhaustion: bool, delay: Duration, order: Order) -> [After; 2] {
    let ends = After::ExhaustsAfterMarker(delay, order);
    let replaces = After::ReplacesAfterMarker(delay, order);
    if exhaustion {
        [ends, replaces]
    } else {
        [replaces, ends]
    }
}

/// Runs a reboot and requires the first verdict; only `unclear` repeats.
async fn expect_reboot(script: Script, verdict: Verdict, label: &str) -> Arc<World> {
    let world = World::new(vec![script]);
    let (reports, _) = run(&world, Case::Reboot).await;
    assert_eq!(
        reports.first().map(|report| report.verdict),
        Some(verdict),
        "{label}: {reports:?}"
    );
    let runs = if verdict == Verdict::Unclear { 3 } else { 1 };
    assert_eq!(reports.len(), runs, "{label}: {reports:?}");
    assert!(
        verdict == Verdict::Pass || reports.iter().all(|report| report.verdict != Verdict::Pass),
        "{label}: {reports:?}"
    );
    world
}

/// Passing control: deliveries happen at the scripted instant, before or after
/// a timer of the same instant registered on receipt of the marker.
#[tokio::test(start_paused = true)]
async fn horizon_timing_control() {
    for delay in [HORIZON, PAST] {
        for order in [Order::Before, Order::After] {
            let [exhausts, replaces] = paired(true, delay, order);
            for after in [exhausts, replaces] {
                let world = World::new(vec![Script {
                    held_fresh: Some((ms(48_100), delay, order)),
                    ..at_horizon(1, Entry::LateThird(1_500, delay, order), after)
                }]);
                let mut observed = world
                    .observe_attempts()
                    .unwrap_or_else(|| panic!("observations"));
                let mut stream = world.start_stream();
                let _child = world.start_reboot();
                loop {
                    let event = stream.events.recv().await;
                    if event.is_none_or(|event| event.state == TalosProbeState::Stale) {
                        break;
                    }
                }
                let marker = Instant::now();
                let cutoff = sleep_until(marker + HORIZON);
                tokio::pin!(cutoff);
                std::future::poll_fn(|context| {
                    let _ = std::future::Future::poll(cutoff.as_mut(), context);
                    std::task::Poll::Ready(())
                })
                .await;
                sleep_until(marker + secs(49)).await;
                let mut probe = world.start_probe();
                sleep_until(marker + ms(51_998)).await;
                assert!(probe.try_recv().is_err(), "nothing is delivered early");
                assert!(stream.events.try_recv().is_err());
                assert!(stream.end.try_recv().is_err());
                cutoff.await;

                let early = order == Order::Before && delay == HORIZON;
                let third = std::iter::from_fn(|| observed.try_recv().ok())
                    .filter(|seen| {
                        matches!(seen, Observed::AttemptStarted { started, .. }
                            if started.0 == marker + ms(1_500))
                    })
                    .count();
                assert_eq!(third, usize::from(early), "{delay:?} {order:?}");
                assert_eq!(probe.try_recv().is_ok(), early, "{delay:?} {order:?}");
                let replaced = std::iter::from_fn(|| stream.events.try_recv().ok()).count();
                let exhausted = stream.end.try_recv().is_ok();
                assert_eq!(replaced == 1 || exhausted, early, "{delay:?} {order:?}");
                if !early {
                    match after {
                        After::ReplacesAfterMarker(..) => {
                            assert!(stream.events.recv().await.is_some());
                        }
                        _ => assert!((&mut stream.end).await.is_ok()),
                    }
                    assert_eq!(marker.elapsed(), delay, "{order:?}");
                    assert_eq!(probe.await.map(|probe| probe.fresh), Ok(true));
                    assert!(observed.recv().await.is_some());
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_reboot_horizon_is_52_seconds_after_the_marker() {
    for marker in MARKERS {
        for (exhaustion, log) in [(true, SPENT), (false, OPEN)] {
            for order in [Order::Before, Order::After] {
                let [matching, other] = paired(exhaustion, HORIZON, order);
                for (after, verdict) in [(matching, Verdict::Pass), (other, Verdict::Failed)] {
                    let script = at_horizon(marker, Entry::Attempts(log), after);
                    let label = format!("marker {marker} {order:?} exhaustion {exhaustion}");
                    expect_reboot(script, verdict, &label).await;
                }
            }
            let [late, _] = paired(exhaustion, PAST, Order::Before);
            for after in [late, After::Nothing] {
                let script = at_horizon(marker, Entry::Attempts(log), after);
                let label = format!("marker {marker} late or missing result");
                expect_reboot(script, Verdict::Failed, &label).await;
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn evidence_counts_through_the_horizon_and_not_after() {
    for marker in MARKERS {
        for order in [Order::Before, Order::After] {
            for (delay, counts) in [(HORIZON, true), (PAST, false)] {
                for (exhaustion, third, log) in [(true, 1_500, SPENT), (false, 31_500, LATER)] {
                    // The third attempt's observation arrives at the limit.
                    for (index, after) in
                        paired(exhaustion, secs(43), order).into_iter().enumerate()
                    {
                        let script =
                            at_horizon(marker, Entry::LateThird(third, delay, order), after);
                        let verdict = match (counts, index) {
                            (false, _) => Verdict::Unclear,
                            (true, 0) => Verdict::Pass,
                            (true, _) => Verdict::Failed,
                        };
                        let label = format!("attempt {marker} {order:?} {delay:?}");
                        expect_reboot(script, verdict, &label).await;
                    }
                    // The first fresh reply arrives at the limit.
                    for (index, after) in
                        paired(exhaustion, secs(43), order).into_iter().enumerate()
                    {
                        let script = Script {
                            held_fresh: Some((ms(48_100), delay, order)),
                            ..at_horizon(marker, Entry::Attempts(log), after)
                        };
                        let verdict = match (counts, index) {
                            (false, _) => Verdict::Unclear,
                            (true, 0) => Verdict::Pass,
                            (true, _) => Verdict::Failed,
                        };
                        let label = format!("probe {marker} {order:?} {delay:?}");
                        expect_reboot(script, verdict, &label).await;
                    }
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_early_result_does_not_shorten_collection() {
    let attempt = |marker, after| {
        at_horizon(
            marker,
            Entry::LateThird(1_500, HORIZON, Order::After),
            after,
        )
    };
    let probe = |marker, after| Script {
        held_fresh: Some((ms(48_100), HORIZON, Order::After)),
        ..at_horizon(marker, Entry::Attempts(SPENT), after)
    };
    for marker in MARKERS {
        for result in [secs(5), HORIZON] {
            for (index, after) in paired(true, result, Order::Before).into_iter().enumerate() {
                let verdict = if index == 0 {
                    Verdict::Pass
                } else {
                    Verdict::Failed
                };
                for script in [attempt(marker, after), probe(marker, after)] {
                    let label = format!("marker {marker} result {result:?}");
                    let world = expect_reboot(script, verdict, &label).await;
                    let sent = world.times(Call::Reboot)[0] + secs(marker);
                    let late = world
                        .times(Call::Probe)
                        .into_iter()
                        .find(|&at| at >= sent + secs(47) && at < sent + secs(52))
                        .unwrap_or_else(|| panic!("{label}: no probe near the limit"));
                    assert!(world.times(Call::ShutdownStream)[0] >= late, "{label}");
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn cleanup_probes_are_never_reboot_evidence() {
    for marker in MARKERS {
        for (exhaustion, log) in [(true, SPENT), (false, OPEN)] {
            // A further outage that only cleanup can see changes nothing.
            let matching_then_other = paired(exhaustion, secs(43), Order::Before);
            for (after, verdict) in matching_then_other
                .into_iter()
                .zip([Verdict::Pass, Verdict::Failed])
            {
                let script = Script {
                    second_outage: Some((secs(marker + 53), secs(marker + 60))),
                    child_exit: Some(secs(marker) + ms(53_500)),
                    ..at_horizon(marker, Entry::Attempts(log), after)
                };
                let label = format!("further outage, marker {marker}");
                let world = expect_reboot(script, verdict, &label).await;
                let reboot = world.times(Call::Reboot)[0];
                assert!(
                    lock(&world.state).probes.iter().any(|&(at, fresh)| !fresh
                        && at >= reboot + secs(marker + 53)
                        && at < reboot + secs(marker + 60)),
                    "{label}: cleanup must have seen it"
                );
            }
            // A first fresh snapshot that only cleanup can see is no recovery.
            for after in matching_then_other {
                let script = Script {
                    down: secs(marker + 55),
                    ..at_horizon(marker, Entry::Attempts(log), after)
                };
                let label = format!("late recovery, marker {marker}");
                expect_reboot(script, Verdict::Unclear, &label).await;
            }
        }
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

// ---------------------------------------------------------------------------
// Teardown (rows 19 to 23) and the total limit (row 24)
// ---------------------------------------------------------------------------

/// A valid recovery: the replacement arrives 33 s after the marker.
fn recovery() -> Script {
    reboot(OPEN, After::ReplacesAt(secs(34)))
}

fn torn(teardown: Teardown, script: Script) -> Script {
    Script { teardown, ..script }
}

/// Passing control: the fake alone delays, ends and closes as scripted.
#[tokio::test(start_paused = true)]
async fn teardown_script_control() {
    // A delayed shutdown, its repeat, and a lost receipt.
    for (receipt, confirmed, took) in [
        (Receipt::After(ms(5_900)), true, ms(5_900)),
        (Receipt::Lost, false, secs(3)),
    ] {
        let delayed = Teardown {
            receipt: Some((Duration::ZERO, receipt)),
            ..Teardown::default()
        };
        let world = World::new(vec![torn(delayed, recovery())]);
        let _stream = world.start_stream();
        lock(&world.state).marker = Some(Instant::now());
        let asked = Instant::now();
        let first = world.shutdown_probe();
        assert_eq!(world.shutdown_probe().await, Ok(()), "a repeat confirms");
        let _probe = world.start_probe();
        assert_eq!(lock(&world.state).seen.probes_while_open, 1);
        assert_eq!(first.await.is_ok(), confirmed);
        assert_eq!(asked.elapsed(), took);
    }

    // Projections, the failed wait and the open standard error.
    let teardown = Teardown {
        fillers: 3,
        late_projection: Some(Order::After),
        wait: Wait::Fails,
        tail: Some(Some(ms(990))),
        ..Teardown::default()
    };
    let world = World::new(vec![torn(teardown, recovery())]);
    let mut stream = world.start_stream();
    let mut child = world.start_reboot();
    let start = Instant::now();
    assert!(child.exited.await.is_err());
    assert_eq!(start.elapsed(), secs(60));
    let mut stderr = Vec::new();
    assert!(child.stderr.read_to_end(&mut stderr).await.is_ok());
    assert_eq!(start.elapsed(), secs(60) + ms(990));
    assert_eq!(lock(&world.state).seen.reader_done, Some(Instant::now()));
    let events = std::iter::from_fn(|| stream.events.try_recv().ok()).collect::<Vec<_>>();
    let sequences = events
        .iter()
        .map(|event| event.sequence.as_str())
        .collect::<Vec<_>>();
    assert_eq!(sequences, ["0", "1", "2", "3", "4", "4", "5", "6"]);
    let never = Teardown {
        wait: Wait::Nonzero,
        tail: Some(None),
        ..Teardown::default()
    };
    let world = World::new(vec![torn(never, recovery())]);
    let _stream = world.start_stream();
    let child = world.start_reboot();
    assert_eq!(child.exited.await, Ok(false));
    assert_eq!(lock(&world.state).seen.reader_done, None);
    drop(child.stderr);
    assert_eq!(lock(&world.state).seen.reader_done, Some(Instant::now()));

    // The ends of a stream.
    let timed = Teardown {
        release: Some(Release::Ends(Finish::Clean, secs(5), Order::Before)),
        ..Teardown::default()
    };
    let world = World::new(vec![torn(timed, recovery())]);
    let stream = world.start_stream();
    let asked = Instant::now();
    assert!(world.stop_stream());
    assert_eq!(stream.end.await, Ok(End::Clean));
    assert_eq!(asked.elapsed(), secs(5));
    let silent = Teardown {
        release: Some(Release::Silent),
        ..Teardown::default()
    };
    let world = World::new(vec![torn(silent, recovery())]);
    let mut stream = world.start_stream();
    assert!(world.stop_stream());
    sleep(secs(60)).await;
    assert_eq!(
        stream.end.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    );
    let early = Teardown {
        early_end: Some(Finish::Natural),
        ..Teardown::default()
    };
    let world = World::new(vec![torn(early, recovery())]);
    let stream = world.start_stream();
    let _child = world.start_reboot();
    let start = Instant::now();
    assert_eq!(stream.end.await, Ok(End::StreamComplete));
    assert_eq!(start.elapsed(), secs(1) + PAST);
    assert!(!world.stop_stream());
}

#[tokio::test(start_paused = true)]
async fn a_probe_shutdown_in_flight_at_the_cutoff_keeps_its_receipt() {
    for (receipt, confirmed) in [
        (Receipt::After(ms(5_900)), true),
        (Receipt::After(ms(6_100)), false),
        (Receipt::Lost, false),
    ] {
        let delayed = Teardown {
            receipt: Some((secs(50), receipt)),
            ..Teardown::default()
        };
        let world = World::new(vec![torn(delayed, exhausting_reboot())]);
        let (report, _) = one(&world, Case::Reboot).await;
        let (requested, overlapped) = {
            let state = lock(&world.state);
            (state.seen.requested, state.seen.probes_while_open)
        };
        let requested = requested.unwrap_or_else(|| panic!("{receipt:?}: no delayed shutdown"));
        let cutoff = world.times(Call::Reboot)[0] + secs(1) + HORIZON;
        assert!(
            (cutoff - secs(2)..=cutoff - ms(1_900)).contains(&requested),
            "{receipt:?}: requested about 2 s before the cutoff"
        );
        assert_eq!(
            world.count(Call::ShutdownProbe),
            world.count(Call::Probe),
            "{receipt:?}: one shutdown request per probe"
        );
        assert_eq!(overlapped, 0, "{receipt:?}");
        if confirmed {
            assert_clean(&report, Verdict::Pass);
        } else {
            assert_unresolved(&report, Cause::ProbeShutdownTimeout);
            assert!(
                world.times(Call::Probe).iter().all(|&at| at <= requested),
                "{receipt:?}: no later probe"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_projection_after_the_cutoff_is_not_charged_to_the_limit() {
    // The initial snapshot, the changed stage, the marker and the replacement
    // make four projections.
    for (fillers, verdict) in [(260, Verdict::Pass), (261, Verdict::Failed)] {
        for order in [Order::Before, Order::After] {
            let teardown = Teardown {
                fillers,
                late_projection: Some(order),
                ..Teardown::default()
            };
            let world = World::new(vec![torn(teardown, recovery())]);
            let (report, _) = one(&world, Case::Reboot).await;
            assert_clean(&report, verdict);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_recovered_stream_passes_only_when_released() {
    let (baseline, _) = one(&World::new(vec![recovery()]), Case::Reboot).await;
    assert_clean(&baseline, Verdict::Pass);
    let measured = baseline.millis.get("interrupt_to_marker").copied();
    assert!(measured.is_some(), "{baseline:?}");

    let ends = |finished, after, order| Teardown {
        release: Some(Release::Ends(finished, after, order)),
        ..Teardown::default()
    };
    let answered = |on_stop| Script {
        on_stop,
        ..recovery()
    };
    let mut cases = Vec::new();
    for finished in [Finish::Clean, Finish::Cancelled] {
        for order in [Order::Before, Order::After] {
            for (after, cause) in [(secs(5), Cause::None), (ms(5_001), Cause::BadResult)] {
                let script = torn(ends(finished, after, order), recovery());
                let label = format!("{finished:?} {order:?} {after:?}");
                cases.push((label, script, cause, 1));
            }
        }
    }
    let silent = Teardown {
        release: Some(Release::Silent),
        ..Teardown::default()
    };
    cases.push((
        "no end".to_owned(),
        torn(silent, recovery()),
        Cause::BadResult,
        1,
    ));
    for (label, on_stop, cause) in [
        ("crossed error", OnStop::Errors, Cause::BadResult),
        ("crossed natural end", OnStop::Completes, Cause::BadResult),
        ("rejected stop", OnStop::Rejects, Cause::ActionFailed),
    ] {
        cases.push((label.to_owned(), answered(on_stop), cause, 1));
    }
    for finished in [
        Finish::Clean,
        Finish::Cancelled,
        Finish::Natural,
        Finish::Error,
    ] {
        let early = Teardown {
            early_end: Some(finished),
            ..Teardown::default()
        };
        let label = format!("already ended {finished:?}");
        cases.push((label, torn(early, recovery()), Cause::ActionFailed, 0));
    }
    for (label, script, cause, stops) in cases {
        let world = World::new(vec![script]);
        let (report, _) = one(&world, Case::Reboot).await;
        let (verdict, stage) = if cause == Cause::None {
            (Verdict::Pass, Stage::Judge)
        } else {
            (Verdict::Failed, Stage::Work)
        };
        assert_eq!(
            (report.verdict, report.cause, report.stage),
            (verdict, cause, stage),
            "{label}: {report:?}"
        );
        assert_eq!(report.cleanup.state, CleanupState::Resolved, "{label}");
        assert_eq!(
            report.millis.get("interrupt_to_marker").copied(),
            measured,
            "{label}: the evidence times stay"
        );
        assert_eq!(world.count(Call::StopStream), stops, "{label}");
        assert_eq!(world.count(Call::ShutdownStream), 1, "{label}");
    }

    // Unclear evidence does not repeat when its release fails.
    for (on_stop, release, cause) in [
        (OnStop::Rejects, None, Cause::ActionFailed),
        (OnStop::Cancels, Some(Release::Silent), Cause::BadResult),
    ] {
        let teardown = Teardown {
            release,
            ..Teardown::default()
        };
        let world = World::new(vec![Script {
            on_stop,
            teardown,
            ..reboot(SHORT, After::ReplacesAt(secs(34)))
        }]);
        let (report, _) = one(&world, Case::Reboot).await;
        assert_eq!(
            (report.verdict, report.cause, report.stage),
            (Verdict::Failed, cause, Stage::Work),
            "{report:?}"
        );
        assert_eq!(world.count(Call::Reboot), 1);
    }

    // A release does not replace the shutdown of the service.
    let world = World::new(vec![Script {
        stream_shutdown_hangs: true,
        ..recovery()
    }]);
    let (report, _) = one(&world, Case::Reboot).await;
    assert_unresolved(&report, Cause::StreamShutdownTimeout);
    assert_eq!(world.count(Call::StopStream), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_wait_is_not_an_observed_exit() {
    for wait in [Wait::Succeeds, Wait::Nonzero, Wait::Fails] {
        let teardown = Teardown {
            wait,
            ..Teardown::default()
        };
        let world = World::new(vec![torn(teardown, exhausting_reboot())]);
        let (report, _) = one(&world, Case::Reboot).await;
        let exit = world.times(Call::Reboot)[0] + secs(60);
        let checked = world.times(Call::Probe).iter().any(|&at| at >= exit);
        match wait {
            Wait::Succeeds => {
                assert_clean(&report, Verdict::Pass);
                assert!(checked, "the running check follows");
            }
            Wait::Nonzero => {
                assert_unresolved(&report, Cause::RebootFailed);
                assert!(checked, "the running check follows");
            }
            Wait::Fails => {
                assert_unresolved(&report, Cause::RebootClientRunning);
                assert!(!report.cleanup.failures.contains(&Cause::RebootFailed));
                assert!(!checked, "no running check starts");
            }
        }
    }

    // A wait that failed before the stop does not show a running reboot.
    let world = World::new(vec![Script {
        child_exit: Some(ms(1_100)),
        teardown: Teardown {
            wait: Wait::Fails,
            ..Teardown::default()
        },
        ..cancel()
    }]);
    let (report, _) = one(&world, Case::Cancellation).await;
    assert_eq!(report.verdict, Verdict::Failed, "{report:?}");
    assert_unresolved(&report, Cause::RebootClientRunning);
    assert_eq!(
        world.count(Call::StopStream),
        0,
        "a lost wait does not allow the stop"
    );

    for (waited, sent) in [
        (Ok(true), Some(true)),
        (Ok(false), Some(false)),
        (Err(std::io::Error::other("scripted wait failure")), None),
    ] {
        let (sender, receiver) = oneshot::channel();
        report_exit(waited, sender);
        assert_eq!(receiver.await.ok(), sent);
    }
}

#[tokio::test(start_paused = true)]
async fn the_stderr_drain_ends_one_second_after_the_exit() {
    for wait in [Wait::Succeeds, Wait::Nonzero] {
        for tail in [Some(ms(990)), Some(ms(1_010)), None] {
            let teardown = Teardown {
                wait,
                tail: Some(tail),
                ..Teardown::default()
            };
            // The child exits long before the work ends.
            let world = World::new(vec![Script {
                child_exit: Some(secs(10)),
                teardown,
                ..exhausting_reboot()
            }]);
            let (report, _) = one(&world, Case::Reboot).await;
            for _ in 0..4 {
                tokio::task::yield_now().await;
            }
            let label = format!("{wait:?} {tail:?}");
            if wait == Wait::Succeeds && tail == Some(ms(990)) {
                assert_clean(&report, Verdict::Pass);
            } else {
                assert_unresolved(&report, Cause::RebootFailed);
            }
            let (exit, done) = {
                let state = lock(&world.state);
                (state.seen.exit_at, state.seen.reader_done)
            };
            let drained = exit
                .zip(done)
                .map(|(exit, done)| done.saturating_duration_since(exit));
            assert!(
                drained.is_some_and(|after| (ms(990)..=ms(1_010)).contains(&after)),
                "{label}: the reader ended {drained:?} after the exit"
            );
        }
    }
}

/// Runs a case as if the first run had started `elapsed` ago.
async fn run_after(world: &Arc<World>, case: Case, elapsed: Duration) -> Vec<RunReport> {
    let started = Instant::now();
    tokio::time::advance(elapsed).await;
    assert_eq!(started.elapsed(), elapsed);
    run_case_from(Arc::clone(world) as _, case, started).await
}

#[tokio::test(start_paused = true)]
async fn a_run_starts_only_with_600_seconds_left() {
    let world = World::new(vec![exhausting_reboot()]);
    let reports = run_after(&world, Case::Reboot, secs(1_200)).await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_clean(&reports[0], Verdict::Pass);
    assert_eq!(world.count(Call::Reboot), 1);

    for case in [
        Case::StallExhaustion,
        Case::StallResume,
        Case::Idle,
        Case::Reboot,
        Case::Cancellation,
    ] {
        let world = World::new(vec![exhausting_reboot()]);
        let reports = run_after(&world, case, secs(1_200) + ms(1)).await;
        assert_eq!(reports.len(), 1, "{reports:?}");
        let report = &reports[0];
        assert_clean(report, Verdict::Failed);
        assert_eq!(
            (report.case, report.run, report.stage, report.cause),
            (case, 1, Stage::Preflight, Cause::WorkTimeout)
        );
        assert!(report.millis.is_empty(), "{report:?}");
        assert!(lock(&world.state).calls.is_empty(), "no action is allowed");
    }

    // Two unclear runs of about a minute each leave no room for a third.
    let world = World::new(vec![
        unclear_reboot(),
        unclear_reboot(),
        exhausting_reboot(),
    ]);
    let reports = run_after(&world, Case::Reboot, secs(1_110)).await;
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert_eq!(world.count(Call::Reboot), 2);
    assert_eq!(world.count(Call::Stream), 2);
    assert_eq!(
        (reports[0].run, reports[0].verdict),
        (1, Verdict::Unclear),
        "{reports:?}"
    );
    let last = &reports[1];
    assert_clean(last, Verdict::Failed);
    assert_eq!(
        (last.run, last.stage, last.cause),
        (2, Stage::Judge, Cause::UnclearOutage)
    );
    assert!(last.millis.contains_key("interrupt_to_marker"), "{last:?}");
}

// ---------------------------------------------------------------------------
// Boundaries across the cutoff, cleanup and ownership of the wait
// ---------------------------------------------------------------------------

/// The last failed probe starts 51 s after the marker; the first fresh reply
/// arrives at exactly 52 s.
fn fresh_at_the_cutoff(after: After) -> Script {
    Script {
        down: secs(53),
        after,
        ..exhausting_reboot()
    }
}

#[tokio::test(start_paused = true)]
async fn a_fresh_reply_at_the_cutoff_still_counts() {
    for (after, verdict) in [
        (After::Exhausts(secs(41)), Verdict::Pass),
        (After::ReplacesAt(secs(34)), Verdict::Failed),
    ] {
        let world = World::new(vec![fresh_at_the_cutoff(after)]);
        let (reports, _) = run(&world, Case::Reboot).await;
        let cutoff = world.times(Call::Reboot)[0] + secs(1) + HORIZON;
        let probes = lock(&world.state).probes.clone();
        assert!(
            probes.contains(&(cutoff - secs(1), false)) && probes.contains(&(cutoff, true)),
            "the script must put the replies at 51 s and 52 s"
        );
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert_clean(&reports[0], verdict);
    }

    // A reply 1 ms later is no evidence.
    for order in [Order::Before, Order::After] {
        let script = Script {
            held_fresh: Some((secs(52), PAST, order)),
            ..fresh_at_the_cutoff(After::Exhausts(secs(41)))
        };
        expect_reboot(script, Verdict::Unclear, &format!("late reply {order:?}")).await;
    }
}

#[tokio::test(start_paused = true)]
async fn probe_starts_stay_one_second_apart_across_the_cutoff() {
    // The child exits long before the work ends, so cleanup probes right after it.
    let world = World::new(vec![Script {
        child_exit: Some(secs(10)),
        ..exhausting_reboot()
    }]);
    let (report, _) = one(&world, Case::Reboot).await;
    assert_clean(&report, Verdict::Pass);
    let cutoff = world.times(Call::Reboot)[0] + secs(1) + HORIZON;
    let probes = world.times(Call::Probe);
    assert!(
        probes.last().is_some_and(|&at| at > cutoff),
        "cleanup starts its own probe"
    );
    for pair in probes.windows(2) {
        assert!(
            pair[1] - pair[0] >= secs(1),
            "probes {:?} apart, the later one {:?} after the cutoff",
            pair[1] - pair[0],
            pair[1].saturating_duration_since(cutoff)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_release_does_not_delay_the_shutdown_confirmation() {
    for (receipt, confirmed) in [
        (Receipt::After(ms(5_900)), true),
        (Receipt::After(ms(6_100)), false),
        (Receipt::Lost, false),
    ] {
        for order in [Order::Before, Order::After] {
            let teardown = Teardown {
                receipt: Some((secs(50), receipt)),
                release: Some(Release::Ends(Finish::Clean, secs(5), order)),
                ..Teardown::default()
            };
            let world = World::new(vec![torn(teardown, recovery())]);
            let (report, _) = one(&world, Case::Reboot).await;
            assert!(
                lock(&world.state).seen.requested.is_some(),
                "{receipt:?}: no delayed shutdown"
            );
            assert_eq!(world.count(Call::StopStream), 1);
            assert_eq!(
                world.count(Call::ShutdownProbe),
                world.count(Call::Probe),
                "{receipt:?} {order:?}: one shutdown request per probe"
            );
            if confirmed {
                assert_clean(&report, Verdict::Pass);
            } else {
                assert_unresolved(&report, Cause::ProbeShutdownTimeout);
            }
        }
    }
}

/// Passing control: the synthetic wait never returns, and its witness reports
/// the drop.
#[tokio::test(start_paused = true)]
async fn dormant_witness_control() {
    let (wait, dropped) = dormant();
    let waiting = tokio::spawn(wait);
    sleep(secs(600)).await;
    assert!(!waiting.is_finished() && !was_dropped(&dropped));
    waiting.abort();
    assert!(waiting.await.is_err_and(|error| error.is_cancelled()));
    assert!(was_dropped(&dropped));
}

#[tokio::test(start_paused = true)]
async fn a_dormant_wait_ends_with_its_receiver() {
    let (wait, dropped) = dormant();
    let (sender, receiver) = oneshot::channel();
    let waiter = tokio::spawn(watch_exit(wait, sender));
    sleep(secs(600)).await;
    assert!(
        !waiter.is_finished() && !was_dropped(&dropped),
        "a wait is kept while its receiver lives"
    );
    drop(receiver);
    let ended = tokio::time::timeout(secs(1), waiter).await;
    assert!(matches!(ended, Ok(Ok(()))), "{ended:?}");
    assert!(was_dropped(&dropped));

    for (waited, sent) in [
        (Ok(true), Some(true)),
        (Ok(false), Some(false)),
        (Err(std::io::Error::other("scripted wait failure")), None),
    ] {
        let (sender, receiver) = oneshot::channel();
        watch_exit(std::future::ready(waited), sender).await;
        assert_eq!(receiver.await.ok(), sent);
    }
}

fn dormant_reboot() -> Script {
    let teardown = Teardown {
        dormant: true,
        ..Teardown::default()
    };
    torn(teardown, exhausting_reboot())
}

/// Requires that the watcher of the run ended normally and dropped its wait.
async fn assert_waiter_ended(world: &World) {
    let waiter = lock(&world.state).seen.waiter.take();
    let (waiter, dropped) = waiter.unwrap_or_else(|| panic!("no dormant wait was started"));
    let ended = tokio::time::timeout(secs(1), waiter).await;
    assert!(matches!(ended, Ok(Ok(()))), "the watcher: {ended:?}");
    assert!(was_dropped(&dropped));
}

#[tokio::test(start_paused = true)]
async fn a_dormant_wait_does_not_outlive_its_run() {
    // The reap limit passes: unresolved, and the watcher ends with the run.
    let world = World::new(vec![dormant_reboot()]);
    let (report, elapsed) = one(&world, Case::Reboot).await;
    assert_waiter_ended(&world).await;
    assert_unresolved(&report, Cause::RebootClientRunning);
    assert!(elapsed >= secs(300), "{elapsed:?}");

    // The owner is dropped while the work runs.
    let world = World::new(vec![dormant_reboot()]);
    let running = Arc::clone(&world);
    let task = tokio::spawn(async move { run(&running, Case::Reboot).await });
    sleep(secs(10)).await;
    assert!(
        lock(&world.state)
            .seen
            .waiter
            .as_ref()
            .is_some_and(|(waiter, _)| !waiter.is_finished()),
        "the watcher waits while its owner lives"
    );
    task.abort();
    assert!(task.await.is_err_and(|error| error.is_cancelled()));
    assert_waiter_ended(&world).await;
}

/// The live adapter cannot run here, so its source is checked: it must hand its
/// child's wait to [`watch_exit`].
#[test]
fn the_live_adapter_waits_through_the_watched_path() {
    let source = include_str!("../talos_fixture.rs");
    let adapter = source
        .split_once("fn start_reboot(&self) -> ownership::RebootChild {")
        .and_then(|(_, rest)| rest.split_once("\n    }\n"))
        .map(|(body, _)| body.split_whitespace().collect::<String>());
    let adapter = adapter.unwrap_or_else(|| panic!("the live adapter starts the reboot"));
    assert!(
        adapter.contains("ownership::watch_exit(") && adapter.contains("child.wait()"),
        "the wait is not watched"
    );
}

// ---------------------------------------------------------------------------
// Probe spacing across repeated runs
// ---------------------------------------------------------------------------

/// Requires three runs of one case, probes on both sides of each new run and at
/// least one second between any two probe starts.
#[track_caller]
fn assert_spaced_over_runs(world: &World, reports: &[RunReport], third: Verdict) {
    let verdicts = reports
        .iter()
        .map(|report| (report.run, report.verdict, report.cleanup.state))
        .collect::<Vec<_>>();
    assert_eq!(
        verdicts,
        [
            (1, Verdict::Unclear, CleanupState::Resolved),
            (2, Verdict::Unclear, CleanupState::Resolved),
            (3, third, CleanupState::Resolved),
        ]
    );
    assert_eq!(world.count(Call::Reboot), 3);
    let streams = world.times(Call::Stream);
    let probes = world.times(Call::Probe);
    for &run in &streams[1..] {
        assert!(
            probes.iter().any(|&at| at < run) && probes.iter().any(|&at| at >= run),
            "probes on both sides of the new run"
        );
    }
    for pair in probes.windows(2) {
        assert!(
            pair[1] - pair[0] >= secs(1),
            "probes {:?} apart; new runs at {:?} after the first probe, the later probe at {:?}",
            pair[1] - pair[0],
            streams[1..]
                .iter()
                .map(|&run| run - probes[0])
                .collect::<Vec<_>>(),
            pair[1] - probes[0]
        );
    }
}

/// Two `unclear` runs and then each kind of third run, with a child that exits
/// this many seconds after its reboot.
async fn repeats_stay_spaced(exit: u64) {
    for (last, verdict) in [
        (unclear_reboot(), Verdict::Failed),
        (exhausting_reboot(), Verdict::Pass),
    ] {
        let runs = [unclear_reboot(), unclear_reboot(), last]
            .map(|script| Script {
                child_exit: Some(secs(exit)),
                ..script
            })
            .to_vec();
        let world = World::new(runs);
        let (reports, _) = run(&world, Case::Reboot).await;
        assert_spaced_over_runs(&world, &reports, verdict);
    }
}

/// The child exits after the work ends.
#[tokio::test(start_paused = true)]
async fn probe_starts_stay_one_second_apart_across_repeated_runs() {
    repeats_stay_spaced(60).await;
}

/// The child exits long before the work ends.
#[tokio::test(start_paused = true)]
async fn an_early_exit_keeps_probe_starts_apart_across_repeated_runs() {
    repeats_stay_spaced(10).await;
}

/// Passing control: a cleanup that takes a second or more after its last probe
/// already separates the runs.
#[tokio::test(start_paused = true)]
async fn a_slow_cleanup_already_separates_repeated_runs() {
    for confirmed in [secs(1), ms(1_500)] {
        // The first shutdown requested after the cutoff is the cleanup probe's.
        let teardown = Teardown {
            receipt: Some((secs(58), Receipt::After(confirmed))),
            ..Teardown::default()
        };
        let world = World::new(vec![torn(teardown, unclear_reboot())]);
        let (reports, _) = run(&world, Case::Reboot).await;
        assert_spaced_over_runs(&world, &reports, Verdict::Failed);
    }
}
