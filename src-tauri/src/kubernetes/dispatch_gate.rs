//! Per-watch dispatch gate: the boundary after which a cancelled watch hands no
//! request to the transport.
//!
//! Contract stub for #41. The signatures are used by the locked tests; the
//! bodies pass every request through and are to be implemented.

use std::{
    error::Error,
    future::Future,
    task::{Context, Poll},
    time::Duration,
};

use tower::{Layer, Service};

use super::watch_transport::{WatchResponseLimitLayer, WatchResponseLimitService};

/// Gate of one watch. Clones share the gate. Once closed it never reopens.
#[derive(Clone, Debug, Default)]
pub(super) struct DispatchGate {}

impl DispatchGate {
    /// Creates an open gate with no held attempt.
    pub(super) fn new() -> Self {
        Self {}
    }

    /// Closes the gate. Returns after any running transport call or poll ends.
    pub(super) fn close(&self) {}

    /// Reports whether the gate is closed. A poisoned lock counts as closed.
    pub(super) fn is_closed(&self) -> bool {
        false
    }

    /// Returns the number of transport calls made through this gate.
    pub(super) fn attempts_started(&self) -> u64 {
        0
    }

    /// Registers a test observer of lock contention.
    ///
    /// `close` must call `observer` exactly when another thread holds the gate,
    /// immediately before it blocks for it, and never otherwise. Contract stub
    /// for #41: the observer is not called.
    #[cfg(test)]
    pub(super) fn on_contended_close(&self, _observer: Box<dyn Fn() + Send>) {}

    /// Poisons the gate lock, to test that a poisoned gate counts as closed.
    #[cfg(test)]
    pub(super) fn poison(&self) {}
}

/// Runs a future with `gate` as the gate of every request it polls.
pub(super) fn scoped<F: Future>(_gate: DispatchGate, future: F) -> impl Future<Output = F::Output> {
    future
}

/// Puts the gate directly above the transport it is given.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DispatchGateLayer;

impl<S> Layer<S> for DispatchGateLayer {
    type Service = DispatchGateService<S>;

    fn layer(&self, transport: S) -> Self::Service {
        DispatchGateService { transport }
    }
}

/// Defers the transport call to the first poll, inside the watch's gate.
#[derive(Debug)]
pub(super) struct DispatchGateService<S> {
    transport: S,
}

impl<S, Request> Service<Request> for DispatchGateService<S>
where
    S: Service<Request>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.transport.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        self.transport.call(request)
    }
}

/// Assembles the watch layers over a transport, for production and tests alike.
pub(super) fn watch_stack<S>(
    transport: S,
    response_deadline: Duration,
) -> WatchResponseLimitService<DispatchGateService<S>> {
    WatchResponseLimitLayer::new(response_deadline).layer(DispatchGateLayer.layer(transport))
}

/// Reports whether an error chain says the gate was closed.
pub(super) fn is_dispatch_closed(_error: &(dyn Error + 'static)) -> bool {
    false
}

/// Reports whether an error chain says the request was polled without a gate.
pub(super) fn is_dispatch_ungated(_error: &(dyn Error + 'static)) -> bool {
    false
}

/// Reports whether an error chain says another attempt was already held.
pub(super) fn is_dispatch_busy(_error: &(dyn Error + 'static)) -> bool {
    false
}
