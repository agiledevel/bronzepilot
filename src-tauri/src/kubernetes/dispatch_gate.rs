//! Per-watch dispatch gate: the boundary after which a cancelled watch hands no
//! request to the transport.

use std::{
    error::Error,
    future::{Future, poll_fn},
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
    time::Duration,
};

use tower::{BoxError, Layer, Service};

use super::watch_transport::{WatchResponseLimitLayer, WatchResponseLimitService};

tokio::task_local! {
    static WATCH_GATE: DispatchGate;
}

/// Gate of one watch. Clones share the gate. Once closed it never reopens.
#[derive(Clone, Default)]
pub(super) struct DispatchGate(Arc<GateInner>);

#[derive(Default)]
struct GateInner {
    state: Mutex<GateState>,
    // Registration must work while the transport holds the actual gate lock.
    #[cfg(test)]
    contended_close: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[derive(Default)]
struct GateState {
    closed: bool,
    held: bool,
    #[cfg(any(test, feature = "native-test"))]
    attempts_started: u64,
}

impl DispatchGate {
    /// Creates an open gate with no held attempt.
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Closes the gate. Returns after any running transport call or poll ends.
    pub(super) fn close(&self) {
        #[cfg(not(test))]
        let state = self.0.state.lock();
        #[cfg(test)]
        let state = self.0.state.try_lock().or_else(|error| match error {
            std::sync::TryLockError::Poisoned(error) => Err(error),
            std::sync::TryLockError::WouldBlock => {
                if let Ok(slot) = self.0.contended_close.lock()
                    && let Some(observer) = slot.as_ref()
                {
                    observer();
                }
                self.0.state.lock()
            }
        });
        if let Ok(mut state) = state {
            state.closed = true;
        }
    }

    fn open_state(&self) -> Result<MutexGuard<'_, GateState>, DispatchError> {
        let state = self.0.state.lock().map_err(|_| DispatchError::Closed)?;
        if state.closed {
            return Err(DispatchError::Closed);
        }
        Ok(state)
    }

    /// Reports whether the gate is closed. A poisoned lock counts as closed.
    #[cfg(test)]
    pub(super) fn is_closed(&self) -> bool {
        self.probe().closed
    }

    /// Returns the number of transport calls made through this gate.
    #[cfg(test)]
    pub(super) fn attempts_started(&self) -> u64 {
        self.probe().attempts_started
    }

    /// Reads the closed flag and attempt count together for test evidence.
    #[cfg(any(test, feature = "native-test"))]
    pub(super) fn probe(&self) -> super::dispatch_observer::DispatchProbe {
        let state = self.0.state.lock();
        let poisoned = state.is_err();
        let state = state.unwrap_or_else(std::sync::PoisonError::into_inner);
        super::dispatch_observer::DispatchProbe {
            closed: poisoned || state.closed,
            attempts_started: state.attempts_started,
        }
    }

    /// Registers an observer called before a contended close waits for the gate.
    #[cfg(test)]
    pub(super) fn on_contended_close(&self, observer: Box<dyn Fn() + Send>) {
        *self
            .0
            .contended_close
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(observer);
    }

    /// Poisons the actual gate mutex to test fail-closed behavior.
    #[cfg(test)]
    pub(super) fn poison(&self) {
        let _ = std::panic::catch_unwind(|| {
            let _state = self
                .0
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            panic!("test gate poison");
        });
    }
}

/// Runs a future with `gate` as the gate of every request it polls.
pub(super) fn scoped<F: Future>(gate: DispatchGate, future: F) -> impl Future<Output = F::Output> {
    WATCH_GATE.scope(gate, future)
}

/// Closes a producer's gate on completion or unwind.
pub(super) struct CloseOnDrop(pub(super) DispatchGate);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct AttemptLease(DispatchGate);

impl Drop for AttemptLease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.0.state.lock() {
            state.held = false;
        }
    }
}

struct HeldAttempt<F> {
    // Drop the transport future before allowing another attempt through.
    future: Pin<Box<F>>,
    _lease: AttemptLease,
}

