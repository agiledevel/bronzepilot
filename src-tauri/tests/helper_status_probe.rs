//! Contract for live helper status while a synthetic Talos stream is active.

use bronzepilot::{
    contracts::{HelperCapability, HelperState, TalosProbeEventDto, TalosProbeState},
    helper::service::HelperService,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};
use zeroize::Zeroizing;

const OVERLAP: Duration = Duration::from_secs(3);

struct Peer {
    dir: TempDir,
    executable: PathBuf,
}
impl Peer {
    fn build() -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("temporary peer directory: {e}"));
        let executable = dir
            .path()
            .join(format!("peer{}", std::env::consts::EXE_SUFFIX));
        let helper = Path::new(env!("CARGO_MANIFEST_DIR")).join("../helper");
        let output = Command::new("go")
            .args(["build", "-trimpath", "-ldflags"])
            .arg(format!(
                "-X main.buildIdentity={}",
                env!("BRONZEPILOT_BUILD_ID")
            ))
            .arg("-o")
            .arg(&executable)
            .arg("./testdata/statusprobehelper")
            .current_dir(helper)
            .output()
            .unwrap_or_else(|e| panic!("build synthetic peer: {e}"));
        assert!(
            output.status.success(),
            "synthetic peer build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self { dir, executable }
    }
    async fn marker(&self, name: &str) {
        let path = self.dir.path().join(name);
        timeout(OVERLAP, async {
            while !path.exists() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("peer did not observe {name} while the probe was active"));
    }
    fn release(&self) {
        std::fs::write(self.dir.path().join("release"), b"")
            .unwrap_or_else(|e| panic!("release barrier: {e}"));
    }
    fn launches(&self) -> usize {
        std::fs::read_dir(self.dir.path())
            .unwrap_or_else(|e| panic!("list markers: {e}"))
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("launch-"))
            .count()
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        if self.dir.path().join("descendant-ready").exists() {
            let _ = std::fs::write(self.dir.path().join("descendant-release"), b"");
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !self.dir.path().join("descendant-exit").exists()
                && std::time::Instant::now() < deadline
            {
                std::thread::yield_now();
            }
        }
    }
}

type Probe = JoinHandle<Result<(), bronzepilot::contracts::ApplicationErrorDto>>;
fn probe(
    service: Arc<HelperService>,
    path: PathBuf,
    scenario: &'static str,
    session: &'static str,
) -> (Probe, mpsc::UnboundedReceiver<TalosProbeEventDto>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        service
            .talos_probe(
                &path,
                Zeroizing::new(scenario.as_bytes().to_vec()),
                vec!["192.0.2.1".into()],
                "192.0.2.1".into(),
                session.into(),
                move |event| tx.send(event).map_err(|_| ()),
            )
            .await
    });
    (task, rx)
}
async fn next(rx: &mut mpsc::UnboundedReceiver<TalosProbeEventDto>) -> TalosProbeEventDto {
    timeout(OVERLAP, rx.recv())
        .await
        .unwrap_or_else(|_| panic!("expected a probe event"))
        .unwrap_or_else(|| panic!("probe ended before expected event"))
}
async fn ready(service: &HelperService, peer: &Peer) {
    let status = timeout(OVERLAP, service.status(&peer.executable))
        .await
        .unwrap_or_else(|_| panic!("live status must complete while the probe is active"))
        .unwrap_or_else(|e| panic!("live status failed: {e:?}"));
    assert_eq!(status.state, HelperState::Ready);
    assert_eq!(
        status.build_identity.as_deref(),
        Some(env!("BRONZEPILOT_BUILD_ID"))
    );
    assert_eq!(status.protocol_major, Some(1));
    assert_eq!(
        status.capabilities,
        [HelperCapability::Status, HelperCapability::TalosProbe]
    );
}
async fn finished(task: Probe) {
    timeout(OVERLAP, task)
        .await
        .unwrap_or_else(|_| panic!("probe must finish"))
        .unwrap_or_else(|e| panic!("probe task failed: {e}"))
        .unwrap_or_else(|e| panic!("probe failed: {e:?}"));
}

#[tokio::test]
async fn live_status_during_ordered_probe_on_one_process() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), "normal", "owner");
    let mut sequences = Vec::new();
    for _ in 0..3 {
        sequences.push(next(&mut rx).await.sequence);
    }
    assert!(!task.is_finished());
    ready(&service, &peer).await;
    assert!(!task.is_finished());
    ready(&service, &peer).await;
    sequences.push(next(&mut rx).await.sequence);
    finished(task).await;
    assert_eq!(sequences, ["0", "1", "2", "3"]);
    assert!(
        timeout(OVERLAP, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("event channel must close"))
            .is_none(),
        "the probe must close after its terminal"
    );
    ready(&service, &peer).await;
    service.shutdown().await;
    assert_eq!(peer.launches(), 1);
}

