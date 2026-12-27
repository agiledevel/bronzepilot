//! UID-anchored setup and cleanup of the fixture objects.
//!
//! Every created object is recorded with kind, name and UID. Before any delete
//! the harness reads the namespace, the named objects and one Pod page (limit
//! 500); any ambiguity means no further delete. Every delete carries a UID
//! precondition. A create or delete in flight is never dropped.

use std::{
    collections::BTreeMap,
    fmt,
    future::pending,
    io::{self, Write},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    time::Duration,
};

use futures_util::FutureExt;
use k8s_openapi::api::{
    authentication::v1::{TokenRequest, TokenRequestSpec},
    core::v1::{Container, Namespace, Pod, PodSpec, PodStatus, ServiceAccount},
    rbac::v1::{PolicyRule, Role, RoleBinding, RoleRef, Subject},
};
use kube::{
    Api, Client, Resource,
    api::{DeleteParams, GetParams, ListParams, ObjectMeta, PostParams, Preconditions},
    core::{ListMeta, NamespaceResourceScope, Request, TypeMeta},
};
use serde::de::DeserializeOwned;
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout_at},
};
use zeroize::Zeroizing;

use super::{
    EXPECTED_NAMESPACE, EXPECTED_POD_COUNT, EXPECTED_POD_PREFIX, EXPECTED_ROLE,
    EXPECTED_ROLE_BINDING, EXPECTED_SERVICE_ACCOUNT, RESUMED_WATCH_POD_NAME, WATCH_POD_NAME,
    admission::AdmittedFixture,
    command::{
        CommandLimits, CommandOutcome, ReaderCutoff, ReaderWatch, report, retain_join, run_command,
    },
    f4::{
        self, Client as F4Client, CountReporter, TerminalOutcome, Transport, TransportError,
        UnresolvedLifecycle,
    },
    f4_gate::count_rows,
    request::{FixtureRequest, REQUEST_LIMIT, RequestError, decode, request},
};

const POD_PAGE_LIMIT: u32 = 500;
const MAX_OWNED_OBJECTS: usize = EXPECTED_POD_COUNT + 6;

/// One Pod page with required type metadata, list metadata, and an item array.
#[derive(serde::Deserialize)]
struct PodPage {
    #[serde(flatten)]
    types: TypeMeta,
    metadata: ListMeta,
    items: Vec<Pod>,
}

/// Time limits of one run.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// Setup and checks, tested before each create and during waits.
    pub(super) setup: Duration,
    /// The whole cleanup.
    pub(super) cleanup: Duration,
    /// Share of the cleanup that may wait for the namespace to disappear.
    pub(super) namespace_gone: Duration,
    /// Absolute limit of one create, delete, status update or token request,
    /// from dispatch through the response body.
    pub(super) request: Duration,
}

impl Limits {
    /// The limits of a live run.
    pub(super) const LIVE: Self = Self {
        setup: Duration::from_secs(300),
        cleanup: Duration::from_secs(120),
        namespace_gone: Duration::from_secs(60),
        request: REQUEST_LIMIT,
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
    SocketCommand,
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
    /// A command ended uncertainly; nothing further was sent.
    Unresolved,
}

/// One failure by step name, without server text, UIDs or credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Failure {
    /// Failing step.
    pub(super) step: Step,
    /// Cause category.
    pub(super) cause: Cause,
}

impl Failure {
    fn new(step: Step, cause: Cause) -> Self {
        Self { step, cause }
    }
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

impl WatchPod {
    fn name(self) -> &'static str {
        match self {
            Self::Primary => WATCH_POD_NAME,
            Self::Resumed => RESUMED_WATCH_POD_NAME,
        }
    }
}

struct Record {
    // Missing until a create response establishes ownership or a refusal removes the entry.
    uid: Option<String>,
    // Keep the UID for final preflight. A replacement must not be deleted with the namespace.
    delete_answered: bool,
}

/// The created fixture as the caller's check sees it.
pub(super) struct OwnedFixture {
    client: Client,
    records: BTreeMap<(String, String), Record>,
    reader_token: Zeroizing<String>,
    deadline: Instant,
    cancel: Option<watch::Receiver<bool>>,
    stopped: Option<Failure>,
    request_limit: Duration,
}

struct F4Cutoff<'a, 'r, L, T> {
    reader: &'a ReaderWatch<'r>,
    lifecycle: &'a mut L,
    transport: &'a mut T,
    panic: Option<Box<dyn std::any::Any + Send>>,
}