/// Puts the gate directly above the transport it is given.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DispatchGateLayer;

impl<S> Layer<S> for DispatchGateLayer {
    type Service = DispatchGateService<S>;

    fn layer(&self, transport: S) -> Self::Service {
        DispatchGateService {
            transport: Arc::new(Mutex::new(transport)),
        }
    }
}

/// Defers the transport call to the first poll, inside the watch's gate.
pub(super) struct DispatchGateService<S> {
    transport: Arc<Mutex<S>>,
}

impl<S, Request> Service<Request> for DispatchGateService<S>
where
    S: Service<Request> + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Into<BoxError>,
    Request: Send + 'static,
{
    type Response = S::Response;
    type Error = BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let transport = Arc::clone(&self.transport);
        Box::pin(async move {
            // kube's buffer worker constructs this future. The watch task
            // supplies the gate when it receives and polls the future.
            let gate = WATCH_GATE
                .try_with(Clone::clone)
                .map_err(|_| DispatchError::Ungated)?;
            let mut request = Some(request);
            let mut attempt: Option<HeldAttempt<S::Future>> = None;
            poll_fn(|context| {
                // Registry -> gate -> transport. The attempt outlives this
                // guard so dropping its future never runs under the gate lock.
                let mut state = gate.open_state()?;
                if let Some(request) = request.take() {
                    if state.held {
                        return Poll::Ready(Err(DispatchError::Busy.into()));
                    }
                    let mut transport = transport
                        .lock()
                        .map_err(|_| DispatchError::TransportPoisoned)?;
                    match transport.poll_ready(context) {
                        Poll::Ready(result) => result.map_err(Into::into)?,
                        Poll::Pending => {
                            return Poll::Ready(Err(DispatchError::TransportNotReady.into()));
                        }
                    }
                    state.held = true;
                    #[cfg(any(test, feature = "native-test"))]
                    {
                        state.attempts_started += 1;
                    }
                    attempt = Some(HeldAttempt {
                        future: Box::pin(transport.call(request)),
                        _lease: AttemptLease(gate.clone()),
                    });
                }
                let attempt = attempt.as_mut().ok_or(DispatchError::MissingAttempt)?;
                attempt.future.as_mut().poll(context).map_err(Into::into)
            })
            .await
        })
    }
}

/// Assembles the watch layers over a transport, for production and tests alike.
pub(super) fn watch_stack<S>(
    transport: S,
    response_deadline: Duration,
) -> WatchResponseLimitService<DispatchGateService<S>> {
    WatchResponseLimitLayer::new(response_deadline).layer(DispatchGateLayer.layer(transport))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
enum DispatchError {
    #[error("Kubernetes watch dispatch is closed")]
    Closed,
    #[error("Kubernetes watch request has no dispatch gate")]
    Ungated,
    #[error("Kubernetes watch already has a held attempt")]
    Busy,
    #[error("Kubernetes watch transport lock was poisoned")]
    TransportPoisoned,
    #[error("Kubernetes watch transport was not ready")]
    TransportNotReady,
    #[error("Kubernetes watch transport attempt is missing")]
    MissingAttempt,
}

fn has_dispatch_error(mut error: &(dyn Error + 'static), kind: DispatchError) -> bool {
    loop {
        if error.downcast_ref::<DispatchError>() == Some(&kind) {
            return true;
        }
        let Some(source) = error.source() else {
            return false;
        };
        error = source;
    }
}

/// Reports whether an error chain says the gate was closed.
pub(super) fn is_dispatch_closed(error: &(dyn Error + 'static)) -> bool {
    has_dispatch_error(error, DispatchError::Closed)
}

/// Reports whether an error chain says the request was polled without a gate.
#[cfg(test)]
pub(super) fn is_dispatch_ungated(error: &(dyn Error + 'static)) -> bool {
    has_dispatch_error(error, DispatchError::Ungated)
}

/// Reports whether an error chain says another attempt was already held.
#[cfg(test)]
pub(super) fn is_dispatch_busy(error: &(dyn Error + 'static)) -> bool {
    has_dispatch_error(error, DispatchError::Busy)
}