#[tokio::test]
async fn status_during_probe_startup() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), "startup", "owner");
    peer.marker("probe").await;
    assert!(!task.is_finished());
    ready(&service, &peer).await;
    assert_eq!(next(&mut rx).await.sequence, "0");
    finished(task).await;
    service.shutdown().await;
    assert_eq!(peer.launches(), 1);
}

async fn partial_case(scenario: &'static str) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), scenario, "owner");
    assert_eq!(next(&mut rx).await.sequence, "0");
    ready(&service, &peer).await;
    let update = next(&mut rx).await;
    let stale = next(&mut rx).await;
    let replacement = next(&mut rx).await;
    assert_eq!(update.sequence, "1");
    assert_eq!(stale.state, TalosProbeState::Stale);
    assert_eq!(stale.sequence, "1");
    assert_eq!(replacement.sequence, "2");
    assert_eq!(replacement.generation, "2");
    assert!(replacement.snapshot);
    finished(task).await;
    ready(&service, &peer).await;
    service.shutdown().await;
}
#[tokio::test]
async fn status_preserves_partial_header_and_replacement() {
    partial_case("partial").await;
}
#[tokio::test]
async fn status_preserves_partial_body_and_replacement() {
    partial_case("partial-body").await;
}

#[tokio::test]
async fn queued_second_probe_does_not_block_status() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (first, mut events) = probe(service.clone(), peer.executable.clone(), "normal", "owner");
    for _ in 0..3 {
        next(&mut events).await;
    }
    let s = service.clone();
    let p = peer.executable.clone();
    let (started, waiting) = oneshot::channel();
    let second = tokio::spawn(async move {
        let _ = started.send(());
        s.talos_probe(
            &p,
            Zeroizing::new(b"normal".to_vec()),
            vec!["192.0.2.1".into()],
            "192.0.2.1".into(),
            "other".into(),
            |_| Ok(()),
        )
        .await
    });
    waiting
        .await
        .unwrap_or_else(|_| panic!("second probe must reach admission"));
    ready(&service, &peer).await;
    assert!(!first.is_finished());
    assert!(!second.is_finished());
    second.abort();
    ready(&service, &peer).await;
    next(&mut events).await;
    finished(first).await;
    ready(&service, &peer).await;
    service.shutdown().await;
    assert_eq!(peer.launches(), 1);
}

#[tokio::test]
async fn abandoned_status_is_drained_before_next_caller() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), "drop", "owner");
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let first = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    first.abort();
    assert!(
        first.await.is_err(),
        "the first caller must be dropped before its reply"
    );
    let s = service.clone();
    let p = peer.executable.clone();
    let second = tokio::spawn(async move { s.status(&p).await });
    peer.release();
    let result = timeout(OVERLAP, second)
        .await
        .unwrap_or_else(|_| panic!("second status must finish"))
        .unwrap_or_else(|e| panic!("second caller failed: {e}"));
    assert_eq!(
        result
            .unwrap_or_else(|e| panic!("second status failed: {e:?}"))
            .state,
        HelperState::Ready
    );
    finished(task).await;
    ready(&service, &peer).await;
    service.shutdown().await;
    assert_eq!(peer.launches(), 1);
}

#[tokio::test]
async fn overlapping_status_callers_receive_distinct_responses() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), "drop", "owner");
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let first = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    let s = service.clone();
    let p = peer.executable.clone();
    let (started, waiting) = oneshot::channel();
    let second = tokio::spawn(async move {
        let _ = started.send(());
        s.status(&p).await
    });
    waiting
        .await
        .unwrap_or_else(|_| panic!("second status must reach admission"));
    peer.release();
    for status in [first, second] {
        let value = timeout(OVERLAP, status)
            .await
            .unwrap_or_else(|_| panic!("status caller must settle"))
            .unwrap_or_else(|e| panic!("status task: {e}"))
            .unwrap_or_else(|e| panic!("status response: {e:?}"));
        assert_eq!(value.state, HelperState::Ready);
    }
    finished(task).await;
    ready(&service, &peer).await;
    service.shutdown().await;
    assert_eq!(peer.launches(), 1);
}

