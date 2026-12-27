//! Locked contract for #41: what a cancelled watch may still hand to the transport.
//!
//! A scripted transport sits below the real client, watcher, run loop and
//! session store. It numbers each `call` itself and has separate connect,
//! handoff, receipt, header and body stages that the test releases one by one.
//! The gate neither writes this log nor supplies its numbers.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::{Future, poll_fn},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc as std_mpsc},
    task::{Context, Poll, Waker},
    time::Duration,
};

use bytes::Bytes;
use http::{Request, Response};
use http_body::{Body as HttpBody, Frame};
use k8s_openapi::api::core::v1::Pod;
use kube::{Api, Client, api::ListParams, client::Body};
use secrecy::SecretBox;
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use tower::{BoxError, Service};

use super::{
    KubernetesError, KubernetesSessionStore, MAX_KUBERNETES_WATCHES, PodWatchChange, PodWatchEnd,
    PodWatchReceiver, REQUEST_DEADLINE,
    dispatch_gate::{
        DispatchGate, is_dispatch_busy, is_dispatch_closed, is_dispatch_ungated, scoped,
        watch_stack,
    },
    dispatch_observer::{ObserverEvent, ObserverLog},
    synthetic::{
        RecordedRequest, SyntheticApiserver, SyntheticResponse, build_test_client,
        build_test_watch_client,
    },
    watch::{WATCH_QUEUE_MESSAGES, WatchRun, run_pod_watch},
};
use crate::storage::{CredentialStorageMode, ResolvedCredential};

/// Bound on every wait, so a broken boundary fails instead of hanging.
const WAIT: Duration = Duration::from_secs(5);
/// How long a cancel is given to return while the transport is still inside a step.
const EARLY_RETURN_WINDOW: Duration = Duration::from_millis(200);
const EXPIRED: &str = "{\"type\":\"ERROR\",\"object\":{\"kind\":\"Status\",\"apiVersion\":\"v1\",\"status\":\"Failure\",\"message\":\"expired\",\"reason\":\"Expired\",\"code\":410}}\n";

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// The independent log and its rules.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Eq, PartialEq)]
enum Entry {
    Call {
        id: u64,
        watch: char,
    },
    Poll(u64),
    Handoff(u64),
    Receipt(u64),
    Response(u64),
    Failed(u64),
    Drop(u64),
    /// The transport left a step in which it was deliberately held.
    Left(u64),
    /// The cancelling call returned for one watch, or for all with `None`.
    Cut(Option<char>),
}

/// Applies the rules of every log: nothing is called, polled or handed over
/// after the cut, an attempt is handed over at most once, each receipt matches
/// that earlier handoff and is its only receipt, and each watch holds at most
/// one attempt at any moment.
fn violations(log: &[Entry]) -> Vec<String> {
    let mut found = Vec::new();
    let mut watch_of = BTreeMap::new();
    let mut held = BTreeMap::<char, u64>::new();
    let mut handed = BTreeSet::new();
    let mut received = BTreeSet::new();
    let mut cuts = Vec::new();
    for entry in log {
        let after_cut = |watch: Option<&char>| {
            cuts.iter()
                .any(|cut: &Option<char>| cut.is_none() || cut.as_ref() == watch)
        };
        match entry {
            Entry::Call { id, watch } => {
                watch_of.insert(*id, *watch);
                if after_cut(Some(watch)) {
                    found.push(format!("attempt {id} called after the cut"));
                }
                if let Some(other) = held.insert(*watch, *id) {
                    found.push(format!("attempt {id} called while {other} was held"));
                }
            }
            Entry::Poll(id) if after_cut(watch_of.get(id)) => {
                found.push(format!("attempt {id} polled after the cut"));
            }
            Entry::Handoff(id) => {
                if after_cut(watch_of.get(id)) {
                    found.push(format!("attempt {id} handed over after the cut"));
                }
                if !handed.insert(*id) {
                    found.push(format!("attempt {id} handed over twice"));
                }
            }
            Entry::Receipt(id) => {
                if !handed.contains(id) || !received.insert(*id) {
                    found.push(format!("receipt of {id} matches no earlier handoff"));
                }
            }
            Entry::Response(id) | Entry::Failed(id) | Entry::Drop(id) => {
                held.retain(|_, value| value != id);
            }
            Entry::Cut(watch) => cuts.push(*watch),
            Entry::Poll(_) | Entry::Left(_) => {}
        }
    }
    found
}

fn position(log: &[Entry], wanted: &Entry) -> usize {
    log.iter()
        .position(|entry| entry == wanted)
        .unwrap_or_else(|| panic!("{wanted:?} is missing from {log:?}"))
}

// ---------------------------------------------------------------------------
// The scripted transport.
// ---------------------------------------------------------------------------

/// Holds the transport inside one synchronous step until the test releases it.
struct Latch {
    entered: std_mpsc::Sender<()>,
    release: std_mpsc::Receiver<()>,
}

impl Latch {
    fn hold(self) {
        let _ = self.entered.send(());
        let _ = self.release.recv_timeout(WAIT);
    }
}

fn latch() -> (Latch, std_mpsc::Receiver<()>, std_mpsc::Sender<()>) {
    let (entered, entered_signal) = std_mpsc::channel();
    let (release_signal, release) = std_mpsc::channel();
    (Latch { entered, release }, entered_signal, release_signal)
}

/// How the transport treats one attempt. The default answers at once; a watch
/// stream then stays open until the test ends it.
#[derive(Default)]
struct Plan {
    hold_connect: bool,
    hold_headers: bool,
    hold_body: bool,
    status: Option<u16>,
    next_page: bool,
    fail_connect: bool,
    panic_in_call: bool,
    panic_in_poll: bool,
    block_in_call: Option<Latch>,
    block_in_poll: Option<Latch>,
    /// Holds whichever task drops the response body, inside the drop.
    block_in_body_drop: Option<Latch>,
}

struct Attempt {
    connected: bool,
    answered: bool,
    watch_request: bool,
    waker: Option<Waker>,
    body: Option<mpsc::UnboundedSender<Bytes>>,
    payload: String,
}

#[derive(Default)]
struct ScriptState {
    log: Vec<Entry>,
    plans: VecDeque<Plan>,
    attempts: BTreeMap<u64, Attempt>,
    next: u64,
}

#[derive(Clone, Default)]
struct Script(Arc<Mutex<ScriptState>>);

impl Script {
    fn record(&self, entry: Entry) {
        locked(&self.0).log.push(entry);
    }

    fn log(&self) -> Vec<Entry> {
        locked(&self.0).log.clone()
    }

