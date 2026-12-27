//! Bounded supervision of the two fixture socket commands.
//!
//! One command at a time, closed standard input, a bounded aggregate of
//! standard output and error, one time limit including pipe handling and one
//! bounded attempt to end and reap. An end is certain only when the command
//! could not start or exited by itself within its limit with complete output.

use super::ownership::Failure;
use std::{
    cell::Cell,
    fmt,
    io::{self, Write},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use bronzepilot::kubernetes::KubernetesSessionStore;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    time::timeout,
};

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
    /// non-zero status and complete output.
    Failed,
    /// Anything else. Its effect, and any descendant, is unknown.
    Uncertain,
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

/// Whether the reader's dispatch gate was closed when the latch was reported.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ReaderCutoff {
    /// Cancellation returned `Ok(true)` for the named watch: the gate is closed.
    Closed,
    /// Anything else. Final for the run, also when a later join succeeds.
    Unproved,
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
    /// harness stopped its own dispatch and cancelled the watch once, with the
    /// result of that call, and before any await or attempt to end or reap the
    /// command. A panic here propagates only after the single reap attempt and
    /// the reader join. Never called for a certain end.
    pub(super) latched: &'a dyn Fn(ReaderCutoff),
    /// The deadline report of a stuck join. Called once, five seconds after the
    /// join of the reader's session began, only while that join is still
    /// pending, with the socket command step and an unresolved cause. The same
    /// join stays owned and awaited afterwards and dispatch stays closed.
    pub(super) overdue: &'a dyn Fn(&Failure),
}

/// Supervises one spawn result. `on_uncertain` runs once, as soon as the end is
/// uncertain and before any attempt to end or reap the child. An unwind from
/// the callback resumes after the bounded reap attempt.
pub(super) async fn supervise<C: ChildProcess>(
    spawned: io::Result<C>,
    limits: CommandLimits,
    on_uncertain: impl FnOnce(),
) -> CommandOutcome {
    let Ok(mut child) = spawned else {
        return CommandOutcome::Failed;
    };
    let remaining = Cell::new(limits.output);
    let end = timeout(limits.run, async {
        let mut pipes = child.take_output().into_iter();
        let stdout = pipes.next();
        let stderr = pipes.next();
        if pipes.next().is_some() {
            return Err(io::Error::other("unexpected command pipes"));
        }
        let exit = async {
            let status = child.wait().await?;
            status
                .code()
                .ok_or_else(|| io::Error::other("abnormal command exit"))
        };
        let (code, output, _) = tokio::try_join!(
            exit,
            read_pipe(stdout, &remaining, true),
            read_pipe(stderr, &remaining, false),
        )?;
        Ok::<_, io::Error>((code, output))
    })
    .await;
    match end {
        Ok(Ok((0, output))) => CommandOutcome::Completed(output),
        Ok(Ok(_)) => CommandOutcome::Failed,
        _ => {
            let latch = catch_unwind(AssertUnwindSafe(on_uncertain));
            let _ = child.start_kill();
            let _ = timeout(limits.reap, child.wait()).await;
            if let Err(payload) = latch {
                resume_unwind(payload);
            }
            CommandOutcome::Uncertain
        }
    }
}

async fn read_pipe(
    pipe: Option<Box<dyn AsyncRead + Unpin>>,
    remaining: &Cell<usize>,
    retain: bool,
) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    if let Some(mut pipe) = pipe {
        let mut buffer = [0; 8192];
        loop {
            let cap = remaining.get().saturating_add(1).min(buffer.len());
            let count = pipe.read(&mut buffer[..cap]).await?;
            if count == 0 {
                break;
            }
            let left = remaining
                .get()
                .checked_sub(count)
                .ok_or_else(|| io::Error::other("command output limit exceeded"))?;
            remaining.set(left);
            if retain {
                output.extend_from_slice(&buffer[..count]);
            }
        }
    }
    Ok(output)
}

impl ChildProcess for Child {
    fn take_output(&mut self) -> Vec<Box<dyn AsyncRead + Unpin>> {
        let stdout = self
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn AsyncRead + Unpin>);
        let stderr = self
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn AsyncRead + Unpin>);
        stdout.into_iter().chain(stderr).collect()
    }

    async fn wait(&mut self) -> io::Result<ExitStatus> {
        Child::wait(self).await
    }

    fn start_kill(&mut self) -> io::Result<()> {
        Child::start_kill(self)
    }
}

/// Closes standard input, captures both pipes, spawns and supervises.
pub(super) async fn run_command(
    mut command: Command,
    limits: CommandLimits,
    on_uncertain: impl FnOnce(),
) -> CommandOutcome {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false)
        .spawn();
    supervise(child, limits, on_uncertain).await
}

/// Reports an overdue local join and retains the same future until it completes.
pub(super) async fn retain_join<F: Future>(
    limit: Duration,
    join: F,
    overdue: impl FnOnce(),
) -> F::Output {
    tokio::pin!(join);
    match timeout(limit, join.as_mut()).await {
        Ok(result) => result,
        Err(_) => {
            overdue();
            join.await
        }
    }
}

/// Reports an unresolved or overdue step without unwinding a retained join.
pub(super) fn report(message: fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}