impl<L: UnresolvedLifecycle, T: Transport> UnresolvedLifecycle for F4Cutoff<'_, '_, L, T> {
    type Join = L::Join;

    fn stop_and_cutoff(&mut self, session: &str, subscription: &str) -> ReaderCutoff {
        let cutoff = self.lifecycle.stop_and_cutoff(session, subscription);
        self.panic = catch_unwind(AssertUnwindSafe(|| (self.reader.latched)(cutoff))).err();
        cutoff
    }

    fn escalate(&mut self, cutoff: ReaderCutoff) {
        self.lifecycle.escalate(cutoff);
        (self.reader.overdue)(&Failure::new(Step::SocketCommand, Cause::Unresolved));
    }

    fn emit_evidence(&mut self, record: f4::EvidenceRecord) -> Result<(), ()> {
        self.lifecycle.emit_evidence(record)
    }

    fn evidence_lost(&mut self) {
        self.lifecycle.evidence_lost();
    }

    fn begin_join(&mut self, session: &str) -> Self::Join {
        // Closure may itself supply request EOF. Publish cutoff first so the
        // private supervisor can observe it before any dispatch on that EOF.
        self.transport.close();
        self.lifecycle.begin_join(session)
    }
}

impl OwnedFixture {
    /// The short-lived reader token. Sensitive: never print it.
    pub(super) fn reader_token(&self) -> &str {
        &self.reader_token
    }

    /// Runs a wait under the setup limit and the cancellation signal. Only for
    /// waits: a create or delete must never be passed here.
    pub(super) async fn wait<T>(&self, future: impl Future<Output = T>) -> Result<T, Failure> {
        self.wait_step(Step::Check, future).await
    }

    /// Runs the socket inspection and, only when it shows an active socket, the
    /// reset. After an uncertain end it cancels and joins the reader's watch and
    /// session and sends no further request.
    ///
    /// The reader cutoff can be established by cancellation at its transport
    /// gate. A later local join cannot establish an earlier cutoff.
    pub(super) async fn interrupt_sockets(
        &mut self,
        inspect: tokio::process::Command,
        reset: tokio::process::Command,
        limits: CommandLimits,
        reader: ReaderWatch<'_>,
    ) -> Result<(), Failure> {
        let mut record_count = |count: &str| {
            let mut output = io::stderr().lock();
            writeln!(output, "Fixture established socket count: {count}")
                .and_then(|()| output.flush())
                .map_err(|_| ())
        };
        self.interrupt_sockets_recording(inspect, reset, limits, reader, &mut record_count)
            .await
    }

    /// Records the count from a completed inspection before permitting a reset.
    /// Command settlement and uncertain reader shutdown stay in the same path.
    pub(super) async fn interrupt_sockets_recording(
        &mut self,
        inspect: tokio::process::Command,
        reset: tokio::process::Command,
        limits: CommandLimits,
        reader: ReaderWatch<'_>,
        report_count: &mut dyn FnMut(&str) -> Result<(), ()>,
    ) -> Result<(), Failure> {
        let failed = || Failure::new(Step::SocketCommand, Cause::Failed);
        let output = self.socket_command(inspect, limits, &reader).await?;
        let count = count_rows(&output).map_err(|_| failed())?;
        report_count(&count.to_string()).map_err(|()| failed())?;
        if count == 0 {
            return Err(failed());
        }
        self.socket_command(reset, limits, &reader).await?;
        Ok(())
    }