    fn plan(&self, plan: Plan) {
        locked(&self.0).plans.push_back(plan);
    }

    fn calls(&self) -> Vec<(u64, char)> {
        self.log()
            .iter()
            .filter_map(|entry| match entry {
                Entry::Call { id, watch } => Some((*id, *watch)),
                _ => None,
            })
            .collect()
    }

    fn client(&self, deadline: Duration) -> Client {
        Client::new(watch_stack(Scripted(self.clone()), deadline), "workloads")
    }

    fn wake(&self, id: u64, change: impl FnOnce(&mut Attempt)) {
        let waker = {
            let mut state = locked(&self.0);
            let attempt = state
                .attempts
                .get_mut(&id)
                .unwrap_or_else(|| panic!("attempt {id} was never called"));
            change(attempt);
            attempt.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn connect(&self, id: u64) {
        self.wake(id, |attempt| attempt.connected = true);
    }

    fn receive(&self, id: u64) {
        self.record(Entry::Receipt(id));
    }

    fn send(&self, id: u64, data: &str) {
        self.wake(id, |attempt| {
            if let Some(body) = &attempt.body {
                let _ = body.send(Bytes::from(data.to_owned()));
            }
        });
    }

    fn end_body(&self, id: u64) {
        self.wake(id, |attempt| attempt.body = None);
    }

    /// Sends a held body and ends it.
    fn finish_body(&self, id: u64) {
        let payload = locked(&self.0)
            .attempts
            .get(&id)
            .map(|attempt| attempt.payload.clone())
            .unwrap_or_default();
        self.send(id, &payload);
        self.end_body(id);
    }

    async fn wait(&self, what: &str, ready: impl Fn(&[Entry]) -> bool) {
        timeout(WAIT, async {
            while !ready(&locked(&self.0).log) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}: {:?}", self.log()));
    }

    async fn wait_entry(&self, entry: Entry) {
        self.wait(&format!("{entry:?}"), |log| log.contains(&entry))
            .await;
    }

    /// Waits for the `count`th attempt and returns its number.
    async fn attempt(&self, count: usize) -> u64 {
        self.wait(&format!("attempt {count}"), |log| {
            log.iter()
                .filter(|entry| matches!(entry, Entry::Call { .. }))
                .count()
                >= count
        })
        .await;
        self.calls()[count - 1].0
    }

    /// Waits until `watch` has an open watch stream that is its latest attempt.
    async fn stream(&self, watch: char) -> u64 {
        timeout(WAIT, async {
            loop {
                let latest = self
                    .calls()
                    .iter()
                    .rev()
                    .find(|(_, label)| *label == watch)
                    .map(|(id, _)| *id);
                if let Some(id) = latest {
                    let state = locked(&self.0);
                    let is_stream = state.attempts.get(&id).is_some_and(|a| a.watch_request);
                    if is_stream && state.log.contains(&Entry::Response(id)) {
                        return id;
                    }
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("watch {watch} has no stream: {:?}", self.log()))
    }
}

struct ScriptBody {
    data: mpsc::UnboundedReceiver<Bytes>,
    held_drop: Option<Latch>,
}

impl Drop for ScriptBody {
    fn drop(&mut self) {
        if let Some(latch) = self.held_drop.take() {
            latch.hold();
        }
    }
}

impl HttpBody for ScriptBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        self.data
            .poll_recv(context)
            .map(|data| data.map(|data| Ok(Frame::data(data))))
    }
}

struct Scripted(Script);

impl Service<Request<Body>> for Scripted {
    type Response = Response<ScriptBody>;
    type Error = BoxError;
    type Future = ScriptedAttempt;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), BoxError>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<Body>) -> ScriptedAttempt {
        let query = request.uri().query().unwrap_or_default().to_owned();
        let watch_request = query.split('&').any(|item| item == "watch=true");
        let watch = query
            .split('&')
            .find_map(|item| item.strip_prefix("labelSelector="))
            .and_then(|selector| selector.chars().last())
            .unwrap_or('-');
        let (id, mut plan) = {
            let mut state = locked(&self.0.0);
            state.next += 1;
            let id = state.next;
            state.log.push(Entry::Call { id, watch });
            (id, state.plans.pop_front().unwrap_or_default())
        };
        if let Some(latch) = plan.block_in_call.take() {
            latch.hold();
            self.0.record(Entry::Left(id));
        }
        assert!(!plan.panic_in_call, "synthetic transport panic in call");

        let status = plan.status.unwrap_or(200);
        let payload = if status != 200 {
            format!(
                "{{\"kind\":\"Status\",\"apiVersion\":\"v1\",\"status\":\"Failure\",\"message\":\"synthetic\",\"reason\":\"Synthetic\",\"code\":{status}}}"
            )
        } else if watch_request {
            String::new()
        } else {
            let next = if plan.next_page {
                ",\"continue\":\"next\""
            } else {
                ""
            };
            format!(
                "{{\"kind\":\"PodList\",\"apiVersion\":\"v1\",\"metadata\":{{\"resourceVersion\":\"42\"{next}}},\"items\":[]}}"
            )
        };
        let (sender, receiver) = mpsc::unbounded_channel();
        let open = plan.hold_body || (watch_request && status == 200);
        if !open {
            let _ = sender.send(Bytes::from(payload.clone()));
        }
        locked(&self.0.0).attempts.insert(
            id,
            Attempt {
                connected: !plan.hold_connect,
                answered: !plan.hold_headers,
                watch_request,
                waker: None,
                body: open.then_some(sender),
                payload,
            },
        );
        ScriptedAttempt {
            script: self.0.clone(),
            id,
            status,
            body: Some(ScriptBody {
                data: receiver,
                held_drop: plan.block_in_body_drop,
            }),
            handed_over: false,
            fail_connect: plan.fail_connect,
            panic_in_poll: plan.panic_in_poll,
            block_in_poll: plan.block_in_poll,
        }
    }
}

struct ScriptedAttempt {
    script: Script,
    id: u64,
    status: u16,
    body: Option<ScriptBody>,
    handed_over: bool,
    fail_connect: bool,
    panic_in_poll: bool,
    block_in_poll: Option<Latch>,
}

impl Future for ScriptedAttempt {
    type Output = Result<Response<ScriptBody>, BoxError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let id = self.id;
        self.script.record(Entry::Poll(id));
        if let Some(latch) = self.block_in_poll.take() {
            latch.hold();
            self.script.record(Entry::Left(id));
        }
        assert!(!self.panic_in_poll, "synthetic transport panic in poll");
        if self.fail_connect {
            self.script.record(Entry::Failed(id));
            return Poll::Ready(Err("synthetic connect failure".into()));
        }
        let (connected, answered) = {
            let mut state = locked(&self.script.0);
            let Some(attempt) = state.attempts.get_mut(&id) else {
                return Poll::Ready(Err("synthetic attempt is missing".into()));
            };
            attempt.waker = Some(context.waker().clone());
            (attempt.connected, attempt.answered)
        };
        if !connected {
            return Poll::Pending;
        }
        if !self.handed_over {
            self.handed_over = true;
            self.script.record(Entry::Handoff(id));
        }
        if !answered {
            return Poll::Pending;
        }
        let Some(body) = self.body.take() else {
            return Poll::Ready(Err("synthetic attempt polled after its end".into()));
        };
        self.script.record(Entry::Response(id));
        Poll::Ready(
            Response::builder()
                .status(self.status)
                .header("content-type", "application/json")
                .body(body)
                .map_err(Into::into),
        )
    }
}

impl Drop for ScriptedAttempt {
    fn drop(&mut self) {
        self.script.record(Entry::Drop(self.id));
    }
}

// ---------------------------------------------------------------------------
// Session helpers.
// ---------------------------------------------------------------------------

struct Watch {
    label: char,
    id: String,
    receiver: PodWatchReceiver,
}

impl Watch {
    async fn start(store: &KubernetesSessionStore, session: &str, label: char) -> Self {
        let selector = format!("w={label}");
        let id = store
            .start_pod_watch(session, "workloads", Some(&selector), None)
            .await
            .unwrap_or_else(|error| panic!("watch should start: {error:?}"));
        let receiver = store
            .take_pod_watch_receiver(session, &id)
            .unwrap_or_else(|error| panic!("receiver should be available: {error:?}"));
        Self {
            label,
            id,
            receiver,
        }
    }

