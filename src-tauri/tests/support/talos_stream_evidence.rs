//! Evidence rules for the live Talos stream cases (#40).
//!
//! Every function here is pure: it judges stamped events and observations and
//! never performs an action. Times are offsets from one case-local origin. Only
//! [`Verdict::Pass`] is a pass. Signatures and types are the locked contract of
//! `talos_stream_contract.rs`; the bodies are fillable.

use std::{collections::BTreeMap, time::Duration};

use bronzepilot::contracts::{TalosProbeEventDto, TalosProbeState};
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
pub fn judge_exhaustion(stream: Timeline<'_>, interrupted_at: Duration) -> Judged {
    let mut millis = BTreeMap::new();
    let verdict = (|| {
        let (previous, marker, after) = interruption(stream)?;
        let marker_delay = marker.at.checked_sub(previous.at)?;
        measure(&mut millis, "marker", marker_delay);
        measure(
            &mut millis,
            "interrupt_to_marker",
            marker.at.checked_sub(interrupted_at)?,
        );
        let end = stream.end?;
        let terminal = end.at.checked_sub(previous.at)?;
        measure(&mut millis, "terminal", terminal);
        if !after.is_empty() || end.at < marker.at || !is_unavailable(&end.end) {
            return None;
        }
        Some(
            if marker_delay > Duration::from_secs(50) || terminal > Duration::from_secs(97) {
                Verdict::Failed
            } else if !(Duration::from_secs(30)..=Duration::from_secs(45)).contains(&marker_delay)
                || terminal > Duration::from_secs(92)
            {
                Verdict::Review
            } else {
                Verdict::Pass
            },
        )
    })()
    .unwrap_or(Verdict::Failed);
    Judged { verdict, millis }
}

fn interruption(stream: Timeline<'_>) -> Option<(&Received, &Received, &[Received])> {
    let index = stream
        .events
        .iter()
        .position(|entry| entry.event.state == TalosProbeState::Stale)?;
    let (before, remainder) = stream.events.split_at(index);
    let (marker, after) = remainder.split_first()?;
    let previous = before.last()?;
    if !valid_receipts(stream)
        || !current(stream.session_id, before)
        || marker.event.snapshot
        || marker.event.sequence != previous.event.sequence
        || marker.event.generation != previous.event.generation
    {
        return None;
    }
    Some((previous, marker, after))
}

fn valid_receipts(stream: Timeline<'_>) -> bool {
    stream.events.len() <= MAX_EVENTS
        && stream
            .events
            .iter()
            .all(|entry| entry.event.session_id == stream.session_id)
        && stream
            .events
            .windows(2)
            .all(|pair| pair[0].at <= pair[1].at)
}

pub(super) fn initial(event: &TalosProbeEventDto, session: &str) -> bool {
    event.session_id == session
        && event.state == TalosProbeState::Healthy
        && event.snapshot
        && event.sequence.parse::<u64>().is_ok()
        && event.generation.parse::<u64>().is_ok()
}

fn current(session: &str, events: &[Received]) -> bool {
    let Some((first, rest)) = events.split_first() else {
        return false;
    };
    initial(&first.event, session)
        && rest.iter().all(|entry| {
            entry.event.state == TalosProbeState::Healthy
                && entry.event.generation == first.event.generation
                && entry.event.sequence.parse::<u64>().is_ok()
        })
        && events.windows(2).all(|pair| {
            pair[0].event.sequence.parse::<u64>().ok() < pair[1].event.sequence.parse::<u64>().ok()
        })
}

fn is_unavailable(end: &End) -> bool {
    matches!(end, End::Failed(code) if code == "TALOS_UNAVAILABLE")
}

pub(super) fn measure(millis: &mut BTreeMap<String, u64>, name: &str, duration: Duration) {
    millis.insert(
        name.to_owned(),
        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
    );
}

/// Judges a suspension that was resumed after the stale marker. The
/// replacement is due within 20 seconds of `resumed_at`.
pub fn judge_resume(
    stream: Timeline<'_>,
    interrupted_at: Duration,
    resumed_at: Duration,
) -> Judged {
    let mut millis = BTreeMap::new();
    let verdict = (|| {
        let (previous, marker, after) = interruption(stream)?;
        let marker_delay = marker.at.checked_sub(previous.at)?;
        measure(&mut millis, "marker", marker_delay);
        measure(
            &mut millis,
            "interrupt_to_marker",
            marker.at.checked_sub(interrupted_at)?,
        );
        let [replacement] = after else { return None };
        let recovery = replacement.at.checked_sub(resumed_at)?;
        measure(&mut millis, "replacement", recovery);
        let successor = |before: &str, after: &str| {
            before
                .parse::<u64>()
                .ok()
                .and_then(|value| value.checked_add(1))
                .is_some_and(|next| after.parse::<u64>() == Ok(next))
        };
        if marker.at > resumed_at
            || marker_delay > Duration::from_secs(50)
            || recovery > Duration::from_secs(20)
            || stream.end.is_some()
            || !initial(&replacement.event, stream.session_id)
            || !successor(&previous.event.sequence, &replacement.event.sequence)
            || !successor(&previous.event.generation, &replacement.event.generation)
        {
            return None;
        }
        Some(
            if (Duration::from_secs(30)..=Duration::from_secs(45)).contains(&marker_delay) {
                Verdict::Pass
            } else {
                Verdict::Review
            },
        )
    })()
    .unwrap_or(Verdict::Failed);
    Judged { verdict, millis }
}

/// Judges an undisturbed stream observed until `observed_until`, before any
/// stop. A pass needs 45 seconds without a delivery.
pub fn judge_idle(stream: Timeline<'_>, observed_until: Duration) -> Verdict {
    if stream.end.is_some() || !valid_receipts(stream) || !current(stream.session_id, stream.events)
    {
        return Verdict::Failed;
    }
    match stream
        .events
        .last()
        .and_then(|last| observed_until.checked_sub(last.at))
    {
        Some(silence) if silence >= Duration::from_secs(45) => Verdict::Pass,
        Some(_) => Verdict::Review,
        None => Verdict::Failed,
    }
}
