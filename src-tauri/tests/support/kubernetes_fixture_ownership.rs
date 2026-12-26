//! UID-anchored setup and cleanup of the fixture objects.
//!
//! Every created object is recorded with kind, name and UID. Before any delete
//! the harness reads the namespace, the named objects and one Pod page (limit
//! 500); any ambiguity means no further delete. Every delete carries a UID
//! precondition. A create or delete in flight is never dropped.
//!
//! Contract stub: the implementer fills the functions.

use std::{fmt, time::Duration};

use tokio::sync::watch;

use super::admission::AdmittedFixture;

/// Time limits of one run.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// Setup and checks, tested before each create and during waits.
    pub(super) setup: Duration,
    /// The whole cleanup.
    pub(super) cleanup: Duration,
    /// Share of the cleanup that may wait for the namespace to disappear.
    pub(super) namespace_gone: Duration,
}

impl Limits {
    /// The limits of a live run.
    pub(super) const LIVE: Self = Self {
        setup: Duration::from_secs(300),
        cleanup: Duration::from_secs(120),
        namespace_gone: Duration::from_secs(60),
    };
}

/// Limits and the cancellation signal (`true` cancels) of one run.
pub(super) struct RunControl {
    /// Time limits.
    pub(super) limits: Limits,
    /// Cancellation, honoured between requests and during waits.
    pub(super) cancel: watch::Receiver<bool>,
}

/// The step that failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    NamespaceCheck,
    CreateNamespace,
    CreateServiceAccount,
    CreateRole,
    CreateRoleBinding,
    CreatePod,
    RequestToken,
    Check,
    Preflight,
    UpdateWatchPod,
    DeletePod,
    DeleteRoleBinding,
    DeleteRole,
    DeleteServiceAccount,
    DeleteNamespace,
    NamespaceGone,
}

/// Why it failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Cause {
    /// The server definitely refused the request.
    Refused,
    /// A delete precondition no longer matched.
    Conflict,
    /// No answer; the effect is unknown.
    ResponseLost,
    /// A read showed a replaced, unknown or incomplete set of objects.
    OwnershipChanged,
    /// The namespace existed before the run.
    Existing,
    /// A time limit expired.
    DeadlineExpired,
    /// The run was cancelled.
    Cancelled,
    /// The caller's check failed.
    Failed,
    /// Contract stub only.
    Unfilled,
}

/// One failure by step name, without server text, UIDs or credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Failure {
    /// Failing step.
    pub(super) step: Step,
    /// Cause category.
    pub(super) cause: Cause,
}

/// Both failures of one run and what it left behind.
#[derive(Debug)]
pub(super) struct RunFailure {
    /// First failure of setup or checks.
    pub(super) run: Option<Failure>,
    /// Failure of cleanup.
    pub(super) cleanup: Option<Failure>,
    /// `Kind/name` of every object that may remain.
    pub(super) remaining: Vec<String>,
}

impl fmt::Display for RunFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "fixture run failed: run={:?}, cleanup={:?}, remaining={:?}",
            self.run, self.cleanup, self.remaining
        )
    }
}

/// The two Pod names of the watch case.
#[derive(Clone, Copy, Debug)]
pub(super) enum WatchPod {
    /// `watch-probe-primary`.
    Primary,
    /// `watch-probe-resumed`.
    Resumed,
}

/// The created fixture as the caller's check sees it.
#[expect(dead_code, reason = "contract stub: run_owned does not build it yet")]
pub(super) struct OwnedFixture {
    reader_token: String,
}

impl OwnedFixture {
    /// The short-lived reader token. Sensitive: never print it.
    pub(super) fn reader_token(&self) -> &str {
        ""
    }

    /// Runs a wait under the setup limit and the cancellation signal. Only for
    /// waits: a create or delete must never be passed here.
    pub(super) async fn wait<T>(&self, _future: impl Future<Output = T>) -> Result<T, Failure> {
        Err(unfilled(Step::Check))
    }

    /// Removes the 201 list Pods, after the read-only ownership check.
    pub(super) async fn remove_list_pods(&mut self) -> Result<(), Failure> {
        Err(unfilled(Step::DeletePod))
    }

    /// Creates and records one watch Pod and returns its UID.
    pub(super) async fn create_watch_pod(&mut self, _pod: WatchPod) -> Result<String, Failure> {
        Err(unfilled(Step::CreatePod))
    }

    /// Sets the Pod's phase to `Running`, only while it has the recorded UID.
    pub(super) async fn mark_watch_pod_running(&mut self, _pod: WatchPod) -> Result<(), Failure> {
        Err(unfilled(Step::UpdateWatchPod))
    }

    /// Deletes one watch Pod, after the read-only ownership check.
    pub(super) async fn delete_watch_pod(&mut self, _pod: WatchPod) -> Result<(), Failure> {
        Err(unfilled(Step::DeletePod))
    }
}

fn unfilled(step: Step) -> Failure {
    Failure {
        step,
        cause: Cause::Unfilled,
    }
}

/// Creates the fixture, runs `check` and cleans up, also after a failure, an
/// expired limit, a cancellation or a panic of the check.
///
/// # Errors
///
/// Returns both the run and the cleanup failure.
pub(super) async fn run_owned<C>(
    _fixture: AdmittedFixture,
    _control: RunControl,
    _check: C,
) -> Result<(), RunFailure>
where
    C: AsyncFnOnce(&mut OwnedFixture) -> Result<(), Failure>,
{
    Err(RunFailure {
        run: Some(unfilled(Step::NamespaceCheck)),
        cleanup: None,
        remaining: Vec::new(),
    })
}