    fn gate(&self, store: &KubernetesSessionStore, session: &str) -> DispatchGate {
        store
            .watch_gate(session, &self.id)
            .unwrap_or_else(|error| panic!("watch gate should exist: {error:?}"))
    }

    fn cancel(&self, store: &KubernetesSessionStore, session: &str) {
        assert_eq!(store.cancel_pod_watch(session, &self.id), Ok(true));
    }

    /// Returns the terminal state, or `None` when the watch is still running.
    async fn end(&mut self) -> Option<PodWatchEnd> {
        timeout(Duration::from_secs(3), &mut self.receiver.terminal)
            .await
            .ok()
            .and_then(Result::ok)
    }

    fn saw_stale(&mut self) -> bool {
        let mut stale = false;
        while let Ok(message) = self.receiver.messages.try_recv() {
            stale |= message.change == PodWatchChange::Stale;
        }
        stale
    }
}

fn scripted_session(script: &Script, deadline: Duration) -> (Arc<KubernetesSessionStore>, String) {
    let store = Arc::new(KubernetesSessionStore::new());
    let session = store
        .open_with_watch_client(script.client(deadline))
        .unwrap_or_else(|error| panic!("scripted session should open: {error:?}"));
    (store, session)
}

fn assert_clean(script: &Script) {
    let log = script.log();
    assert_eq!(violations(&log), Vec::<String>::new(), "log: {log:?}");
}

async fn yield_often() {
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
}

fn list_request() -> Request<Body> {
    Request::builder()
        .uri("/api/v1/namespaces/workloads/pods")
        .body(Body::empty())
        .unwrap_or_else(|_| panic!("synthetic request should build"))
}

fn poll_once<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
    Pin::new(future).poll(&mut Context::from_waker(Waker::noop()))
}

// ---------------------------------------------------------------------------
// 1. Controls for the rules.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn control_every_request_path_reaches_the_handoff_without_cancellation() {
    let script = Script::default();
    script.plan(Plan {
        next_page: true,
        ..Plan::default()
    });
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let _watch = Watch::start(&store, &session, 'a').await;

    // First list and next page, then the watch.
    let first = script.stream('a').await;
    assert_eq!(script.calls().len(), 3);
    // Reconnect.
    script.end_body(first);
    script.attempt(4).await;
    let second = script.stream('a').await;
    // Relist, then its watch.
    script.send(second, EXPIRED);
    script.attempt(6).await;
    let third = script.stream('a').await;
    // Both retries, then success.
    for _ in 0..2 {
        script.plan(Plan {
            status: Some(503),
            ..Plan::default()
        });
    }
    script.end_body(third);
    script.attempt(9).await;
    script.stream('a').await;

    for (id, _) in script.calls() {
        script.wait_entry(Entry::Handoff(id)).await;
        script.receive(id);
    }
    assert_clean(&script);
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test]
async fn control_a_handoff_after_the_cut_is_reported_when_the_gate_is_bypassed() {
    let script = Script::default();
    let mut transport = Scripted(script.clone());
    let mut attempt = transport.call(list_request());
    script.record(Entry::Cut(None));
    assert!(poll_once(&mut attempt).is_pending() || script.log().contains(&Entry::Response(1)));
    assert!(
        violations(&script.log())
            .iter()
            .any(|violation| violation.contains("handed over after the cut"))
    );
}

#[tokio::test]
async fn control_a_duplicate_send_is_rejected_although_the_counts_agree() {
    let script = Script::default();
    let mut transport = Scripted(script.clone());
    script.plan(Plan {
        fail_connect: true,
        ..Plan::default()
    });
    script.plan(Plan {
        hold_headers: true,
        ..Plan::default()
    });
    let mut failed = transport.call(list_request());
    assert!(matches!(poll_once(&mut failed), Poll::Ready(Err(_))));
    let mut held = transport.call(list_request());
    assert!(poll_once(&mut held).is_pending());
    script.record(Entry::Cut(None));
    script.receive(2);
    // A faulty transport sends B again after the cut.
    script.receive(2);

    let log = script.log();
    let receipts = log
        .iter()
        .filter(|entry| matches!(entry, Entry::Receipt(_)))
        .count();
    assert_eq!(receipts, script.calls().len(), "the totals alone agree");
    assert_eq!(
        violations(&log),
        vec!["receipt of 2 matches no earlier handoff".to_owned()]
    );
}

#[test]
fn control_a_repeated_handoff_is_rejected_although_receipts_pair_up() {
    let log = [
        Entry::Call { id: 1, watch: 'a' },
        Entry::Handoff(1),
        Entry::Handoff(1),
        Entry::Cut(None),
        Entry::Receipt(1),
        Entry::Receipt(1),
    ];
    assert_eq!(
        violations(&log),
        vec![
            "attempt 1 handed over twice".to_owned(),
            "receipt of 1 matches no earlier handoff".to_owned(),
        ]
    );
}

