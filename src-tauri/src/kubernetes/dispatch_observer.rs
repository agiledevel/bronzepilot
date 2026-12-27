//! Test support: an independent log of every watch request attempt.
//!
//! Compiled only for unit tests and for the `native-test` feature, so no
//! production artifact contains it. The observer sits between the dispatch gate
//! and kube's own request stack. The gate neither writes this log nor supplies
//! its attempt numbers, so the log stays evidence when the gate is wrong.
//!
//! The log holds attempt numbers and event kinds only: no URI, header, body or
//! credential.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use http::{Request, Response, Uri};
use kube::client::Body;
use tower::{BoxError, Layer, Service};

/// One entry of the observer log, in the order it happened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObserverEvent {
    /// The transport was called for this attempt.
    Call(u64),
    /// The attempt's transport future was polled.
    Poll(u64),
    /// Response headers arrived for the attempt.
    Headers(u64),
    /// The attempt ended with a transport error.
    Failed(u64),
    /// The attempt's transport future was dropped.
    Drop(u64),
    /// The test's cancelling call returned.
    Cut,
}

/// Shared, append-only log owned by the test or fixture harness.
///
/// Clones refer to the same log. Attempt numbers start at one and are unique
/// within one log. The log grows with every poll, so it suits bounded tests and
/// disposable fixtures only.
#[derive(Clone, Debug, Default)]
pub struct ObserverLog {
    events: Arc<Mutex<Vec<ObserverEvent>>>,
    attempts: Arc<AtomicU64>,
}

impl ObserverLog {
    /// Creates an empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that the cancelling call returned.
    pub fn cut(&self) {
        self.record(ObserverEvent::Cut);
    }

    /// Returns a copy of every entry so far.
    #[must_use]
    pub fn events(&self) -> Vec<ObserverEvent> {
        self.lock().clone()
    }

    fn record(&self, event: ObserverEvent) {
        self.lock().push(event);
    }

    fn lock(&self) -> MutexGuard<'_, Vec<ObserverEvent>> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next_attempt(&self) -> u64 {
        self.attempts.fetch_add(1, Ordering::AcqRel) + 1
    }
}

/// Aggregate state of one watch's dispatch gate, used to corroborate the log.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DispatchProbe {
    /// Whether the gate is closed.
    pub closed: bool,
    /// Number of transport calls the gate has made.
    pub attempts_started: u64,
}

/// Adds a [`DispatchObserver`] writing to one [`ObserverLog`].
#[derive(Clone, Debug)]
pub struct DispatchObserverLayer {
    log: ObserverLog,
}

impl DispatchObserverLayer {
    /// Creates the layer for one log.
    #[must_use]
    pub fn new(log: ObserverLog) -> Self {
        Self { log }
    }
}

impl<S> Layer<S> for DispatchObserverLayer {
    type Service = DispatchObserver<S>;

    fn layer(&self, inner: S) -> Self::Service {
        DispatchObserver {
            inner,
            log: self.log.clone(),
        }
    }
}

/// Numbers each attempt, adds `attempt=N` to its query and logs its life.
#[derive(Clone, Debug)]
pub struct DispatchObserver<S> {
    inner: S,
    log: ObserverLog,
}

impl<S, B> Service<Request<Body>> for DispatchObserver<S>
where
    S: Service<Request<Body>, Response = Response<B>>,
    S::Future: Send + 'static,
    S::Error: Into<BoxError>,
    B: 'static,
{
    type Response = Response<B>;
    type Error = BoxError;
    type Future = ObservedAttempt<B>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context).map_err(Into::into)
    }

    fn call(&mut self, mut request: Request<Body>) -> Self::Future {
        let attempt = self.log.next_attempt();
        let inner: Pin<Box<dyn Future<Output = Result<Response<B>, BoxError>> + Send>> =
            match numbered_uri(request.uri(), attempt) {
                Ok(uri) => {
                    *request.uri_mut() = uri;
                    self.log.record(ObserverEvent::Call(attempt));
                    let response = self.inner.call(request);
                    Box::pin(async move { response.await.map_err(Into::into) })
                }
                Err(error) => Box::pin(async move { Err(error) }),
            };
        ObservedAttempt {
            inner,
            log: self.log.clone(),
            attempt,
        }
    }
}

fn numbered_uri(uri: &Uri, attempt: u64) -> Result<Uri, BoxError> {
    let mut parts = uri.clone().into_parts();
    let target = parts
        .path_and_query
        .as_ref()
        .map_or("/", |value| value.as_str());
    let separator = if target.contains('?') { '&' } else { '?' };
    parts.path_and_query = Some(format!("{target}{separator}attempt={attempt}").parse()?);
    Ok(Uri::from_parts(parts)?)
}

/// The observed response future of one attempt.
pub struct ObservedAttempt<B> {
    inner: Pin<Box<dyn Future<Output = Result<Response<B>, BoxError>> + Send>>,
    log: ObserverLog,
    attempt: u64,
}

impl<B> Future for ObservedAttempt<B> {
    type Output = Result<Response<B>, BoxError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.log.record(ObserverEvent::Poll(self.attempt));
        let result = self.inner.as_mut().poll(context);
        match &result {
            Poll::Ready(Ok(_)) => self.log.record(ObserverEvent::Headers(self.attempt)),
            Poll::Ready(Err(_)) => self.log.record(ObserverEvent::Failed(self.attempt)),
            Poll::Pending => {}
        }
        result
    }
}

impl<B> Drop for ObservedAttempt<B> {
    fn drop(&mut self) {
        self.log.record(ObserverEvent::Drop(self.attempt));
    }
}
