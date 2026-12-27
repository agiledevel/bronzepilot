//! Bounded supervision of the two fixture socket commands.
//!
//! One command at a time, closed standard input, a bounded aggregate of
//! standard output and error, one time limit including pipe handling and one
//! bounded attempt to end and reap. An end is certain only when the command
//! could not start or exited by itself within its limit with complete output.
//!
//! Contract stub: the implementer fills the functions.

use super::ownership::Failure;
use std::{io, process::ExitStatus, time::Duration};

use bronzepilot::kubernetes::KubernetesSessionStore;
use tokio::{io::AsyncRead, process::Command};

/// Limits of one socket command.
#[derive(Clone, Copy, Debug)]
pub(super) struct CommandLimits {
    /// Runtime, including reading both pipes to their end.
    pub(super) run: Duration,
    /// The single attempt to end and reap after an uncertain end.
    pub(super) reap: Duration,
    /// Standard output and error together, in bytes.
    pub(super) output: usize,
}

impl CommandLimits {
    /// The limits of a live run.
    pub(super) const LIVE: Self = Self {
        run: Duration::from_secs(10),
        reap: Duration::from_secs(5),
        output: 64 * 1024,
    };
}

/// How one command ended.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum CommandOutcome {
    /// Exit status zero and the complete standard output.
    Completed(Vec<u8>),
    /// Certain end without success: not started, or exited by itself with a
    /// non-zero status or more output than allowed.
    Failed,
    /// Anything else. Its effect, and any descendant, is unknown.
    Uncertain,
    /// Contract stub only.
    Unfilled,
}

/// The process operations of one spawned command, injectable for faults.
pub(super) trait ChildProcess {
    /// Takes the captured pipes; standard output first.
    fn take_output(&mut self) -> Vec<Box<dyn AsyncRead + Unpin>>;

    /// Waits for and reaps the child.
    async fn wait(&mut self) -> io::Result<ExitStatus>;

    /// Asks once for the child to end, without added privileges.
    fn start_kill(&mut self) -> io::Result<()>;
}

/// The product watch that must be quiet after an uncertain end.
pub(super) struct ReaderWatch<'a> {
    /// The store that owns the reader session.
    pub(super) sessions: &'a KubernetesSessionStore,
    /// The reader session.
    pub(super) session_id: &'a str,
    /// Its Pod watch.
    pub(super) subscription_id: &'a str,
    /// The latch of an uncertain end. Called once, synchronously, after the
    /// dispatch gate is closed and the watch's cancellation was signalled, and
    /// before any await or attempt to end or reap the command. Never called
    /// for a certain end.
    pub(super) latched: &'a dyn Fn(),
    /// The deadline report of a stuck join. Called once, five seconds after the
    /// join of the reader's session began, only while that join is still
    /// pending, with the socket command step and an unresolved cause. The same
    /// join stays owned and awaited afterwards and dispatch stays closed.
    pub(super) overdue: &'a dyn Fn(&Failure),
}

/// Supervises one spawn result. `on_uncertain` runs once, as soon as the end is
/// uncertain and before any attempt to end or reap the child.
pub(super) async fn supervise<C: ChildProcess>(
    _spawned: io::Result<C>,
    _limits: CommandLimits,
    _on_uncertain: impl FnOnce(),
) -> CommandOutcome {
    CommandOutcome::Unfilled
}

/// Closes standard input, captures both pipes, spawns and supervises.
pub(super) async fn run_command(
    _command: Command,
    _limits: CommandLimits,
    _on_uncertain: impl FnOnce(),
) -> CommandOutcome {
    CommandOutcome::Unfilled
}