async fn cancel_case(scenario: &'static str) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), scenario, "owner");
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    assert!(!service.stop_talos_probe("foreign"));
    assert!(!task.is_finished());
    assert!(service.stop_talos_probe("owner"));
    let result = timeout(OVERLAP, status)
        .await
        .unwrap_or_else(|_| panic!("crossing status must settle"))
        .unwrap_or_else(|e| panic!("status task: {e}"));
    assert!(result.is_ok());
    finished(task).await;
    assert!(
        timeout(OVERLAP, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("event channel must close"))
            .is_none(),
        "cancellation must end the probe exactly once"
    );
    ready(&service, &peer).await;
    service.shutdown().await;
}
#[tokio::test]
async fn cancel_reply_before_terminal() {
    cancel_case("cancel-reply-first").await;
}
#[tokio::test]
async fn cancel_terminal_before_reply() {
    cancel_case("cancel-terminal-first").await;
}
#[tokio::test]
async fn natural_end_crosses_unknown_subscription_reply() {
    cancel_case("cancel-natural").await;
}

#[tokio::test]
async fn closed_consumer_cancels_with_status_in_flight() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), "closed", "owner");
    next(&mut rx).await;
    drop(rx);
    ready(&service, &peer).await;
    finished(task).await;
    ready(&service, &peer).await;
    service.shutdown().await;
}

#[tokio::test]
async fn missing_cancel_outcome_terminates_waiters() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(
        service.clone(),
        peer.executable.clone(),
        "cancel-missing",
        "owner",
    );
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    assert!(service.stop_talos_probe("owner"));
    let result = timeout(Duration::from_millis(3000), task).await
        .unwrap_or_else(|_| panic!("missing cancel outcome must retire the child within two seconds plus scheduling margin"))
        .unwrap_or_else(|e| panic!("probe task: {e}"));
    assert!(result.is_err());
    assert!(
        timeout(OVERLAP, status)
            .await
            .unwrap_or_else(|_| panic!("status waiter must settle"))
            .unwrap_or_else(|e| panic!("status task: {e}"))
            .is_err()
    );
    ready(&service, &peer).await;
    assert_eq!(peer.launches(), 2);
    service.shutdown().await;
}

async fn fault_case(scenario: &'static str) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(service.clone(), peer.executable.clone(), scenario, "owner");
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    let error = timeout(Duration::from_secs(7), status)
        .await
        .unwrap_or_else(|_| panic!("live status fault must settle within its deadline"))
        .unwrap_or_else(|e| panic!("status task: {e}"))
        .err()
        .unwrap_or_else(|| panic!("invalid live response must fail"));
    assert_eq!(error.code, "HELPER_UNAVAILABLE");
    assert_eq!(error.action, "get_helper_status");
    assert_eq!(error.target, None);
    assert_eq!(error.retryable, matches!(scenario, "exit" | "withhold"));
    assert!(!format!("{error:?}").contains("synthetic-secret-marker"));
    let probe_result = timeout(OVERLAP, task)
        .await
        .unwrap_or_else(|_| panic!("probe waiter must settle"))
        .unwrap_or_else(|e| panic!("probe task: {e}"));
    let probe_error = probe_result
        .err()
        .unwrap_or_else(|| panic!("the active probe must fail with its retired child"));
    assert_eq!(probe_error.action, "start_talos_probe");
    assert!(!format!("{probe_error:?}").contains("synthetic-secret-marker"));
    ready(&service, &peer).await;
    assert_eq!(peer.launches(), 2);
    service.shutdown().await;
}
#[tokio::test]
async fn wrong_status_id_retires_child() {
    fault_case("wrong-id").await;
}
#[tokio::test]
async fn wrong_status_kind_retires_child() {
    fault_case("wrong-kind").await;
}
#[tokio::test]
async fn wrong_status_build_retires_child() {
    fault_case("wrong-build").await;
}
#[tokio::test]
async fn child_exit_retires_child() {
    fault_case("exit").await;
}
#[tokio::test]
async fn status_deadline_survives_event_traffic() {
    fault_case("withhold").await;
}

#[tokio::test]
async fn shutdown_interrupts_inflight_work_without_restart() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(
        service.clone(),
        peer.executable.clone(),
        "shutdown",
        "owner",
    );
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    timeout(Duration::from_secs(8), service.shutdown())
        .await
        .unwrap_or_else(|_| panic!("shutdown must finish despite withheld replies"));
    assert!(timeout(OVERLAP, task).await.is_ok());
    assert!(timeout(OVERLAP, status).await.is_ok());
    assert!(
        service.status(&peer.executable).await.is_err(),
        "shutdown closes admission"
    );
    assert_eq!(peer.launches(), 1);
}

#[tokio::test]
async fn dropping_probe_caller_then_shutdown_cleans_up() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (task, mut rx) = probe(
        service.clone(),
        peer.executable.clone(),
        "shutdown",
        "owner",
    );
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    task.abort();
    timeout(Duration::from_secs(8), service.shutdown())
        .await
        .unwrap_or_else(|_| panic!("shutdown must clean up after the probe caller is dropped"));
    assert!(timeout(OVERLAP, status).await.is_ok());
    assert!(service.status(&peer.executable).await.is_err());
    assert_eq!(peer.launches(), 1);
}

