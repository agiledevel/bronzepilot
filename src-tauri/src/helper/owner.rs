//! Owns the child and pending calls across application callers' lifetimes.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use tokio::{
    sync::{Mutex, OwnedMutexGuard, mpsc, oneshot, watch},
    task::JoinHandle,
};

use crate::contracts::{ApplicationErrorDto, HelperStatusDto, TalosProbeEventDto};

use super::{
    service::{application_error, project_status, talos_probe_error},
    supervisor::{HelperStatus, HelperSupervisor, ProbeControl, SupervisorError, TalosProbeInput},
};

pub(super) const HELPER_DEADLINE: Duration = Duration::from_secs(5);
// The helper has 12 s to return a classified startup timeout first.
const PROBE_STARTUP_DEADLINE: Duration = Duration::from_secs(15);

pub(super) type ActiveProbe = Arc<StdMutex<Option<(String, watch::Sender<bool>)>>>;

type ProbeEvents = Box<dyn FnMut(TalosProbeEventDto) -> Result<(), ()> + Send>;

pub(super) struct StatusCall {
    pub executable: PathBuf,
    pub reply: oneshot::Sender<Result<HelperStatusDto, ApplicationErrorDto>>,
    pub _gate: OwnedMutexGuard<()>,
}

impl StatusCall {
    pub(super) fn finish(self, result: Result<HelperStatus, &SupervisorError>) {
        let result = result
            .map(|status| {
                project_status(
                    status.build_identity,
                    status.protocol_major,
                    &status.capabilities,
                )
            })
            .map_err(application_error);
        let _ = self.reply.send(result);
    }
}

pub(super) struct ProbeCall {
    pub executable: PathBuf,
    pub input: TalosProbeInput,
    pub on_event: ProbeEvents,
    pub cancel: watch::Sender<bool>,
    pub cancellation: watch::Receiver<bool>,
    pub reply: oneshot::Sender<Result<(), ApplicationErrorDto>>,
    pub _gate: OwnedMutexGuard<()>,
}

pub(super) struct Owner {
    pub status: mpsc::Sender<StatusCall>,
    pub probe: mpsc::Sender<ProbeCall>,
    shutdown: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Owner {
    pub(super) fn start(active: ActiveProbe) -> Self {
        let (status, statuses) = mpsc::channel(1);
        let (probe, probes) = mpsc::channel(1);
        let (shutdown, stopping) = watch::channel(false);
        let task = tokio::spawn(run(statuses, probes, stopping, active));
        Self {
            status,
            probe,
            shutdown,
            task: Mutex::new(Some(task)),
        }
    }

    pub(super) async fn shutdown(&self) {
        let _ = self.shutdown.send(true);
        let mut task = self.task.lock().await;
        if let Some(join) = task.as_mut() {
            let _ = join.await;
            task.take();
        }
    }
}

async fn run(
    mut statuses: mpsc::Receiver<StatusCall>,
    mut probes: mpsc::Receiver<ProbeCall>,
    mut stopping: watch::Receiver<bool>,
    active: ActiveProbe,
) {
    let mut child = None;
    while !*stopping.borrow() {
        tokio::select! {
            _ = stopping.changed() => break,
            Some(call) = statuses.recv() => {
                if !call.reply.is_closed() && !*stopping.borrow() {
                    let result = status(&mut child, &call.executable).await;
                    match result {
                        Ok(status) => call.finish(Ok(status)),
                        Err(error) => call.finish(Err(&error)),
                    }
                }
            }
            Some(call) = probes.recv() => {
                if !call.reply.is_closed() && !*stopping.borrow() {
                    probe(&mut child, call, &active, &mut statuses, stopping.clone()).await;
                }
            }
        }
    }
    drop(statuses);
    drop(probes);
    if let Some(child) = child {
        let _ = child.shutdown(HELPER_DEADLINE).await;
    }
}

async fn start(executable: &Path) -> Result<HelperSupervisor, SupervisorError> {
    HelperSupervisor::start(executable, env!("BRONZEPILOT_BUILD_ID"), HELPER_DEADLINE).await
}

async fn status(
    child: &mut Option<HelperSupervisor>,
    executable: &Path,
) -> Result<HelperStatus, SupervisorError> {
    if let Some(supervisor) = child {
        let result = supervisor.refresh_status(HELPER_DEADLINE).await;
        if result.is_err() {
            child.take();
        }
        return result;
    }

    let supervisor = start(executable).await?;
    let status = supervisor.status().clone();
    *child = Some(supervisor);
    Ok(status)
}

async fn probe(
    child: &mut Option<HelperSupervisor>,
    call: ProbeCall,
    active: &ActiveProbe,
    statuses: &mut mpsc::Receiver<StatusCall>,
    stopping: watch::Receiver<bool>,
) {
    let registered = if let Ok(mut active) = active.lock() {
        *active = Some((call.input.session_id.clone(), call.cancel));
        true
    } else {
        false
    };
    let mut control = ProbeControl::new(statuses, stopping);
    let result = if registered {
        let result = probe_on_child(
            child,
            &call.executable,
            call.input,
            call.cancellation,
            call.on_event,
            &call.reply,
            &mut control,
        )
        .await;
        if let Ok(mut active) = active.lock() {
            active.take();
        }
        result
    } else {
        Err(SupervisorError::ResponseMismatch)
    };
    let retire = result.is_err();
    let _ = call.reply.send(result.map_err(talos_probe_error));
    if control.has_status()
        && let Some(supervisor) = child.as_mut()
        && !control.drain_status(supervisor, retire).await
    {
        child.take();
    }
}

async fn probe_on_child(
    child: &mut Option<HelperSupervisor>,
    executable: &Path,
    input: TalosProbeInput,
    cancellation: watch::Receiver<bool>,
    on_event: ProbeEvents,
    reply: &oneshot::Sender<Result<(), ApplicationErrorDto>>,
    control: &mut ProbeControl<'_>,
) -> Result<(), SupervisorError> {
    if child.is_none() {
        *child = Some(start(executable).await?);
    }
    let Some(supervisor) = child.as_mut() else {
        return Err(SupervisorError::ChildExited);
    };
    if reply.is_closed() || control.is_stopping() {
        return Err(SupervisorError::ChildExited);
    }
    if !supervisor
        .status()
        .capabilities
        .iter()
        .any(|capability| capability == "talos_probe")
    {
        return Err(SupervisorError::CapabilityMissing);
    }
    let result = supervisor
        .probe_with_control(
            input,
            cancellation,
            on_event,
            PROBE_STARTUP_DEADLINE,
            control,
        )
        .await;
    if result.is_err() && !control.has_status() {
        child.take();
    }
    result
}