    /// Runs the one connection-scoped exchange under the owned fixture gate.
    /// A possible reset with unproved settlement stops this fixture permanently.
    pub(super) async fn interrupt_sockets_f4<T, R, L>(
        &mut self,
        client: &mut F4Client<T>,
        limits: CommandLimits,
        reader: ReaderWatch<'_>,
        reporter: &mut R,
        lifecycle: &mut L,
    ) -> Result<(), Failure>
    where
        T: Transport,
        R: CountReporter,
        L: UnresolvedLifecycle,
    {
        let step = Step::SocketCommand;
        self.checkpoint(step)?;
        let failed = || Failure::new(step, Cause::Failed);
        lifecycle.reserve_evidence(2, 96).map_err(|()| failed())?;
        self.checkpoint(step)?;
        let inspection_start = Instant::now();
        // The helper measures from confirmed inspection completion. Without a
        // timestamp in COUNTED, the harness uses the earlier send-side bound.
        let receipt_deadline = self.deadline.min(inspection_start + f4::RECEIPT_LIMIT);
        let inspected = AssertUnwindSafe(self.wait_step_until(
            step,
            inspection_start + limits.run,
            client.inspect(),
        ))
        .catch_unwind()
        .await;
        let (count, commit) = match inspected {
            Ok(Ok(Ok(value))) => value,
            Ok(Ok(Err(TransportError::Refused))) => {
                client.transport.close();
                return Err(failed());
            }
            _ => {
                return Err(self
                    .settle_f4_failure(client, &reader, lifecycle, None)
                    .await);
            }
        };
        let counted = count.to_string();
        let reporting = AssertUnwindSafe(self.wait_step_until(
            step,
            receipt_deadline,
            reporter.record(&counted),
        ))
        .catch_unwind()
        .await;
        match reporting {
            Ok(Ok(Ok(()))) if count != 0 => {}
            outcome => {
                client.transport.close();
                reporter.cancel_and_join().await;
                return match outcome {
                    Err(payload) => resume_unwind(payload),
                    Ok(Err(failure)) => Err(failure),
                    Ok(Ok(_)) => Err(failed()),
                };
            }
        }
        let guard = f4::DispatchGuard {
            deadline: receipt_deadline,
            cancel: self.cancel.clone(),
        };
        let exchange = AssertUnwindSafe(async {
            match self
                .wait_step_until(
                    step,
                    receipt_deadline,
                    client.transport.send_commit(&commit, &guard),
                )
                .await
            {
                Ok(Ok(())) => {}
                // A transport is allowed to give a definite refusal only when it
                // can prove non-start, independently of write or EOF failure.
                Ok(Err(TransportError::Refused)) => return Err(TransportError::Refused),
                _ => return Err(TransportError::Unresolved),
            }
            let terminal = self
                .wait_step_until(
                    step,
                    (Instant::now() + f4::RECEIPT_LIMIT.min(limits.run)).min(guard.deadline),
                    client.transport.finish(&guard),
                )
                .await
                .map_err(|_| TransportError::Unresolved)??;
            f4::terminal_outcome(terminal)
        })
        .catch_unwind()
        .await;
        match exchange {
            Ok(Ok(TerminalOutcome::Settled)) => {
                client.transport.close();
                return Ok(());
            }
            Ok(Ok(TerminalOutcome::ProvedNonStart) | Err(TransportError::Refused)) => {
                client.transport.close();
                return Err(failed());
            }
            _ => {}
        }
        Err(self
            .settle_f4_failure(client, &reader, lifecycle, exchange.err())
            .await)
    }

    async fn settle_f4_failure<T: Transport, L: UnresolvedLifecycle>(
        &mut self,
        client: &mut F4Client<T>,
        reader: &ReaderWatch<'_>,
        lifecycle: &mut L,
        panic: Option<Box<dyn std::any::Any + Send>>,
    ) -> Failure {
        let unresolved = Failure::new(Step::SocketCommand, Cause::Unresolved);
        self.stopped = Some(unresolved);
        let mut cutoff = F4Cutoff {
            reader,
            lifecycle,
            transport: &mut client.transport,
            panic: None,
        };
        let _ = f4::settle_unresolved(&mut cutoff, reader.session_id, reader.subscription_id).await;
        if let Some(payload) = panic.or(cutoff.panic) {
            resume_unwind(payload);
        }
        unresolved
    }

    async fn socket_command(
        &mut self,
        command: tokio::process::Command,
        limits: CommandLimits,
        reader: &ReaderWatch<'_>,
    ) -> Result<Vec<u8>, Failure> {
        let step = Step::SocketCommand;
        self.checkpoint(step)?;
        let unresolved = Failure::new(step, Cause::Unresolved);
        let outcome = AssertUnwindSafe(run_command(command, limits, || {
            self.stopped = Some(unresolved);
            let cancelled = reader
                .sessions
                .cancel_pod_watch(reader.session_id, reader.subscription_id);
            let cutoff = if matches!(cancelled, Ok(true)) {
                ReaderCutoff::Closed
            } else {
                ReaderCutoff::Unproved
            };
            (reader.latched)(cutoff);
        }))
        .catch_unwind()
        .await;
        let mut panic = match outcome {
            Ok(CommandOutcome::Uncertain) => None,
            Err(payload) => Some(payload),
            Ok(certain) => {
                self.checkpoint(step)?;
                return match certain {
                    CommandOutcome::Completed(output) => Ok(output),
                    _ => Err(Failure::new(step, Cause::Failed)),
                };
            }
        };
        let joined = retain_join(
            Duration::from_secs(5),
            reader.sessions.close(reader.session_id),
            || {
                let overdue = catch_unwind(AssertUnwindSafe(|| (reader.overdue)(&unresolved)));
                if panic.is_none() {
                    panic = overdue.err();
                }
            },
        )
        .await;
        match joined {
            Ok(true) => {}
            Ok(false) => report(format_args!("Reader session absent. Join unproved.")),
            Err(error) => report(format_args!(
                "Reader session close failed ({error}). Join unproved."
            )),
        }
        if let Some(payload) = panic {
            resume_unwind(payload);
        }
        Err(unresolved)
    }

