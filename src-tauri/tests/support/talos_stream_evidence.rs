//! Evidence rules for the live Talos stream cases (#40).
//!
//! Every function here is pure: it judges stamped events and observations and
//! never performs an action. Times are offsets from one case-local origin. Only
//! [`Verdict::Pass`] is a pass. Signatures and types are the locked contract of
//! `talos_stream_contract.rs`; the bodies are fillable.

use std::{collections::BTreeMap, time::Duration};

use bronzepilot::contracts::TalosProbeEventDto;
use serde::Serialize;

/// Most events one stream may contribute; more fails the judgement.
pub const MAX_EVENTS: usize = 264;

/// Result of one judged run.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The evidence meets the criterion.
    Pass,
    /// A time fell outside the expected window and needs a written explanation.
    Review,
    /// A required observation does not exist.
    Pending,
    /// The evidence contradicts the criterion.
    Failed,
}

/// One projection and the time the harness received it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Received {
    /// Receipt time.
    pub at: Duration,
    /// The projection as delivered.
    pub event: TalosProbeEventDto,
}

/// How a stream ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum End {
    /// The stream reported that it was cancelled.
    Cancelled,
    /// A success that does not say which kind of end it was.
    Clean,
    /// A terminal error with its application code.
    Failed(String),
}

/// A stream end and when it completed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ended {
    /// Completion time.
    pub at: Duration,
    /// Kind of end.
    pub end: End,
}

/// Everything received from one stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timeline<'a> {
    /// Session that owns the stream.
    pub session_id: &'a str,
    /// Events in receipt order.
    pub events: &'a [Received],
    /// The end, if the stream ended.
    pub end: Option<&'a Ended>,
}

/// A verdict with its measured whole milliseconds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Judged {
    /// The verdict.
    pub verdict: Verdict,
    /// Measurements by name: `marker`, `terminal` and `replacement` count from
    /// the last current projection before the stale marker (`replacement` from
    /// the resume), `interrupt_to_marker` from the interrupting action.
    pub millis: BTreeMap<String, u64>,
}

/// Judges a suspension held until the reconnect budget is exhausted.
pub fn judge_exhaustion(_stream: Timeline<'_>, _interrupted_at: Duration) -> Judged {
    panic!("unfilled #40: judge_exhaustion")
}

/// Judges a suspension that was resumed after the stale marker. The
/// replacement is due within 20 seconds of `resumed_at`.
pub fn judge_resume(
    _stream: Timeline<'_>,
    _interrupted_at: Duration,
    _resumed_at: Duration,
) -> Judged {
    panic!("unfilled #40: judge_resume")
}

/// Judges an undisturbed stream observed until `observed_until`, before any
/// stop. A pass needs 45 seconds without a delivery.
pub fn judge_idle(_stream: Timeline<'_>, _observed_until: Duration) -> Verdict {
    panic!("unfilled #40: judge_idle")
}
