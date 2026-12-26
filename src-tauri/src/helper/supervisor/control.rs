//! Routes at most one live status exchange alongside one probe.

use std::future::pending;

use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep_until, timeout_at},
};

use crate::helper::owner::{HELPER_DEADLINE, StatusCall};

use super::{Envelope, HelperSupervisor, SupervisorError, read_envelope};

pub(in crate::helper) struct ProbeControl<'a> {
    statuses: Option<&'a mut mpsc::Receiver<StatusCall>>,
    stopping: Option<watch::Receiver<bool>>,
    status: Option<PendingStatus>,
}

struct PendingStatus {
    request_id: Option<String>,
    deadline: Instant,
    call: StatusCall,
}

pub(super) enum ProbeInput {
    Frame(Envelope),
    Status(StatusCall),
    Cancel,
    Shutdown,
}

impl<'a> ProbeControl<'a> {
    pub(in crate::helper) fn new(
        statuses: &'a mut mpsc::Receiver<StatusCall>,
        stopping: watch::Receiver<bool>,
    ) -> Self {
        Self {
            statuses: Some(statuses),
            stopping: Some(stopping),
            status: None,
        }
    }

    pub(super) fn standalone() -> Self {
        Self {
            statuses: None,
            stopping: None,
            status: None,
        }
    }

    pub(in crate::helper) fn has_status(&self) -> bool {
        self.status.is_some()
    }

    pub(in crate::helper) fn is_stopping(&self) -> bool {
        self.stopping
            .as_ref()
            .is_some_and(|signal| *signal.borrow() || signal.has_changed().is_err())
    }

    pub(super) fn deadline(&self, phase: Option<Instant>) -> Option<Instant> {
        phase
            .into_iter()
            .chain(self.status.as_ref().map(|status| status.deadline))
            .min()
    }

    pub(super) async fn next(
        &mut self,
        supervisor: &mut HelperSupervisor,
        phase_deadline: Option<Instant>,
        cancellation: Option<&mut watch::Receiver<bool>>,
        accept_status: bool,
    ) -> Result<ProbeInput, SupervisorError> {
        let deadline = self.deadline(phase_deadline);
        let statuses = if accept_status && !self.has_status() {
            self.statuses.as_deref_mut()
        } else {
            None
        };
        // All branches can be dropped safely. The sole FrameReader retains
        // partial reads, and full request writes occur outside this select.
        let result = tokio::select! {
            frame = read_envelope(&mut supervisor.stdout) => frame.map(ProbeInput::Frame),
            status = receive_call(statuses) => Ok(ProbeInput::Status(status)),
            () = wait_for_signal(cancellation) => Ok(ProbeInput::Cancel),
            () = wait_for_signal(self.stopping.as_mut()) => Ok(ProbeInput::Shutdown),
            () = wait_for_deadline(deadline) => Err(SupervisorError::Timeout),
        };
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(SupervisorError::Timeout);
        }
        if matches!(result, Ok(ProbeInput::Shutdown)) {
            self.stopping = None;
            self.statuses = None;
        }
        result
    }

    pub(super) async fn send_status(
        &mut self,
        supervisor: &mut HelperSupervisor,
        call: StatusCall,
        phase_deadline: Option<Instant>,
    ) -> Result<(), SupervisorError> {
        if call.reply.is_closed() {
            return Ok(());
        }
        let deadline = Instant::now() + HELPER_DEADLINE;
        let status = self.status.insert(PendingStatus {
            request_id: None,
            deadline,
            call,
        });
        let request = supervisor.status_request()?;
        status.request_id = Some(request.request_id.clone());
        let write_by = phase_deadline.map_or(deadline, |phase| deadline.min(phase));
        timeout_at(write_by, supervisor.send_envelope(request))
            .await
            .map_err(|_| SupervisorError::Timeout)?
    }

    pub(super) fn matches_status(&self, response: &Envelope) -> bool {
        self.status
            .as_ref()
            .and_then(|status| status.request_id.as_deref())
            == Some(response.request_id.as_str())
    }

    pub(super) fn receive_status(
        &mut self,
        supervisor: &HelperSupervisor,
        response: Envelope,
    ) -> Result<(), SupervisorError> {
        let reply = supervisor.checked_status(response)?;
        if let Some(status) = self.status.take() {
            status.call.finish(Ok(reply));
        }
        Ok(())
    }

    pub(super) fn fail_status(&mut self, error: &SupervisorError) {
        if let Some(status) = self.status.take() {
            status.call.finish(Err(error));
        }
    }

    /// Settles the remaining status exchange after the probe has returned.
    /// Returns whether the child can still serve another request.
    pub(in crate::helper) async fn drain_status(
        &mut self,
        supervisor: &mut HelperSupervisor,
        retire: bool,
    ) -> bool {
        let Some(status) = self.status.take() else {
            return !retire;
        };
        let read = async {
            let response = read_envelope(&mut supervisor.stdout).await?;
            if status.request_id.as_deref() != Some(response.request_id.as_str()) {
                return Err(SupervisorError::ResponseMismatch);
            }
            supervisor.checked_status(response)
        };
        let result = timeout_at(status.deadline, read)
            .await
            .map_err(|_| SupervisorError::Timeout)
            .and_then(|result| result);
        let reusable = !retire && result.is_ok();
        if !reusable {
            supervisor.terminate().await;
        }
        match result {
            Ok(reply) => status.call.finish(Ok(reply)),
            Err(error) => status.call.finish(Err(&error)),
        }
        reusable
    }
}

async fn wait_for_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => pending().await,
    }
}

async fn wait_for_signal(signal: Option<&mut watch::Receiver<bool>>) {
    let Some(signal) = signal else {
        return pending().await;
    };
    loop {
        if *signal.borrow_and_update() || signal.changed().await.is_err() {
            return;
        }
    }
}

async fn receive_call(statuses: Option<&mut mpsc::Receiver<StatusCall>>) -> StatusCall {
    if let Some(statuses) = statuses
        && let Some(status) = statuses.recv().await
    {
        return status;
    }
    pending().await
}