    /// Lists only kind and names from the in-memory ownership ledger.
    pub(super) fn remaining_names(&self) -> Vec<String> {
        self.records
            .keys()
            .map(|(kind, name)| format!("{kind}/{name}"))
            .collect()
    }

    /// Reports an overdue reader join under the setup limit and keeps waiting
    /// on the owned future. The deadline never detaches a session task.
    pub(super) async fn join_reader<T>(&self, join: impl Future<Output = T>) -> Result<T, Failure> {
        let mut overdue = false;
        let result = retain_join(
            self.deadline.saturating_duration_since(Instant::now()),
            join,
            || {
                overdue = true;
                report(format_args!(
                    "Fixture reader join overdue. Operator escalation required."
                ));
            },
        )
        .await;
        if overdue {
            return Err(Failure::new(Step::Check, Cause::DeadlineExpired));
        }
        self.checkpoint(Step::Check)?;
        Ok(result)
    }

    /// Removes the 201 list Pods, after the read-only ownership check.
    pub(super) async fn remove_list_pods(&mut self) -> Result<(), Failure> {
        self.preflight().await?;
        self.remove_pods(true).await
    }

    /// Creates and records one watch Pod and returns its UID.
    pub(super) async fn create_watch_pod(&mut self, pod: WatchPod) -> Result<String, Failure> {
        self.require_namespace(Step::CreatePod).await?;
        self.create(&self.api(), probe_pod(pod.name(), false), Step::CreatePod)
            .await
    }

    /// Sets the Pod's phase to `Running`, only while it has the recorded UID.
    pub(super) async fn mark_watch_pod_running(&mut self, pod: WatchPod) -> Result<(), Failure> {
        let step = Step::UpdateWatchPod;
        let pods = self.api::<Pod>();
        let observed = async {
            self.require_namespace(step).await?;
            let current = self
                .read_named(&pods, pod.name(), step)
                .await?
                .ok_or(Failure::new(step, Cause::OwnershipChanged))?;
            self.verify_observed(&current, pod.name(), step)?;
            if current
                .meta()
                .resource_version
                .as_deref()
                .is_none_or(str::is_empty)
            {
                return Err(Failure::new(step, Cause::OwnershipChanged));
            }
            Ok(current)
        }
        .await;
        let mut current = self.guard_deletes(observed)?;
        current.status = Some(PodStatus {
            phase: Some("Running".to_owned()),
            ..Default::default()
        });
        self.checkpoint(step)?;
        // The fetched UID and resourceVersion travel with the update.
        let body = encode(&current, step)?;
        let write = Request::new(pods.resource_url()).replace_subresource(
            "status",
            pod.name(),
            &PostParams::default(),
            body,
        );
        let result = self
            .send(write, step)
            .await
            .and_then(|body| decode::<Pod>(&body).map_err(|error| request_failure(step, error)));
        self.guard_deletes(result)?;
        self.checkpoint(step)
    }

    /// Deletes one watch Pod, after the read-only ownership check.
    pub(super) async fn delete_watch_pod(&mut self, pod: WatchPod) -> Result<(), Failure> {
        self.preflight().await?;
        self.delete(&self.api::<Pod>(), pod.name(), Step::DeletePod, None)
            .await
    }

    fn api<K>(&self) -> Api<K>
    where
        K: Resource<DynamicType = (), Scope = NamespaceResourceScope>,
    {
        Api::namespaced(self.client.clone(), EXPECTED_NAMESPACE)
    }

    fn checkpoint(&self, step: Step) -> Result<(), Failure> {
        if let Some(stopped) = self.stopped {
            return Err(stopped);
        }
        if self.cancel.as_ref().is_some_and(|cancel| *cancel.borrow()) {
            return Err(Failure::new(step, Cause::Cancelled));
        }
        if Instant::now() >= self.deadline {
            return Err(Failure::new(step, Cause::DeadlineExpired));
        }
        Ok(())
    }