async fn retained_stderr_case(scenario: &'static str) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (probe, mut events) = probe(service.clone(), peer.executable.clone(), scenario, "owner");
    next(&mut events).await;
    peer.marker("descendant-ready").await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    let s = service.clone();
    let p = peer.executable.clone();
    let (started, waiting) = oneshot::channel();
    let next_status = tokio::spawn(async move {
        let _ = started.send(());
        s.status(&p).await
    });
    waiting
        .await
        .unwrap_or_else(|_| panic!("next status caller must start"));
    if scenario == "desc-cancel" {
        assert!(service.stop_talos_probe("owner"));
        peer.marker("cancel-received").await;
    }
    let (status_result, probe_result, next_result) = tokio::join!(
        timeout(Duration::from_secs(7), status),
        timeout(Duration::from_secs(7), probe),
        timeout(Duration::from_secs(7), next_status),
    );
    let status_result = status_result
        .unwrap_or_else(|_| panic!("status waiter must settle while descendant retains stderr"))
        .unwrap_or_else(|e| panic!("status task: {e}"));
    assert!(status_result.is_err());
    let probe_result = probe_result
        .unwrap_or_else(|_| panic!("probe waiter must settle while descendant retains stderr"))
        .unwrap_or_else(|e| panic!("probe task: {e}"));
    assert!(probe_result.is_err());
    let next_result = next_result
        .unwrap_or_else(|_| panic!("next admission must settle while descendant retains stderr"))
        .unwrap_or_else(|e| panic!("next status task: {e}"))
        .unwrap_or_else(|e| panic!("next status must start a fresh helper: {e:?}"));
    assert_eq!(next_result.state, HelperState::Ready);
    assert_eq!(peer.launches(), 2);
    assert!(
        !peer.dir.path().join("descendant-exit").exists(),
        "recovery must not depend on descendant exit"
    );
    std::fs::write(peer.dir.path().join("descendant-release"), b"")
        .unwrap_or_else(|e| panic!("release descendant: {e}"));
    peer.marker("descendant-exit").await;
    service.shutdown().await;
}

#[tokio::test]
async fn status_timeout_reaps_child_despite_inherited_stderr() {
    retained_stderr_case("desc-status").await;
}
#[tokio::test]
async fn cancel_timeout_reaps_child_despite_inherited_stderr() {
    retained_stderr_case("desc-cancel").await;
}

#[tokio::test]
async fn unauthorized_terminal_survives_pending_status_timeout() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (probe, mut events) = probe(
        service.clone(),
        peer.executable.clone(),
        "unauthorized-pending",
        "owner",
    );
    next(&mut events).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    peer.marker("unauthorized-sent").await;
    let result = timeout(Duration::from_secs(7), probe)
        .await
        .unwrap_or_else(|_| panic!("terminal probe must settle"))
        .unwrap_or_else(|e| panic!("probe task: {e}"))
        .err()
        .unwrap_or_else(|| panic!("unauthorized terminal must fail"));
    assert_eq!(result.code, "TALOS_UNAUTHORIZED");
    assert!(!result.retryable);
    assert!(
        timeout(Duration::from_secs(7), status)
            .await
            .unwrap_or_else(|_| panic!("status must settle"))
            .unwrap_or_else(|e| panic!("status task: {e}"))
            .is_err()
    );
    ready(&service, &peer).await;
    service.shutdown().await;
}

async fn cancel_without_status_case(scenario: &'static str) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (probe, mut events) = probe(service.clone(), peer.executable.clone(), scenario, "owner");
    next(&mut events).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    assert!(service.stop_talos_probe("owner"));
    peer.marker("cancel-outcomes-sent").await;
    let result = timeout(OVERLAP, probe)
        .await
        .unwrap_or_else(|_| panic!("both cancel outcomes must settle without the status reply"))
        .unwrap_or_else(|e| panic!("probe task: {e}"));
    assert!(result.is_ok());
    assert!(
        timeout(Duration::from_secs(7), status)
            .await
            .unwrap_or_else(|_| panic!("status must settle"))
            .unwrap_or_else(|e| panic!("status task: {e}"))
            .is_err()
    );
    ready(&service, &peer).await;
    service.shutdown().await;
}
#[tokio::test]
async fn cancel_reply_first_does_not_wait_for_status() {
    cancel_without_status_case("cancel-hold-reply").await;
}
#[tokio::test]
async fn cancel_terminal_first_does_not_wait_for_status() {
    cancel_without_status_case("cancel-hold-terminal").await;
}