// ---------------------------------------------------------------------------
// 2. A competing reconnect, relist, next page or retry.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Competing {
    Reconnect,
    Relist,
    NextPage,
    Retry,
}

#[derive(Clone, Copy, Debug)]
enum Cancel {
    /// Closes the gate only; the run's cancellation flag stays clear.
    GateOnly,
    Session,
}

async fn refuses_competing(competing: Competing, cancel: Cancel) {
    let script = Script::default();
    match competing {
        Competing::NextPage => script.plan(Plan {
            next_page: true,
            hold_body: true,
            ..Plan::default()
        }),
        Competing::Retry => script.plan(Plan {
            status: Some(503),
            hold_body: true,
            ..Plan::default()
        }),
        Competing::Reconnect | Competing::Relist => {}
    }
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let mut watch = Watch::start(&store, &session, 'a').await;
    let gate = watch.gate(&store, &session);
    let current = match competing {
        Competing::Reconnect | Competing::Relist => script.stream('a').await,
        Competing::NextPage | Competing::Retry => {
            let id = script.attempt(1).await;
            script.wait_entry(Entry::Response(id)).await;
            yield_often().await;
            id
        }
    };

    match cancel {
        Cancel::GateOnly => gate.close(),
        Cancel::Session => watch.cancel(&store, &session),
    }
    script.record(Entry::Cut(Some(watch.label)));
    match competing {
        Competing::Reconnect => script.end_body(current),
        Competing::Relist => script.send(current, EXPIRED),
        Competing::NextPage | Competing::Retry => script.finish_body(current),
    }

    let end = watch.end().await;
    assert_clean(&script);
    assert_eq!(
        end,
        Some(PodWatchEnd::Stopped),
        "{competing:?} {cancel:?}: {:?}",
        script.log()
    );
    assert!(!watch.saw_stale(), "{competing:?} {cancel:?}");
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test]
async fn a_closed_gate_refuses_a_competing_reconnect() {
    refuses_competing(Competing::Reconnect, Cancel::GateOnly).await;
    refuses_competing(Competing::Reconnect, Cancel::Session).await;
}

#[tokio::test]
async fn a_closed_gate_refuses_a_competing_relist() {
    refuses_competing(Competing::Relist, Cancel::GateOnly).await;
    refuses_competing(Competing::Relist, Cancel::Session).await;
}

#[tokio::test]
async fn a_closed_gate_refuses_the_next_page() {
    refuses_competing(Competing::NextPage, Cancel::GateOnly).await;
    refuses_competing(Competing::NextPage, Cancel::Session).await;
}

#[tokio::test]
async fn a_closed_gate_refuses_a_retry() {
    refuses_competing(Competing::Retry, Cancel::GateOnly).await;
    refuses_competing(Competing::Retry, Cancel::Session).await;
}

// ---------------------------------------------------------------------------
// 3. An attempt that is still connecting.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_connecting_attempt_is_dropped_unpolled_after_the_cut() {
    for cancel in [Cancel::GateOnly, Cancel::Session] {
        let script = Script::default();
        script.plan(Plan {
            hold_connect: true,
            ..Plan::default()
        });
        let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
        let mut watch = Watch::start(&store, &session, 'a').await;
        let gate = watch.gate(&store, &session);
        let id = script.attempt(1).await;
        script.wait_entry(Entry::Poll(id)).await;

        match cancel {
            Cancel::GateOnly => gate.close(),
            Cancel::Session => watch.cancel(&store, &session),
        }
        script.record(Entry::Cut(Some('a')));
        script.connect(id);

        let end = watch.end().await;
        assert_clean(&script);
        assert_eq!(end, Some(PodWatchEnd::Stopped), "{cancel:?}");
        script.wait_entry(Entry::Drop(id)).await;
        assert!(!script.log().contains(&Entry::Handoff(id)), "{cancel:?}");
        assert_eq!(script.calls().len(), 1, "{cancel:?}");
        assert_eq!(store.close(&session).await, Ok(true));
    }
}

// ---------------------------------------------------------------------------
// 4. No gap between the check and the transport step.
// ---------------------------------------------------------------------------

#[derive(Debug, Eq, PartialEq)]
enum Canceller {
    Contended,
    Returned(Result<bool, KubernetesError>),
}

/// What the canceller reported around the release of the held step.
struct Observed {
    /// The first event, received while the step was held.
    first: Result<Canceller, std_mpsc::RecvTimeoutError>,
    /// A further event that arrived before the release.
    early: Option<Canceller>,
    /// The return value, wherever in the sequence it arrived.
    returned: Option<Result<bool, KubernetesError>>,
}

/// Releases the held step after contention has had its chance to show, and
/// keeps the canceller's return even when it arrived too early.
fn observe_cancellation(
    events: &std_mpsc::Receiver<Canceller>,
    release: impl FnOnce(),
) -> Observed {
    let first = events.recv_timeout(WAIT);
    let early = events.recv_timeout(EARLY_RETURN_WINDOW).ok();
    release();
    let mut returned = [first.as_ref().ok(), early.as_ref()]
        .into_iter()
        .flatten()
        .find_map(|event| match event {
            Canceller::Returned(result) => Some(*result),
            Canceller::Contended => None,
        });
    let deadline = std::time::Instant::now() + WAIT;
    while returned.is_none() {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match events.recv_timeout(remaining) {
            Ok(Canceller::Returned(result)) => returned = Some(result),
            Ok(Canceller::Contended) if !remaining.is_zero() => {}
            _ => break,
        }
    }
    Observed {
        first,
        early,
        returned,
    }
}