    async fn wait_step<T>(
        &self,
        step: Step,
        future: impl Future<Output = T>,
    ) -> Result<T, Failure> {
        self.wait_step_inner(step, self.deadline, future).await
    }

    async fn wait_step_until<T>(
        &self,
        step: Step,
        deadline: Instant,
        future: impl Future<Output = T>,
    ) -> Result<T, Failure> {
        self.checkpoint(step)?;
        let deadline = self.deadline.min(deadline);
        if Instant::now() >= deadline {
            return Err(Failure::new(step, Cause::DeadlineExpired));
        }
        let result = self.wait_step_inner(step, deadline, future).await?;
        self.checkpoint(step)?;
        if Instant::now() >= deadline {
            return Err(Failure::new(step, Cause::DeadlineExpired));
        }
        Ok(result)
    }

    async fn wait_step_inner<T>(
        &self,
        step: Step,
        deadline: Instant,
        future: impl Future<Output = T>,
    ) -> Result<T, Failure> {
        self.checkpoint(step)?;
        let wait = timeout_at(deadline, future);
        let result = if let Some(mut cancel) = self.cancel.clone() {
            tokio::select! {
                biased;
                () = async {
                    if cancel.wait_for(|requested| *requested).await.is_err() {
                        pending().await
                    }
                } => return Err(Failure::new(step, Cause::Cancelled)),
                result = wait => result,
            }
        } else {
            wait.await
        };
        result.map_err(|_| Failure::new(step, Cause::DeadlineExpired))
    }

    async fn send(&self, input: FixtureRequest, step: Step) -> Result<Zeroizing<Vec<u8>>, Failure> {
        request(&self.client, input, self.request_limit)
            .await
            .map_err(|error| request_failure(step, error))
    }

    async fn read_named<K: Resource + DeserializeOwned>(
        &self,
        api: &Api<K>,
        name: &str,
        step: Step,
    ) -> Result<Option<K>, Failure> {
        let input = Request::new(api.resource_url()).get(name, &GetParams::default());
        match self
            .wait_step(step, request(&self.client, input, self.request_limit))
            .await?
        {
            Ok(body) => decode(&body)
                .map(Some)
                .map_err(|error| request_failure(step, error)),
            Err(RequestError::Status(404)) => Ok(None),
            Err(error) => Err(request_failure(step, error)),
        }
    }

    async fn create<K>(&mut self, api: &Api<K>, object: K, step: Step) -> Result<String, Failure>
    where
        K: Resource<DynamicType = ()> + Clone + fmt::Debug + DeserializeOwned + serde::Serialize,
    {
        self.checkpoint(step)?;
        let name = object
            .meta()
            .name
            .as_deref()
            .ok_or(Failure::new(step, Cause::Failed))?;
        let key = object_key::<K>(name);
        match self.records.get(&key) {
            Some(record) if !record.delete_answered => {
                return Err(Failure::new(step, Cause::OwnershipChanged));
            }
            None if self.records.len() >= MAX_OWNED_OBJECTS => {
                return Err(Failure::new(step, Cause::Failed));
            }
            _ => {}
        }
        let write =
            Request::new(api.resource_url()).create(&PostParams::default(), encode(&object, step)?);
        let previous = self.records.insert(
            key.clone(),
            Record {
                uid: None,
                delete_answered: false,
            },
        );
        let created = self
            .send(write, step)
            .await
            .and_then(|body| decode::<K>(&body).map_err(|error| request_failure(step, error)));
        let uid = match created.and_then(|created| {
            created
                .meta()
                .uid
                .as_ref()
                .filter(|uid| {
                    !uid.is_empty()
                        && uid.len() <= 64
                        && created.meta().name.as_deref() == Some(name)
                })
                .cloned()
                .ok_or(Failure::new(step, Cause::ResponseLost))
        }) {
            Ok(uid) => uid,
            Err(failure) => {
                if failure.cause == Cause::ResponseLost {
                    self.stopped = Some(failure);
                } else if let Some(previous) = previous {
                    self.records.insert(key, previous);
                } else {
                    self.records.remove(&key);
                }
                return Err(failure);
            }
        };
        self.records.insert(
            key,
            Record {
                uid: Some(uid.clone()),
                delete_answered: false,
            },
        );
        self.checkpoint(step)?;
        Ok(uid.clone())
    }

    async fn delete<K>(
        &mut self,
        api: &Api<K>,
        name: &str,
        step: Step,
        grace: Option<u32>,
    ) -> Result<(), Failure>
    where
        K: Resource<DynamicType = ()> + Clone + fmt::Debug + DeserializeOwned,
    {
        self.checkpoint(step)?;
        let key = object_key::<K>(name);
        let Some(record) = self.records.get(&key) else {
            return Ok(());
        };
        if record.delete_answered {
            return Ok(());
        }
        let uid = record
            .uid
            .clone()
            .ok_or(Failure::new(step, Cause::OwnershipChanged))?;
        let params = DeleteParams {
            grace_period_seconds: grace,
            preconditions: Some(Preconditions {
                uid: Some(uid),
                ..Default::default()
            }),
            ..Default::default()
        };
        let write = Request::new(api.resource_url()).delete(name, &params);
        match request(&self.client, write, self.request_limit).await {
            Ok(_) | Err(RequestError::Status(404)) => {}
            Err(error) => {
                let failure = request_failure(step, error);
                self.stopped = Some(failure);
                return Err(failure);
            }
        }
        if let Some(record) = self.records.get_mut(&key) {
            record.delete_answered = true;
        }
        self.checkpoint(step)
    }

    fn verify_observed<K: Resource<DynamicType = ()>>(
        &self,
        object: &K,
        name: &str,
        step: Step,
    ) -> Result<(), Failure> {
        let expected = self
            .records
            .get(&object_key::<K>(name))
            .and_then(|record| record.uid.as_deref());
        if expected.is_some()
            && object.meta().name.as_deref() == Some(name)
            && object.meta().uid.as_deref() == expected
        {
            Ok(())
        } else {
            Err(Failure::new(step, Cause::OwnershipChanged))
        }
    }

    async fn require_namespace(&self, step: Step) -> Result<(), Failure> {
        let namespaces = Api::<Namespace>::all(self.client.clone());
        let namespace = self
            .read_named(&namespaces, EXPECTED_NAMESPACE, step)
            .await?
            .ok_or(Failure::new(step, Cause::OwnershipChanged))?;
        self.verify_observed(&namespace, EXPECTED_NAMESPACE, step)
    }

    async fn verify_named<K>(&self, api: Api<K>, name: &str) -> Result<(), Failure>
    where
        K: Resource<DynamicType = ()> + Clone + fmt::Debug + DeserializeOwned,
    {
        let step = Step::Preflight;
        if let Some(object) = self.read_named(&api, name, step).await? {
            self.verify_observed(&object, name, step)?;
        }
        Ok(())
    }

    async fn scan(&self) -> Result<(), Failure> {
        let step = Step::Preflight;
        if self.records.values().any(|record| record.uid.is_none()) {
            return Err(Failure::new(step, Cause::OwnershipChanged));
        }
        self.require_namespace(step).await?;
        self.verify_named(self.api::<ServiceAccount>(), EXPECTED_SERVICE_ACCOUNT)
            .await?;
        self.verify_named(self.api::<Role>(), EXPECTED_ROLE).await?;
        self.verify_named(self.api::<RoleBinding>(), EXPECTED_ROLE_BINDING)
            .await?;
        let pods = self.api::<Pod>();
        let params = ListParams::default().limit(POD_PAGE_LIMIT);
        let input = Request::new(pods.resource_url()).list(&params);
        let bytes = self.wait_step(step, self.send(input, step)).await??;
        let list: PodPage = decode(&bytes).map_err(|error| request_failure(step, error))?;
        if list.types.api_version != "v1"
            || list.types.kind != "PodList"
            || list
                .metadata
                .resource_version
                .as_deref()
                .is_none_or(str::is_empty)
            || list.items.len() > POD_PAGE_LIMIT as usize
            || list
                .metadata
                .remaining_item_count
                .is_some_and(|count| count != 0)
            || list
                .metadata
                .continue_
                .is_some_and(|token| !token.is_empty())
        {
            return Err(Failure::new(step, Cause::OwnershipChanged));
        }
        for pod in list.items {
            let name = pod
                .meta()
                .name
                .as_deref()
                .ok_or(Failure::new(step, Cause::OwnershipChanged))?;
            self.verify_observed(&pod, name, step)?;
        }
        Ok(())
    }

    async fn preflight(&mut self) -> Result<(), Failure> {
        if let Some(stopped) = self.stopped {
            return Err(stopped);
        }
        let result = self.scan().await;
        self.guard_deletes(result)
    }