async fn cancel_waits_for_the_running_step(in_call: bool) {
    let script = Script::default();
    let (latch, entered, release) = latch();
    let mut plan = Plan {
        hold_headers: true,
        ..Plan::default()
    };
    if in_call {
        plan.block_in_call = Some(latch);
    } else {
        plan.block_in_poll = Some(latch);
    }
    script.plan(plan);
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let mut watch = Watch::start(&store, &session, 'a').await;
    entered
        .recv_timeout(WAIT)
        .unwrap_or_else(|_| panic!("the transport step should start"));

    let (events, event_signal) = std_mpsc::channel();
    let contended = events.clone();
    watch
        .gate(&store, &session)
        .on_contended_close(Box::new(move || {
            let _ = contended.send(Canceller::Contended);
        }));
    let canceller = {
        let (store, session, id) = (Arc::clone(&store), session.clone(), watch.id.clone());
        let script = script.clone();
        std::thread::spawn(move || {
            let result = store.cancel_pod_watch(&session, &id);
            script.record(Entry::Cut(Some('a')));
            let _ = events.send(Canceller::Returned(result));
        })
    };
    // The step is released only once the canceller has reached the held gate.
    let observed = observe_cancellation(&event_signal, || {
        let _ = release.send(());
    });
    // Join only a canceller that has reported its return.
    let Some(returned) = observed.returned else {
        panic!("the canceller did not return: {:?}", script.log());
    };
    assert!(canceller.join().is_ok());
    assert_eq!(
        observed.first,
        Ok(Canceller::Contended),
        "cancel returned without contending for the gate: {:?}",
        script.log()
    );
    assert_eq!(observed.early, None, "cancel returned inside a step");
    assert_eq!(returned, Ok(true));

    let end = watch.end().await;
    assert_clean(&script);
    assert_eq!(end, Some(PodWatchEnd::Stopped));
    let log = script.log();
    let cut = position(&log, &Entry::Cut(Some('a')));
    assert!(position(&log, &Entry::Left(1)) < cut, "{log:?}");
    if !in_call {
        assert!(position(&log, &Entry::Handoff(1)) < cut, "{log:?}");
    }
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_returns_only_after_a_running_transport_call() {
    cancel_waits_for_the_running_step(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_returns_only_after_the_running_handoff_poll() {
    cancel_waits_for_the_running_step(false).await;
}

#[tokio::test]
async fn an_uncontended_cancel_reports_no_contention() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let watch = Watch::start(&store, &session, 'a').await;
    script.stream('a').await;
    let (events, event_signal) = std_mpsc::channel();
    watch
        .gate(&store, &session)
        .on_contended_close(Box::new(move || {
            let _ = events.send(());
        }));

    watch.cancel(&store, &session);

    assert!(event_signal.try_recv().is_err());
    assert_eq!(store.close(&session).await, Ok(true));
}

// ---------------------------------------------------------------------------
// 5. Late arrivals and overlap.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_abandoned_attempt_and_its_retry_keep_their_own_identities() {
    let script = Script::default();
    for _ in 0..2 {
        script.plan(Plan {
            hold_headers: true,
            ..Plan::default()
        });
    }
    let (store, session) = scripted_session(&script, Duration::from_secs(1));
    let mut watch = Watch::start(&store, &session, 'a').await;
    script.wait_entry(Entry::Handoff(1)).await;
    script.wait_entry(Entry::Drop(1)).await;
    script.wait_entry(Entry::Handoff(2)).await;

    watch.cancel(&store, &session);
    script.record(Entry::Cut(Some('a')));
    let probe = store.dispatch_probe(&session, &watch.id);
    script.receive(1);
    script.receive(2);

    assert_eq!(watch.end().await, Some(PodWatchEnd::Stopped));
    assert_clean(&script);
    let log = script.log();
    let cut = position(&log, &Entry::Cut(Some('a')));
    assert!(position(&log, &Entry::Drop(1)) < position(&log, &Entry::Call { id: 2, watch: 'a' }));
    assert!(position(&log, &Entry::Handoff(2)) < cut);
    assert!(
        !log[..cut].contains(&Entry::Drop(2)),
        "B is held at the cut"
    );
    assert_eq!(script.calls().len(), 2);
    let probe = probe.unwrap_or_else(|error| panic!("probe should read: {error:?}"));
    assert!(probe.closed);
    assert_eq!(probe.attempts_started, 2);
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test]
async fn the_gate_refuses_a_second_attempt_while_one_is_held() {
    let script = Script::default();
    script.plan(Plan {
        hold_headers: true,
        ..Plan::default()
    });
    let mut service = watch_stack(Scripted(script.clone()), REQUEST_DEADLINE);
    let gate = DispatchGate::new();
    scoped(gate.clone(), async {
        assert!(poll_fn(|cx| service.poll_ready(cx)).await.is_ok());
        let mut held = service.call(list_request());
        assert!(poll_once(&mut held).is_pending());

        assert!(poll_fn(|cx| service.poll_ready(cx)).await.is_ok());
        let second = timeout(Duration::from_millis(500), service.call(list_request())).await;
        let Ok(Err(error)) = second else {
            panic!("a second attempt must be refused: {:?}", script.log());
        };
        assert!(is_dispatch_busy(error.as_ref()), "{error}");
        assert!(!is_dispatch_closed(error.as_ref()), "{error}");
        assert_eq!(script.calls().len(), 1);

        // Dropping the held attempt releases the gate.
        drop(held);
        assert!(poll_fn(|cx| service.poll_ready(cx)).await.is_ok());
        assert!(service.call(list_request()).await.is_ok());
    })
    .await;
    assert_eq!(gate.attempts_started(), 2);
    assert_clean(&script);
}

// ---------------------------------------------------------------------------
// 6. Close and shutdown close every gate before joining anything.
// ---------------------------------------------------------------------------

struct Held {
    watch: Watch,
    session: String,
    gate: DispatchGate,
    delivery: tokio::task::AbortHandle,
}

fn attach(store: &KubernetesSessionStore, session: &str, watch: &Watch, task: JoinHandle<()>) {
    let mut task = Some(task);
    assert_eq!(
        store.attach_watch_delivery(session, &watch.id, &mut task),
        Ok(())
    );
}

async fn owned_watch(
    script: &Script,
    store: &KubernetesSessionStore,
    session: &str,
    label: char,
    release: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Held {
    let watch = Watch::start(store, session, label).await;
    script.stream(label).await;
    let gate = watch.gate(store, session);
    let task = tokio::spawn(async move {
        if let Some(release) = release {
            let _ = release.await;
        }
    });
    let delivery = task.abort_handle();
    attach(store, session, &watch, task);
    Held {
        watch,
        session: session.to_owned(),
        gate,
        delivery,
    }
}

async fn closes_all_gates_first<T: std::fmt::Debug>(
    script: &Script,
    mut first: Held,
    mut second: Held,
    mut call: Pin<&mut impl Future<Output = T>>,
    release: tokio::sync::oneshot::Sender<()>,
) -> (T, Vec<Held>) {
    let stream = script.stream('b').await;
    assert!(
        call.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert!(first.gate.is_closed(), "first gate of {}", first.session);
    assert!(second.gate.is_closed(), "second gate of {}", second.session);
    script.record(Entry::Cut(None));
    script.end_body(stream);
    assert_eq!(second.watch.end().await, Some(PodWatchEnd::Stopped));
    assert_clean(script);
    assert!(
        call.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending(),
        "the call must keep the first delivery task until it ends"
    );
    let _ = release.send(());
    let result = timeout(WAIT, call)
        .await
        .unwrap_or_else(|_| panic!("the pinned call should finish after release"));
    assert!(first.delivery.is_finished() && second.delivery.is_finished());
    assert_eq!(
        first.watch.receiver.terminal.try_recv(),
        Ok(PodWatchEnd::Stopped)
    );
    (result, vec![first, second])
}

#[tokio::test]
async fn close_closes_every_gate_and_keeps_both_joins() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let (release, held) = tokio::sync::oneshot::channel();
    let first = owned_watch(&script, &store, &session, 'a', Some(held)).await;
    let second = owned_watch(&script, &store, &session, 'b', None).await;

    let call = std::pin::pin!(store.close(&session));
    let (result, _watches) = closes_all_gates_first(&script, first, second, call, release).await;
    assert_eq!(result, Ok(true));
    assert_eq!(store.free_watch_slots(), MAX_KUBERNETES_WATCHES);
}

#[tokio::test]
async fn shutdown_closes_every_gate_across_sessions_and_keeps_both_joins() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let other = store
        .open_with_watch_client(script.client(REQUEST_DEADLINE))
        .unwrap_or_else(|error| panic!("second session should open: {error:?}"));
    let (release, held) = tokio::sync::oneshot::channel();
    let first = owned_watch(&script, &store, &session, 'a', Some(held)).await;
    let second = owned_watch(&script, &store, &other, 'b', None).await;

    let call = std::pin::pin!(store.shutdown());
    let (result, _watches) = closes_all_gates_first(&script, first, second, call, release).await;
    assert_eq!(result, Ok::<(), KubernetesError>(()));
    assert_eq!(store.free_watch_slots(), MAX_KUBERNETES_WATCHES);
}

#[tokio::test]
async fn stopping_one_watch_closes_its_gate_before_joining() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let (release, held) = tokio::sync::oneshot::channel();
    let watch = owned_watch(&script, &store, &session, 'a', Some(held)).await;

    let mut call = std::pin::pin!(store.stop_pod_watch(&session, &watch.watch.id));
    assert!(
        call.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert!(watch.gate.is_closed());
    let _ = release.send(());
    assert_eq!(timeout(WAIT, call).await.ok(), Some(Ok(true)));
    assert!(watch.delivery.is_finished());
}

fn is_pending<F: Future>(call: &mut Pin<&mut F>) -> bool {
    call.as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending()
}

async fn waits_for_producer_and_delivery<T>(
    script: &Script,
    store: &KubernetesSessionStore,
    mut first: Held,
    mut second: Held,
    mut call: Pin<&mut impl Future<Output = T>>,
    delivery: tokio::sync::oneshot::Sender<()>,
    producer: (std_mpsc::Receiver<()>, std_mpsc::Sender<()>),
) -> T {
    let (entered, release) = producer;
    // End the second producer before the call starts, so it cannot delay it.
    second.watch.cancel(store, &second.session);
    assert_eq!(second.watch.end().await, Some(PodWatchEnd::Stopped));
    timeout(WAIT, async {
        while store.free_watch_slots() != MAX_KUBERNETES_WATCHES - 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("only the first producer should hold a slot"));
    assert!(is_pending(&mut call));
    entered
        .recv_timeout(WAIT)
        .unwrap_or_else(|_| panic!("the producer should be held: {:?}", script.log()));
    let _ = delivery.send(());
    timeout(WAIT, async {
        while !(first.delivery.is_finished() && second.delivery.is_finished()) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("both delivery tasks should end"));

    // Every delivery and the second producer have ended, so only the held first
    // producer can keep the call.
    assert_eq!(store.free_watch_slots(), MAX_KUBERNETES_WATCHES - 1);
    assert!(is_pending(&mut call), "the producer join was not kept");
    assert!(first.watch.receiver.terminal.try_recv().is_err());
    assert!(store.free_watch_slots() < MAX_KUBERNETES_WATCHES);
    let _ = release.send(());
    let result = timeout(WAIT, call)
        .await
        .unwrap_or_else(|_| panic!("the pinned call should finish after release"));
    assert_eq!(
        first.watch.receiver.terminal.try_recv(),
        Ok(PodWatchEnd::Stopped)
    );
    assert_eq!(store.free_watch_slots(), MAX_KUBERNETES_WATCHES);
    result
}

/// Scripts the first watch so that its producer can be held while it ends.
fn hold_first_producer(script: &Script) -> (std_mpsc::Receiver<()>, std_mpsc::Sender<()>) {
    let (latch, entered, release) = latch();
    script.plan(Plan::default());
    script.plan(Plan {
        block_in_body_drop: Some(latch),
        ..Plan::default()
    });
    (entered, release)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_waits_for_the_original_producer_and_delivery() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let producer = hold_first_producer(&script);
    let (delivery, held) = tokio::sync::oneshot::channel();
    let first = owned_watch(&script, &store, &session, 'a', Some(held)).await;
    let second = owned_watch(&script, &store, &session, 'b', None).await;

    let call = std::pin::pin!(store.close(&session));
    let result =
        waits_for_producer_and_delivery(&script, &store, first, second, call, delivery, producer)
            .await;
    assert_eq!(result, Ok(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_waits_for_the_original_producer_and_delivery() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let other = store
        .open_with_watch_client(script.client(REQUEST_DEADLINE))
        .unwrap_or_else(|error| panic!("second session should open: {error:?}"));
    let producer = hold_first_producer(&script);
    let (delivery, held) = tokio::sync::oneshot::channel();
    let first = owned_watch(&script, &store, &session, 'a', Some(held)).await;
    let second = owned_watch(&script, &store, &other, 'b', None).await;

    let call = std::pin::pin!(store.shutdown());
    let result =
        waits_for_producer_and_delivery(&script, &store, first, second, call, delivery, producer)
            .await;
    assert_eq!(result, Ok::<(), KubernetesError>(()));
}

// ---------------------------------------------------------------------------
// 7. Every path closes the gate, and cancellation wins a tie.
// ---------------------------------------------------------------------------

async fn wait_closed(gate: &DispatchGate) {
    timeout(WAIT, async {
        while !gate.is_closed() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the gate should close"));
}

#[tokio::test]
async fn dropping_the_receiver_closes_the_gate() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let watch = Watch::start(&store, &session, 'a').await;
    script.stream('a').await;
    let gate = watch.gate(&store, &session);
    assert!(!gate.is_closed());

    drop(watch.receiver);

    assert!(gate.is_closed(), "closed before the drop returns");
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test]
async fn a_watch_that_ends_by_itself_closes_its_gate() {
    let script = Script::default();
    script.plan(Plan {
        status: Some(403),
        ..Plan::default()
    });
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let mut watch = Watch::start(&store, &session, 'a').await;
    let gate = watch.gate(&store, &session);

    assert_eq!(watch.end().await, Some(PodWatchEnd::Failed));
    wait_closed(&gate).await;
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test]
async fn a_transport_panic_closes_the_gate() {
    for in_call in [true, false] {
        let script = Script::default();
        script.plan(Plan {
            panic_in_call: in_call,
            panic_in_poll: !in_call,
            ..Plan::default()
        });
        let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
        let mut watch = Watch::start(&store, &session, 'a').await;
        let gate = watch.gate(&store, &session);
        script.attempt(1).await;

        let _ = watch.end().await;
        wait_closed(&gate).await;
        assert_eq!(script.calls().len(), 1, "in call: {in_call}");
        assert_eq!(store.close(&session).await, Ok(true));
    }
}

#[tokio::test]
async fn a_poisoned_gate_counts_as_closed() {
    let script = Script::default();
    let mut service = watch_stack(Scripted(script.clone()), REQUEST_DEADLINE);
    let gate = DispatchGate::new();
    gate.poison();

    assert!(gate.is_closed());
    scoped(gate, async {
        assert!(poll_fn(|cx| service.poll_ready(cx)).await.is_ok());
        let Err(error) = service.call(list_request()).await else {
            panic!("a poisoned gate must refuse: {:?}", script.log());
        };
        assert!(is_dispatch_closed(error.as_ref()), "{error}");
    })
    .await;
    assert!(script.calls().is_empty());
}

#[tokio::test]
async fn cancellation_wins_over_a_denial_that_is_ready_at_the_same_time() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    for round in 1..=64_usize {
        script.plan(Plan {
            status: Some(403),
            hold_body: true,
            ..Plan::default()
        });
        let mut watch = Watch::start(&store, &session, 'a').await;
        let id = script.attempt(round).await;
        script.wait_entry(Entry::Response(id)).await;
        yield_often().await;

        // No await between these two, so both are ready at the next poll.
        script.finish_body(id);
        watch.cancel(&store, &session);

        assert_eq!(
            watch.end().await,
            Some(PodWatchEnd::Stopped),
            "round {round}"
        );
        assert_eq!(store.stop_pod_watch(&session, &watch.id).await, Ok(true));
    }
    assert_eq!(store.close(&session).await, Ok(true));
}

/// Longer than the first retry delay of the run loop.
const PAST_FIRST_RETRY: Duration = Duration::from_millis(600);

/// Drives an unspawned run into its first retry delay, lets the delay elapse
/// without polling the run, then polls it exactly once.
async fn poll_after_retry_delay(cancel_first: bool) -> (Poll<PodWatchEnd>, usize, usize) {
    let script = Script::default();
    script.plan(Plan {
        status: Some(503),
        ..Plan::default()
    });
    let (messages, mut received) = mpsc::channel(WATCH_QUEUE_MESSAGES);
    let (cancel, cancellation) = tokio::sync::watch::channel(false);
    let mut run = Box::pin(run_pod_watch(WatchRun {
        client: script.client(REQUEST_DEADLINE),
        namespace: "workloads".to_owned(),
        label_selector: None,
        field_selector: None,
        projection_bytes: Arc::default(),
        cancellation,
        messages,
        queue_bytes: Arc::default(),
    }));
    timeout(WAIT, async {
        while !script.log().contains(&Entry::Response(1)) {
            assert!(poll_once(&mut run).is_pending());
            yield_often().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the first attempt should answer: {:?}", script.log()));
    for _ in 0..8 {
        assert!(poll_once(&mut run).is_pending());
        yield_often().await;
    }
    while received.try_recv().is_ok() {}

    std::thread::sleep(PAST_FIRST_RETRY);
    // The timer driver runs here; the run is not polled.
    yield_often().await;
    if cancel_first {
        cancel.send_replace(true);
    }
    let polled = poll_once(&mut run);
    let mut emitted = 0;
    while received.try_recv().is_ok() {
        emitted += 1;
    }
    (polled, emitted, script.calls().len())
}

#[tokio::test]
async fn control_an_elapsed_retry_delay_resumes_the_watcher_in_one_poll() {
    let (polled, emitted, _) = poll_after_retry_delay(false).await;
    assert!(polled.is_pending());
    assert!(emitted > 0, "the delay had elapsed at that poll");
}

#[tokio::test]
async fn cancellation_wins_over_a_retry_delay_that_has_also_elapsed() {
    for round in 0..8 {
        let (polled, emitted, calls) = poll_after_retry_delay(true).await;
        assert_eq!(polled, Poll::Ready(PodWatchEnd::Stopped), "round {round}");
        assert_eq!((emitted, calls), (0, 1), "round {round}");
    }
}

/// Random branch order can pass any finite number of ties, so the order is also
/// checked in the source.
#[test]
fn both_run_loop_selects_are_biased_with_cancellation_first() {
    let source = include_str!("watch.rs");
    let production = source
        .split_once("\nmod tests {")
        .map_or(source, |(production, _)| production);
    let heads = production
        .split("tokio::select! {")
        .skip(1)
        .map(|block| {
            block
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with("//"))
                .take(2)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(heads.len(), 2, "the stream and retry-delay selects");
    for head in heads {
        assert_eq!(head.first(), Some(&"biased;"), "{head:?}");
        assert!(
            head.get(1).is_some_and(|arm| arm.contains("cancellation")),
            "{head:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 8. Isolation and task count.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cancelling_one_watch_leaves_another_reconnecting() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let mut first = Watch::start(&store, &session, 'a').await;
    script.stream('a').await;
    let _second = Watch::start(&store, &session, 'b').await;
    let stream = script.stream('b').await;

    first.cancel(&store, &session);
    script.record(Entry::Cut(Some('a')));
    assert_eq!(first.end().await, Some(PodWatchEnd::Stopped));
    let before = script.calls().len();
    script.end_body(stream);
    let next = script.attempt(before + 1).await;
    script.wait_entry(Entry::Handoff(next)).await;

    assert_clean(&script);
    assert_eq!(store.close(&session).await, Ok(true));
}

#[tokio::test]
async fn replacing_watches_adds_only_the_producer_task() {
    let script = Script::default();
    let (store, session) = scripted_session(&script, REQUEST_DEADLINE);
    let metrics = tokio::runtime::Handle::current().metrics();
    yield_often().await;
    let baseline = metrics.num_alive_tasks();

    for round in 0..64 {
        let watch = Watch::start(&store, &session, 'a').await;
        script.stream('a').await;
        assert_eq!(metrics.num_alive_tasks(), baseline + 1, "round {round}");
        assert_eq!(store.stop_pod_watch(&session, &watch.id).await, Ok(true));
        assert_clean(&script);
        // Forget the finished round so the next stream is a new one.
        locked(&script.0).log.clear();
    }
    assert_eq!(store.close(&session).await, Ok(true));
}

// ---------------------------------------------------------------------------
// 9. Unchanged behavior through a real session.
// ---------------------------------------------------------------------------

fn synthetic_credential(server: &SyntheticApiserver) -> ResolvedCredential {
    ResolvedCredential {
        handle: "kubecred-synthetic".to_owned(),
        context_label: "synthetic".to_owned(),
        storage_mode: CredentialStorageMode::SessionOnly,
        source: SecretBox::new(
            server
                .kubeconfig("synthetic", "cluster")
                .into_bytes()
                .into_boxed_slice(),
        ),
    }
}

async fn synthetic_server() -> SyntheticApiserver {
    SyntheticApiserver::start()
        .await
        .unwrap_or_else(|_| panic!("synthetic server should start"))
}

/// Runs one real watch to its end and counts its complete generations.
async fn ends_as(response: Option<SyntheticResponse>) -> (PodWatchEnd, usize) {
    let server = synthetic_server().await;
    match response {
        Some(response) => server.set_response(response),
        None => server.set_transient_failures(3),
    }
    let store = KubernetesSessionStore::new();
    let session = store
        .open(&synthetic_credential(&server))
        .unwrap_or_else(|error| panic!("session should open: {error:?}"));
    let mut watch = Watch::start(&store, &session.session_id, 'a').await;
    let mut generations = 0;
    timeout(Duration::from_secs(10), async {
        while let Some(message) = watch.receiver.messages.recv().await {
            generations += usize::from(message.change == PodWatchChange::SnapshotComplete);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{response:?} should end the watch"));
    let end = watch
        .end()
        .await
        .unwrap_or_else(|| panic!("{response:?} should report its end"));
    assert_eq!(store.close(&session.session_id).await, Ok(true));
    server.stop().await;
    (end, generations)
}

#[tokio::test]
async fn a_real_session_keeps_its_terminal_states() {
    let denied = ends_as(Some(SyntheticResponse::RequestDenied)).await;
    assert_eq!(denied.0, PodWatchEnd::Failed);
    let oversized = ends_as(Some(SyntheticResponse::OversizedWatchEvent)).await;
    assert_eq!(oversized.0, PodWatchEnd::Failed);
    let transient = ends_as(None).await;
    assert_eq!(transient.0, PodWatchEnd::Stale);
    let expired = ends_as(Some(SyntheticResponse::ExpiredWatch)).await;
    assert_eq!(expired, (PodWatchEnd::Stale, 4));
}

#[tokio::test]
async fn a_watch_request_without_a_gate_is_refused() {
    let server = synthetic_server().await;
    let client = build_test_watch_client(&server.kubeconfig("synthetic", "cluster"))
        .unwrap_or_else(|_| panic!("watch client should build"));

    let result = Api::<Pod>::namespaced(client, "workloads")
        .list(&ListParams::default())
        .await;

    let Err(error) = result else {
        panic!("a request without a gate must be refused");
    };
    assert!(is_dispatch_ungated(&error), "{error}");
    assert!(server.requests().is_empty());
    server.stop().await;
}

// ---------------------------------------------------------------------------
// 10. The real client against the loopback TLS server, with the observer.
// ---------------------------------------------------------------------------

/// Returns the requests read on the connections the fixture accepted.
///
/// The log is read after a sentinel request was served and every accepted
/// connection has ended. A connection the fixture has yet to accept is not
/// counted and is outside this boundary. The caller must have closed its
/// sessions first.
async fn receipts_through_termination(server: &SyntheticApiserver) -> Vec<RecordedRequest> {
    let sentinel = build_test_client(&server.kubeconfig("synthetic", "cluster"))
        .unwrap_or_else(|_| panic!("sentinel client should build"));
    assert!(sentinel.apiserver_version().await.is_ok());
    drop(sentinel);
    timeout(WAIT, async {
        while server.active_connections() > 0 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("every connection should terminate"));
    let mut requests = server.requests();
    let before = requests.len();
    requests.retain(|request| request.path != "/version");
    assert_eq!(before - requests.len(), 1, "exactly the sentinel");
    requests
}

#[tokio::test]
async fn every_received_request_matches_an_attempt_called_before_the_cut() {
    let server = synthetic_server().await;
    server.set_response(SyntheticResponse::ClosingWatch);
    let log = ObserverLog::new();
    let store = KubernetesSessionStore::new();
    let session = store
        .open_observed(&synthetic_credential(&server), log.clone())
        .unwrap_or_else(|error| panic!("session should open: {error:?}"))
        .session_id;
    let watch = Watch::start(&store, &session, 'a').await;
    timeout(WAIT, async {
        while server
            .requests()
            .iter()
            .filter(|request| request.path.contains("watch=true"))
            .count()
            < 2
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the watch should reconnect"));

    watch.cancel(&store, &session);
    log.cut();
    let probe = store
        .dispatch_probe(&session, &watch.id)
        .unwrap_or_else(|error| panic!("probe should read: {error:?}"));
    assert_eq!(store.stop_pod_watch(&session, &watch.id).await, Ok(true));
    assert_eq!(store.close(&session).await, Ok(true));
    let requests = receipts_through_termination(&server).await;
    // Read after the same boundary, so a late call or poll cannot escape.
    let events = log.events();
    let cut = events
        .iter()
        .position(|event| *event == ObserverEvent::Cut)
        .unwrap_or_else(|| panic!("the cut should be logged"));
    let called = events[..cut]
        .iter()
        .filter_map(|event| match event {
            ObserverEvent::Call(attempt) => Some(*attempt),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(called.len() >= 3, "list, watch and reconnect: {events:?}");
    assert!(
        !events[cut..]
            .iter()
            .any(|event| matches!(event, ObserverEvent::Call(_) | ObserverEvent::Poll(_))),
        "{events:?}"
    );
    let mut received = Vec::new();
    for request in requests {
        let attempt = request
            .path
            .split(['?', '&'])
            .find_map(|item| item.strip_prefix("attempt="))
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or_else(|| panic!("every request is numbered"));
        assert!(called.contains(&attempt), "{attempt}: {events:?}");
        assert!(!received.contains(&attempt), "{attempt} arrived twice");
        received.push(attempt);
    }
    assert!(probe.closed);
    assert_eq!(probe.attempts_started, called.len() as u64);
    server.stop().await;
}