    fn guard_deletes<T>(&mut self, result: Result<T, Failure>) -> Result<T, Failure> {
        if let Err(failure) = &result
            && !matches!(failure.cause, Cause::Cancelled | Cause::DeadlineExpired)
        {
            self.stopped = Some(*failure);
        }
        result
    }

    async fn remove_pods(&mut self, list_only: bool) -> Result<(), Failure> {
        let pods = self.api::<Pod>();
        for index in 0..EXPECTED_POD_COUNT {
            self.delete(
                &pods,
                &format!("{EXPECTED_POD_PREFIX}{index:03}"),
                Step::DeletePod,
                Some(0),
            )
            .await?;
        }
        if !list_only {
            for name in [WATCH_POD_NAME, RESUMED_WATCH_POD_NAME] {
                self.delete(&pods, name, Step::DeletePod, Some(0)).await?;
            }
        }
        Ok(())
    }

    async fn setup(&mut self) -> Result<(), Failure> {
        let namespaces = Api::<Namespace>::all(self.client.clone());
        let step = Step::NamespaceCheck;
        if self
            .read_named(&namespaces, EXPECTED_NAMESPACE, step)
            .await?
            .is_some()
        {
            return Err(Failure::new(step, Cause::Existing));
        }
        self.create(
            &namespaces,
            Namespace {
                metadata: named(EXPECTED_NAMESPACE),
                ..Default::default()
            },
            Step::CreateNamespace,
        )
        .await?;
        self.create(
            &self.api(),
            ServiceAccount {
                metadata: named(EXPECTED_SERVICE_ACCOUNT),
                automount_service_account_token: Some(false),
                ..Default::default()
            },
            Step::CreateServiceAccount,
        )
        .await?;
        self.create(
            &self.api(),
            Role {
                metadata: named(EXPECTED_ROLE),
                rules: Some(vec![PolicyRule {
                    api_groups: Some(vec![String::new()]),
                    resources: Some(vec!["pods".to_owned()]),
                    verbs: ["get", "list", "watch"].map(str::to_owned).to_vec(),
                    ..Default::default()
                }]),
            },
            Step::CreateRole,
        )
        .await?;
        self.create(
            &self.api(),
            RoleBinding {
                metadata: named(EXPECTED_ROLE_BINDING),
                role_ref: RoleRef {
                    api_group: Some("rbac.authorization.k8s.io".to_owned()),
                    kind: "Role".to_owned(),
                    name: EXPECTED_ROLE.to_owned(),
                },
                subjects: Some(vec![Subject {
                    kind: "ServiceAccount".to_owned(),
                    name: EXPECTED_SERVICE_ACCOUNT.to_owned(),
                    namespace: Some(EXPECTED_NAMESPACE.to_owned()),
                    ..Default::default()
                }]),
            },
            Step::CreateRoleBinding,
        )
        .await?;
        let pods = self.api();
        for index in 0..EXPECTED_POD_COUNT {
            let name = format!("{EXPECTED_POD_PREFIX}{index:03}");
            self.create(&pods, probe_pod(&name, true), Step::CreatePod)
                .await?;
        }
        let step = Step::RequestToken;
        let request = TokenRequest {
            spec: Some(TokenRequestSpec {
                expiration_seconds: Some(600),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.checkpoint(step)?;
        let write = Request::new(self.api::<ServiceAccount>().resource_url()).create_subresource(
            "token",
            EXPECTED_SERVICE_ACCOUNT,
            &PostParams::default(),
            encode(&request, step)?,
        );
        let body = self.send(write, step).await?;
        let response: TokenRequest = decode(&body).map_err(|error| request_failure(step, error))?;
        self.reader_token = response
            .status
            .and_then(|status| status.token)
            .map(Zeroizing::new)
            .filter(|token| !token.is_empty() && token.len() <= 16 * 1024)
            .ok_or(Failure::new(step, Cause::Failed))?;
        self.checkpoint(step)
    }

    async fn cleanup(&mut self, limits: Limits) -> Result<(), Failure> {
        if self.records.is_empty() {
            return Ok(());
        }
        self.cancel = None;
        self.deadline = Instant::now() + limits.cleanup;
        self.preflight().await?;
        self.remove_pods(false).await?;
        self.delete(
            &self.api::<RoleBinding>(),
            EXPECTED_ROLE_BINDING,
            Step::DeleteRoleBinding,
            None,
        )
        .await?;
        self.delete(&self.api::<Role>(), EXPECTED_ROLE, Step::DeleteRole, None)
            .await?;
        self.delete(
            &self.api::<ServiceAccount>(),
            EXPECTED_SERVICE_ACCOUNT,
            Step::DeleteServiceAccount,
            None,
        )
        .await?;
        // A recreated child would be deleted by the namespace cascade even if its old UID was used above.
        self.preflight().await?;
        self.require_namespace(Step::DeleteNamespace).await?;
        let namespaces = Api::<Namespace>::all(self.client.clone());
        self.delete(&namespaces, EXPECTED_NAMESPACE, Step::DeleteNamespace, None)
            .await?;
        self.deadline = self.deadline.min(Instant::now() + limits.namespace_gone);
        let step = Step::NamespaceGone;
        loop {
            let current = self
                .read_named(&namespaces, EXPECTED_NAMESPACE, step)
                .await?;
            let Some(namespace) = current else {
                self.records.clear();
                return Ok(());
            };
            self.verify_observed(&namespace, EXPECTED_NAMESPACE, step)?;
            self.wait_step(step, sleep(Duration::from_millis(250)))
                .await?;
        }
    }
}

fn object_key<K: Resource<DynamicType = ()>>(name: &str) -> (String, String) {
    (K::kind(&()).into_owned(), name.to_owned())
}

fn request_failure(step: Step, error: RequestError) -> Failure {
    let cause = match error {
        RequestError::Status(409) => Cause::Conflict,
        RequestError::Status(400 | 401 | 403 | 404 | 405 | 413 | 415 | 422 | 429) => Cause::Refused,
        RequestError::NotSent => Cause::Failed,
        _ => Cause::ResponseLost,
    };
    Failure::new(step, cause)
}

fn encode(value: &impl serde::Serialize, step: Step) -> Result<Vec<u8>, Failure> {
    serde_json::to_vec(value).map_err(|_| Failure::new(step, Cause::Failed))
}

fn named(name: &str) -> ObjectMeta {
    ObjectMeta {
        name: Some(name.to_owned()),
        ..Default::default()
    }
}

fn probe_pod(name: &str, list: bool) -> Pod {
    let mut metadata = named(name);
    if list {
        metadata.labels = Some(BTreeMap::from([(
            "app".to_owned(),
            "list-probe".to_owned(),
        )]));
    }
    let probe = if list { "list" } else { "watch" };
    Pod {
        metadata,
        spec: Some(PodSpec {
            automount_service_account_token: Some(false),
            containers: vec![Container {
                name: "pause".to_owned(),
                image: Some(format!("fixture.invalid/bronzepilot-{probe}-probe:never")),
                image_pull_policy: Some("Never".to_owned()),
                ..Default::default()
            }],
            restart_policy: Some("Never".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Creates the fixture, runs `check` and cleans up, also after a failure, an
/// expired limit, a cancellation or a panic of the check.
///
/// # Errors
///
/// Returns both the run and the cleanup failure.
pub(super) async fn run_owned<C>(
    fixture: AdmittedFixture,
    control: RunControl,
    check: C,
) -> Result<(), RunFailure>
where
    C: AsyncFnOnce(&mut OwnedFixture) -> Result<(), Failure>,
{
    let mut owned = OwnedFixture {
        client: fixture.into_client(),
        records: BTreeMap::new(),
        reader_token: Zeroizing::new(String::new()),
        deadline: Instant::now() + control.limits.setup,
        cancel: Some(control.cancel),
        stopped: None,
        request_limit: control.limits.request,
    };
    let (run, panic) = match owned.setup().await {
        Ok(()) => match AssertUnwindSafe(check(&mut owned)).catch_unwind().await {
            Ok(result) => (result.and_then(|()| owned.checkpoint(Step::Check)), None),
            Err(payload) => (Err(Failure::new(Step::Check, Cause::Failed)), Some(payload)),
        },
        Err(failure) => (Err(failure), None),
    };
    let run = owned.stopped.map_or(run, Err);
    let cleanup = owned.cleanup(control.limits).await;
    if run.is_ok() && cleanup.is_ok() {
        Ok(())
    } else {
        let failure = RunFailure {
            run: run.err(),
            cleanup: cleanup.err(),
            remaining: owned.remaining_names(),
        };
        if let Some(payload) = panic {
            report(format_args!("{failure}"));
            resume_unwind(payload);
        }
        Err(failure)
    }
}
