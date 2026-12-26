//! Contract for live helper status while a synthetic Talos stream is active.

use bronzepilot::{
    contracts::{HelperCapability, HelperState, TalosProbeEventDto, TalosProbeState},
    helper::service::HelperService,
    talos::TalosSessionStore,
};
use std::{
    future::{Future, poll_fn},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    task::Poll,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};
use zeroize::Zeroizing;

#[path = "support/watcher_cleanup.rs"]
mod watcher_cleanup;
#[path = "support/watcher_launch.rs"]
mod watcher_launch;

mod watcher_contract {
    use std::{io, path::PathBuf};
    /// One safe failure record, without executable paths or command data.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) struct Failure {
        pub(super) stage: Stage,
        pub(super) kind: io::ErrorKind,
        pub(super) code: Option<i32>,
    }

    /// The point at which a launch operation failed.
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Stage {
        InitialSpawn,
        #[cfg(target_os = "linux")]
        RecoveryPreparation,
        #[cfg(target_os = "linux")]
        RecoverySpawn,
        #[cfg(target_os = "linux")]
        RegistrationRollback,
    }

    /// Terminal launch failure and the number of attempted spawns.
    #[derive(Debug)]
    pub(super) struct LaunchError {
        pub(super) attempts: usize,
        pub(super) failures: Vec<Failure>,
    }

    /// Owns the launched watcher and identifies the executable used by the fixture.
    #[derive(Debug)]
    pub(super) struct Launch {
        pub(super) child: tokio::process::Child,
        pub(super) executable: PathBuf,
        pub(super) attempts: usize,
        pub(super) initial_busy: bool,
    }
}

fn spawn_owned_watcher(path: &Path) -> std::io::Result<tokio::process::Child> {
    tokio::process::Command::new(path)
        .arg("watch-stderr")
        .kill_on_drop(true)
        .spawn()
}

fn fixture_entries(directory: &Path) -> std::collections::BTreeSet<PathBuf> {
    std::fs::read_dir(directory)
        .unwrap_or_else(|e| panic!("read fixture entries: {e}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("read fixture entry: {e}"))
                .path()
        })
        .filter(|path| {
            path.file_name()
                .is_none_or(|name| name != "watcher-started")
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn assert_prepared_watcher(
    peer: &Peer,
    watcher: &Path,
    baseline: &std::collections::BTreeSet<PathBuf>,
    path: &Path,
) {
    use std::os::unix::fs::MetadataExt;
    assert!(
        path.parent() == Some(peer.dir.path()),
        "recovery executable must remain in the fixture"
    );
    assert!(
        path != watcher,
        "recovery executable must differ from the watcher"
    );
    assert!(
        path != peer.executable,
        "recovery executable must differ from the peer"
    );
    let metadata = std::fs::metadata(path).unwrap_or_else(|e| panic!("prepared watcher: {e}"));
    assert!(metadata.is_file());
    for original in [watcher, peer.executable.as_path()] {
        let other =
            std::fs::metadata(original).unwrap_or_else(|e| panic!("original executable: {e}"));
        assert_ne!((metadata.dev(), metadata.ino()), (other.dev(), other.ino()));
    }
    let mut expected = baseline.clone();
    assert!(expected.insert(path.to_owned()));
    assert!(
        fixture_entries(peer.dir.path()) == expected,
        "fixture must contain exactly one recovery executable"
    );
}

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
        std::fs::copy(
            &executable,
            dir.path()
                .join(format!("watcher{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap_or_else(|e| panic!("copy owned descendant watcher: {e}"));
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

    #[cfg(target_os = "linux")]
    fn original_pid(&self) -> u32 {
        let pids: Vec<u32> = std::fs::read_dir(self.dir.path())
            .unwrap_or_else(|e| panic!("list launches: {e}"))
            .filter_map(Result::ok)
            .filter_map(|entry| {
                entry
                    .file_name()
                    .to_str()?
                    .strip_prefix("launch-")?
                    .parse()
                    .ok()
            })
            .collect();
        assert_eq!(pids.len(), 1, "exactly one original helper must be running");
        pids[0]
    }

    #[cfg(target_os = "linux")]
    async fn descendant_pid(&self) -> u32 {
        let file = self.dir.path().join("descendant-ready");
        timeout(OVERLAP, async {
            loop {
                if let Ok(value) = std::fs::read_to_string(&file)
                    && let Ok(pid) = value.parse::<u32>()
                {
                    return pid;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("descendant PID must be observable"))
    }
}

#[cfg(target_os = "linux")]
fn process_running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .map(|(_, rest)| !rest.starts_with("Z "))
        })
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
async fn wait_process_gone(pid: u32, allow_zombie: bool, bound: Duration) {
    let path = format!("/proc/{pid}/stat");
    timeout(bound, async {
        loop {
            match std::fs::read_to_string(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Ok(stat)
                    if allow_zombie
                        && stat
                            .rsplit_once(") ")
                            .is_some_and(|(_, rest)| rest.starts_with("Z ")) =>
                {
                    return;
                }
                _ => tokio::task::yield_now().await,
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "owned process {pid} must {}",
            if allow_zombie { "exit" } else { "be reaped" }
        )
    });
}

impl Drop for Peer {
    fn drop(&mut self) {
        if self.dir.path().join("watcher-started").exists() {
            let _ = std::fs::write(self.dir.path().join("descendant-release"), b"");
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !self.dir.path().join("descendant-exit").exists()
                && std::time::Instant::now() < deadline
            {
                std::thread::yield_now();
            }
            if !self.dir.path().join("descendant-exit").exists() {
                self.dir.disable_cleanup(true);
                if !std::thread::panicking() {
                    panic!("descendant exit was not confirmed; fixture directory retained");
                }
                return;
            }
        }
        self.dir.disable_cleanup(true);
        if let Err(error) = watcher_cleanup::remove_fixture(self.dir.path()) {
            let kind = error.kind();
            let code = error.raw_os_error();
            if std::thread::panicking() {
                eprintln!("fixture cleanup exhausted; retained; OS kind {kind:?}, code {code:?}");
            } else {
                panic!("fixture cleanup exhausted; retained; OS kind {kind:?}, code {code:?}");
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
    assert!(
        peer.dir.path().join("cancel-received").exists(),
        "shutdown must dispatch cancellation for the active probe"
    );
    assert!(
        timeout(OVERLAP, task)
            .await
            .unwrap_or_else(|_| panic!("probe must settle"))
            .unwrap_or_else(|e| panic!("probe task must not panic: {e}"))
            .is_err()
    );
    assert!(
        timeout(OVERLAP, status)
            .await
            .unwrap_or_else(|_| panic!("status must settle"))
            .unwrap_or_else(|e| panic!("status task must not panic: {e}"))
            .is_err()
    );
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
        "cancel-reply-first",
        "owner",
    );
    next(&mut rx).await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    task.abort();
    match task.await {
        Err(error) if error.is_cancelled() => {}
        Err(error) => panic!("probe task failed without cancellation: {error}"),
        Ok(_) => panic!("probe caller must actually be dropped"),
    }
    let response = timeout(OVERLAP, status)
        .await
        .unwrap_or_else(|_| panic!("pending status must complete after caller drop"))
        .unwrap_or_else(|e| panic!("status task must not panic: {e}"))
        .unwrap_or_else(|e| panic!("status must remain valid: {e:?}"));
    assert_eq!(response.state, HelperState::Ready);
    assert!(
        timeout(OVERLAP, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("probe event channel must close"))
            .is_none()
    );
    ready(&service, &peer).await;
    assert_eq!(
        peer.launches(),
        1,
        "caller drop must not retire the healthy helper"
    );
    timeout(Duration::from_secs(8), service.shutdown())
        .await
        .unwrap_or_else(|_| panic!("shutdown must clean up after the probe caller is dropped"));
    assert!(service.status(&peer.executable).await.is_err());
    assert_eq!(peer.launches(), 1);
}

async fn retained_stderr_case(scenario: &'static str) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (probe, mut events) = probe(service.clone(), peer.executable.clone(), scenario, "owner");
    next(&mut events).await;
    peer.marker("descendant-ready").await;
    #[cfg(target_os = "linux")]
    let (original_pid, descendant_pid) = (peer.original_pid(), peer.descendant_pid().await);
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
    #[cfg(target_os = "linux")]
    let reaped = tokio::spawn(wait_process_gone(
        original_pid,
        false,
        Duration::from_secs(7),
    ));
    let (status_result, probe_result, next_result) = tokio::join!(
        timeout(Duration::from_secs(7), status),
        timeout(Duration::from_secs(7), probe),
        timeout(Duration::from_secs(7), next_status),
    );
    #[cfg(target_os = "linux")]
    reaped
        .await
        .unwrap_or_else(|e| panic!("original helper reaping check: {e}"));
    #[cfg(target_os = "linux")]
    assert!(
        process_running(descendant_pid),
        "descendant must still be running after the helper was reaped"
    );
    #[cfg(target_os = "linux")]
    println!("original helper was reaped while the descendant retained stderr");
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
    #[cfg(target_os = "linux")]
    wait_process_gone(descendant_pid, true, OVERLAP).await;
    service.shutdown().await;
    std::fs::remove_file(&peer.executable)
        .unwrap_or_else(|e| panic!("remove stopped peer executable: {e}"));
    assert!(!peer.executable.exists(), "peer executable must be removed");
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

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cancel_deadline_reaps_helper_while_descendant_keeps_stderr_open() {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let (probe, mut events) = probe(
        service.clone(),
        peer.executable.clone(),
        "desc-cancel-only",
        "owner",
    );
    next(&mut events).await;
    peer.marker("descendant-ready").await;
    let original_pid = peer.original_pid();
    let descendant_pid = peer.descendant_pid().await;
    let s = service.clone();
    let p = peer.executable.clone();
    let status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    assert!(service.stop_talos_probe("owner"));
    peer.marker("cancel-received").await;
    let first_status = timeout(OVERLAP, status)
        .await
        .unwrap_or_else(|_| panic!("status reply must arrive before testing the cancel deadline"))
        .unwrap_or_else(|e| panic!("status task: {e}"))
        .unwrap_or_else(|e| panic!("status reply must be valid: {e:?}"));
    assert_eq!(first_status.state, HelperState::Ready);
    println!("the outstanding status completed before the cancellation deadline check");
    let s = service.clone();
    let p = peer.executable.clone();
    let next_status = tokio::spawn(async move { s.status(&p).await });
    let bound = Duration::from_millis(3800);
    let (reaping, probe_result, next_result) = tokio::join!(
        tokio::spawn(wait_process_gone(original_pid, false, bound)),
        timeout(bound, probe),
        timeout(bound, next_status),
    );
    reaping.unwrap_or_else(|e| panic!("cancelled helper must be reaped: {e}"));
    assert!(
        process_running(descendant_pid),
        "descendant must still be running after the helper was reaped"
    );
    println!("cancelled helper was reaped while the descendant retained stderr");
    assert!(
        probe_result
            .unwrap_or_else(|_| panic!(
                "probe must settle on the cancellation deadline, independently of status"
            ))
            .unwrap_or_else(|e| panic!("probe task: {e}"))
            .is_err()
    );
    assert_eq!(
        next_result
            .unwrap_or_else(|_| panic!("next admission must settle on the cancellation deadline"))
            .unwrap_or_else(|e| panic!("status task: {e}"))
            .unwrap_or_else(|e| panic!("fresh helper status: {e:?}"))
            .state,
        HelperState::Ready
    );
    assert!(!peer.dir.path().join("descendant-exit").exists());
    std::fs::write(peer.dir.path().join("descendant-release"), b"")
        .unwrap_or_else(|e| panic!("release descendant: {e}"));
    peer.marker("descendant-exit").await;
    wait_process_gone(descendant_pid, true, OVERLAP).await;
    service.shutdown().await;
    std::fs::remove_file(&peer.executable)
        .unwrap_or_else(|e| panic!("remove stopped peer executable: {e}"));
    assert!(!peer.executable.exists());
}

#[tokio::test]
async fn descendant_control_waits_for_real_exit_and_removes_executable() {
    descendant_control(false).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn descendant_control_recovers_when_original_watcher_is_busy() {
    descendant_control(true).await;
}

async fn descendant_control(hold_writer: bool) {
    let peer = Peer::build();
    let watcher = peer
        .dir
        .path()
        .join(format!("watcher{}", std::env::consts::EXE_SUFFIX));
    let writer = hold_writer.then(|| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&watcher)
            .unwrap_or_else(|e| panic!("hold watcher writer: {e}"))
    });
    let initial_entries = fixture_entries(peer.dir.path());
    let preparations = std::cell::Cell::new(0);
    let attempts_observed = std::cell::Cell::new(0);
    let initial_busy = std::cell::Cell::new(false);
    let mut paths = Vec::new();
    let mut spawn = |path: &Path| {
        assert!(peer.dir.path().join("watcher-started").exists());
        if attempts_observed.get() == 0 {
            assert!(path == watcher, "first spawn must use the original watcher");
            assert_eq!(preparations.get(), 0);
            assert!(
                fixture_entries(peer.dir.path()) == initial_entries,
                "unexpected fixture entries at initial spawn"
            );
        } else {
            assert_eq!(attempts_observed.get(), 1);
            assert!(
                initial_busy.get(),
                "recovery requires an actual busy result"
            );
            assert_eq!(preparations.get(), 1);
            #[cfg(target_os = "linux")]
            assert_prepared_watcher(&peer, &watcher, &initial_entries, path);
            #[cfg(not(target_os = "linux"))]
            panic!("recovery spawn is only supported on Linux");
        }
        paths.push(path.to_owned());
        let result = spawn_owned_watcher(path);
        if attempts_observed.get() == 0 {
            initial_busy.set(result.as_ref().err().is_some_and(|e| {
                e.kind() == std::io::ErrorKind::ExecutableFileBusy && e.raw_os_error() == Some(26)
            }));
        }
        attempts_observed.set(attempts_observed.get() + 1);
        result
    };
    let mut before_copy = || {
        assert_eq!(attempts_observed.get(), 1);
        assert!(
            initial_busy.get(),
            "preparation requires an actual busy result"
        );
        assert_eq!(preparations.get(), 0);
        assert!(
            fixture_entries(peer.dir.path()) == initial_entries,
            "fixture changed before recovery preparation"
        );
        preparations.set(preparations.get() + 1);
        Ok(())
    };
    let launch = watcher_launch::launch(&peer.executable, &watcher, &mut before_copy, &mut spawn)
        .unwrap_or_else(|e| panic!("start owned synthetic descendant: {e:?}"));
    if hold_writer {
        assert!(
            initial_busy.get(),
            "held writer must cause an actual busy result"
        );
    }
    if initial_busy.get() {
        assert_eq!(preparations.get(), 1);
        assert_eq!(paths.len(), 2);
        assert!(
            paths[0] == watcher,
            "first spawn must use the original watcher"
        );
        assert!(
            paths[1] == launch.executable,
            "second spawn must use the recovery executable"
        );
        assert_eq!(launch.attempts, 2);
        assert!(launch.initial_busy);
    } else {
        assert_eq!(preparations.get(), 0);
        assert!(
            paths == vec![watcher.clone()],
            "uncontended launch must spawn only the original watcher"
        );
        assert_eq!(launch.attempts, 1);
        assert!(!launch.initial_busy);
        assert!(
            launch.executable == watcher,
            "uncontended launch must use the original watcher"
        );
    }
    assert!(peer.dir.path().join("watcher-started").exists());
    let mut child = launch.child;
    peer.marker("descendant-ready").await;
    assert!(
        child
            .try_wait()
            .unwrap_or_else(|e| panic!("inspect descendant: {e}"))
            .is_none()
    );
    std::fs::write(peer.dir.path().join("descendant-release"), b"")
        .unwrap_or_else(|e| panic!("release descendant: {e}"));
    let result = timeout(OVERLAP, child.wait())
        .await
        .unwrap_or_else(|_| panic!("descendant must actually exit after release"))
        .unwrap_or_else(|e| panic!("wait for descendant: {e}"));
    assert!(result.success());
    peer.marker("descendant-exit").await;
    drop(writer);
    std::fs::remove_file(&peer.executable)
        .unwrap_or_else(|e| panic!("remove stopped peer executable: {e}"));
    assert!(!peer.executable.exists());
    let directory = peer.dir.path().to_owned();
    drop(peer);
    assert!(
        !directory.exists(),
        "watcher executable and fixture directory must be removed"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn old_direct_spawn_reports_busy_while_writer_is_open() {
    let peer = Peer::build();
    let watcher = peer.dir.path().join("watcher");
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&watcher)
        .unwrap_or_else(|e| panic!("hold watcher writer: {e}"));
    let error = spawn_owned_watcher(&watcher)
        .err()
        .unwrap_or_else(|| panic!("held watcher must fail"));
    assert_eq!(error.kind(), std::io::ErrorKind::ExecutableFileBusy);
    assert_eq!(error.raw_os_error(), Some(26));
    drop(writer);
    let directory = peer.dir.path().to_owned();
    drop(peer);
    assert!(!directory.exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn busy_watcher_recovers_on_a_distinct_executable() {
    use std::os::unix::fs::MetadataExt;
    let peer = Peer::build();
    let watcher = peer.dir.path().join("watcher");
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&watcher)
        .unwrap_or_else(|e| panic!("hold watcher writer: {e}"));
    let initial_entries = fixture_entries(peer.dir.path());
    let initial_busy = std::cell::Cell::new(false);
    let preparations = std::cell::Cell::new(0);
    let mut attempts = Vec::new();
    let mut spawn = |path: &Path| {
        assert!(peer.dir.path().join("watcher-started").exists());
        if attempts.is_empty() {
            assert_eq!(path, watcher);
            assert_eq!(preparations.get(), 0);
            assert_eq!(fixture_entries(peer.dir.path()), initial_entries);
        } else {
            assert!(initial_busy.get());
            assert_eq!(preparations.get(), 1);
            assert_prepared_watcher(&peer, &watcher, &initial_entries, path);
        }
        let result = spawn_owned_watcher(path);
        if attempts.is_empty() {
            initial_busy.set(result.as_ref().err().is_some_and(|e| {
                e.kind() == std::io::ErrorKind::ExecutableFileBusy && e.raw_os_error() == Some(26)
            }));
        }
        attempts.push((
            path.to_owned(),
            result.as_ref().err().map(|e| (e.kind(), e.raw_os_error())),
        ));
        result
    };
    let mut before_copy = || {
        assert!(initial_busy.get());
        assert_eq!(preparations.get(), 0);
        assert_eq!(fixture_entries(peer.dir.path()), initial_entries);
        preparations.set(preparations.get() + 1);
        Ok(())
    };
    let launch = watcher_launch::launch(&peer.executable, &watcher, &mut before_copy, &mut spawn)
        .unwrap_or_else(|e| panic!("recover a busy watcher: {e:?}"));
    assert_eq!(preparations.get(), 1);
    assert_eq!(attempts.len(), 2);
    assert_eq!(
        attempts[0],
        (
            watcher.clone(),
            Some((std::io::ErrorKind::ExecutableFileBusy, Some(26)))
        )
    );
    assert_eq!(attempts[1], (launch.executable.clone(), None));
    assert_eq!(launch.attempts, 2);
    assert!(launch.initial_busy);
    let identity = |path: &Path| {
        let metadata = std::fs::metadata(path).unwrap_or_else(|e| panic!("fixture metadata: {e}"));
        (metadata.dev(), metadata.ino())
    };
    assert_ne!(identity(&launch.executable), identity(&watcher));
    assert_ne!(identity(&launch.executable), identity(&peer.executable));
    assert_ne!(identity(&watcher), identity(&peer.executable));
    assert!(peer.dir.path().join("watcher-started").exists());
    let mut child = launch.child;
    peer.marker("descendant-ready").await;
    assert!(
        child
            .try_wait()
            .unwrap_or_else(|e| panic!("inspect watcher: {e}"))
            .is_none()
    );
    assert!(std::fs::metadata(&watcher).is_ok());
    std::fs::write(peer.dir.path().join("descendant-release"), b"")
        .unwrap_or_else(|e| panic!("release descendant: {e}"));
    assert!(
        timeout(OVERLAP, child.wait())
            .await
            .unwrap_or_else(|_| panic!("watcher wait timed out"))
            .unwrap_or_else(|e| panic!("wait for watcher: {e}"))
            .success()
    );
    peer.marker("descendant-exit").await;
    drop(writer);
    std::fs::remove_file(&peer.executable).unwrap_or_else(|e| panic!("remove peer: {e}"));
    assert!(!peer.executable.exists());
    let directory = peer.dir.path().to_owned();
    drop(peer);
    assert!(!directory.exists());
}

#[tokio::test]
async fn missing_watcher_reports_original_error_and_removes_fixture() {
    let peer = Peer::build();
    let watcher = peer.dir.path().join("missing-watcher");
    let expected = tokio::process::Command::new(&watcher)
        .arg("watch-stderr")
        .spawn()
        .err()
        .unwrap_or_else(|| panic!("missing watcher must fail"));
    let initial_entries = fixture_entries(peer.dir.path());
    let preparations = std::cell::Cell::new(0);
    let mut paths = Vec::new();
    let mut spawn = |path: &Path| {
        assert!(peer.dir.path().join("watcher-started").exists());
        assert_eq!(fixture_entries(peer.dir.path()), initial_entries);
        paths.push(path.to_owned());
        spawn_owned_watcher(path)
    };
    let mut before_copy = || {
        preparations.set(preparations.get() + 1);
        Ok(())
    };
    let error = watcher_launch::launch(&peer.executable, &watcher, &mut before_copy, &mut spawn)
        .err()
        .unwrap_or_else(|| panic!("missing watcher must not launch"));
    assert_eq!(preparations.get(), 0);
    assert_eq!(paths, vec![watcher]);
    assert_eq!(error.attempts, 1);
    assert_eq!(
        error.failures,
        vec![watcher_contract::Failure {
            stage: watcher_contract::Stage::InitialSpawn,
            kind: expected.kind(),
            code: expected.raw_os_error(),
        }]
    );
    assert!(!peer.dir.path().join("watcher-started").exists());
    let directory = peer.dir.path().to_owned();
    drop(peer);
    assert!(!directory.exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn failed_registration_rollback_is_reported() {
    let peer = Peer::build();
    let watcher = peer.dir.path().join("missing-watcher");
    let marker = peer.dir.path().join("watcher-started");
    let mut spawn = |path: &Path| {
        std::fs::remove_file(&marker).unwrap_or_else(|e| panic!("replace registration: {e}"));
        std::fs::create_dir(&marker).unwrap_or_else(|e| panic!("block rollback: {e}"));
        spawn_owned_watcher(path)
    };
    let result = watcher_launch::launch(&peer.executable, &watcher, &mut || Ok(()), &mut spawn);
    if marker.is_dir() {
        std::fs::remove_dir(&marker).unwrap_or_else(|e| panic!("remove inert marker: {e}"));
    }
    let error = result
        .err()
        .unwrap_or_else(|| panic!("failed rollback must be reported"));
    assert_eq!(error.attempts, 1);
    assert_eq!(error.failures.len(), 2);
    assert_eq!(
        error.failures[0].stage,
        watcher_contract::Stage::InitialSpawn
    );
    assert_eq!(error.failures[0].kind, std::io::ErrorKind::NotFound);
    assert_eq!(
        error.failures[1].stage,
        watcher_contract::Stage::RegistrationRollback
    );
    assert_eq!(error.failures[1].code, Some(21));
    let directory = peer.dir.path().to_owned();
    drop(peer);
    assert!(!directory.exists());
}

#[cfg(target_os = "linux")]
async fn recovery_failure_case(prepare: bool) {
    use watcher_contract::{Failure, Stage};
    let peer = Peer::build();
    let watcher = peer.dir.path().join("watcher");
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&watcher)
        .unwrap_or_else(|e| panic!("hold watcher writer: {e}"));
    let initial_entries = fixture_entries(peer.dir.path());
    let initial_busy = std::cell::Cell::new(false);
    let preparations = std::cell::Cell::new(0);
    let mut paths = Vec::new();
    let mut spawn = |path: &Path| {
        assert!(peer.dir.path().join("watcher-started").exists());
        if paths.is_empty() {
            assert_eq!(path, watcher);
            assert_eq!(preparations.get(), 0);
            assert_eq!(fixture_entries(peer.dir.path()), initial_entries);
        } else {
            assert!(initial_busy.get());
            assert_eq!(preparations.get(), 1);
            assert_prepared_watcher(&peer, &watcher, &initial_entries, path);
        }
        paths.push(path.to_owned());
        if paths.len() == 2 {
            Err(std::io::Error::from_raw_os_error(26))
        } else {
            let result = spawn_owned_watcher(path);
            initial_busy.set(result.as_ref().err().is_some_and(|e| {
                e.kind() == std::io::ErrorKind::ExecutableFileBusy && e.raw_os_error() == Some(26)
            }));
            result
        }
    };
    let mut copy_checked = false;
    let mut before_copy = || {
        assert!(initial_busy.get());
        assert_eq!(preparations.get(), 0);
        assert_eq!(fixture_entries(peer.dir.path()), initial_entries);
        preparations.set(preparations.get() + 1);
        copy_checked = true;
        if prepare {
            Err(std::io::Error::from_raw_os_error(5))
        } else {
            Ok(())
        }
    };
    let error = watcher_launch::launch(&peer.executable, &watcher, &mut before_copy, &mut spawn)
        .err()
        .unwrap_or_else(|| panic!("injected recovery failure must fail"));
    let expected_attempts = if prepare { 1 } else { 2 };
    assert!(copy_checked);
    assert_eq!(preparations.get(), 1);
    assert_eq!(paths.len(), expected_attempts);
    assert_eq!(paths[0], watcher);
    if !prepare {
        assert_ne!(paths[1], watcher);
    }
    assert_eq!(error.attempts, expected_attempts);
    assert_eq!(error.failures.len(), 2);
    assert_eq!(
        error.failures[0],
        Failure {
            stage: Stage::InitialSpawn,
            kind: std::io::ErrorKind::ExecutableFileBusy,
            code: Some(26)
        }
    );
    if prepare {
        assert_eq!(
            error.failures[1],
            Failure {
                stage: Stage::RecoveryPreparation,
                kind: std::io::Error::from_raw_os_error(5).kind(),
                code: Some(5)
            }
        );
    } else {
        assert_eq!(
            error.failures[1],
            Failure {
                stage: Stage::RecoverySpawn,
                kind: std::io::ErrorKind::ExecutableFileBusy,
                code: Some(26)
            }
        );
    }
    assert!(!peer.dir.path().join("watcher-started").exists());
    drop(writer);
    let directory = peer.dir.path().to_owned();
    drop(peer);
    assert!(!directory.exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn failed_recovery_preparation_retains_cause() {
    recovery_failure_case(true).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn second_busy_spawn_is_terminal() {
    recovery_failure_case(false).await;
}

#[test]
fn unconfirmed_descendant_exit_preserves_executable() {
    let peer = Peer::build();
    let directory = peer.dir.path().to_owned();
    let executable = peer.executable.clone();
    std::fs::write(directory.join("watcher-started"), b"")
        .unwrap_or_else(|e| panic!("register synthetic watcher: {e}"));
    let result = std::panic::catch_unwind(|| drop(peer));
    assert!(
        result.is_err(),
        "missing wait confirmation must fail cleanup"
    );
    assert!(
        executable.exists(),
        "unconfirmed descendant must retain its executable"
    );
    // This case creates no process; removing the deliberately retained fixture is safe.
    std::fs::remove_dir_all(directory).unwrap_or_else(|e| panic!("remove inert fixture: {e}"));
}

async fn close_during_admission(hold_idle_status: bool) {
    let peer = Peer::build();
    let service = HelperService::default();
    let mut idle_status = if hold_idle_status {
        ready(&service, &peer).await;
        std::fs::write(peer.dir.path().join("hold-idle-status"), b"")
            .unwrap_or_else(|e| panic!("hold idle status: {e}"));
        Some(Box::pin(service.status(&peer.executable)))
    } else {
        None
    };
    if let Some(status) = idle_status.as_mut() {
        poll_fn(|cx| {
            assert!(status.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        peer.marker("idle-status-received").await;
    }
    let sessions = TalosSessionStore::default();
    let config = b"context: synthetic\ncontexts:\n  synthetic:\n    endpoints: [192.0.2.1]\n    nodes: [192.0.2.1]\n    ca: YQ==\n    crt: Yg==\n    key: Yw==\n";
    let id = sessions
        .insert(Zeroizing::new(config.to_vec()))
        .unwrap_or_else(|e| panic!("insert synthetic session: {e:?}"))
        .session_id;
    let input = sessions
        .probe_input(&id, "192.0.2.1")
        .unwrap_or_else(|e| panic!("select synthetic target: {e:?}"));
    let (events, mut received) = mpsc::unbounded_channel();
    let mut call = Box::pin(service.talos_probe(
        &peer.executable,
        input.config,
        input.endpoints,
        input.node,
        input.session_id,
        move |event| events.send(event).map_err(|_| ()),
    ));
    poll_fn(|cx| {
        assert!(
            call.as_mut().poll(cx).is_pending(),
            "admitted probe must yield before owner handoff"
        );
        Poll::Ready(())
    })
    .await;
    assert!(
        !peer.dir.path().join("probe").exists(),
        "session closes before the peer can receive the probe"
    );
    let foreign = service.stop_talos_probe("foreign-session");
    let stopped = service.stop_talos_probe(&id);
    let stopped_at_close = service.stop_talos_probe(&id);
    let removed = sessions
        .remove(&id)
        .unwrap_or_else(|e| panic!("remove synthetic session: {e:?}"));
    if let Some(status) = idle_status.as_mut() {
        std::fs::write(peer.dir.path().join("release-idle-status"), b"")
            .unwrap_or_else(|e| panic!("release idle status: {e}"));
        let response = timeout(OVERLAP, status)
            .await
            .unwrap_or_else(|_| panic!("held status must settle after release"))
            .unwrap_or_else(|e| panic!("held status failed: {e:?}"));
        assert_eq!(response.state, HelperState::Ready);
    }
    let settled = timeout(OVERLAP, &mut call).await;
    let survived = settled.is_err();
    let callback_closed = timeout(OVERLAP, async {
        let mut count = 0;
        let mut valid = true;
        while let Some(event) = received.recv().await {
            count += 1;
            valid &= count <= 1 && event.session_id == id;
        }
        valid
    })
    .await;
    if survived {
        assert!(
            service.stop_talos_probe(&id),
            "cleanup must cancel the leaked subscription"
        );
        timeout(OVERLAP, &mut call)
            .await
            .unwrap_or_else(|_| panic!("cleanup cancellation must finish"))
            .unwrap_or_else(|e| panic!("cleanup cancellation failed: {e:?}"));
    }
    drop(call);
    service.shutdown().await;
    println!(
        "session close: first_stop={stopped}, close_stop={stopped_at_close}, removed={removed}, probe_survived_bound={survived}, callback_closed_before_shutdown={}",
        callback_closed.as_ref().is_ok_and(|valid| *valid)
    );
    assert!(!foreign, "a different session must not cancel the probe");
    assert!(
        stopped && stopped_at_close,
        "the admitted owner must remain cancellable throughout handoff"
    );
    assert!(removed, "close removes the selected session");
    assert!(
        !survived,
        "a closed session must not retain an admitted probe past the cancellation bound"
    );
    assert!(
        callback_closed
            .unwrap_or_else(|_| panic!("probe callback ownership must settle before shutdown")),
        "the synthetic peer emits at most one snapshot, owned by the selected session"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn closing_session_cancels_probe_admitted_before_owner_registration() {
    close_during_admission(false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn closing_session_cancels_probe_while_owner_handles_idle_status() {
    close_during_admission(true).await;
}

async fn close_followup_around_status_drain(wait_for_drain: bool) {
    let peer = Peer::build();
    let service = Arc::new(HelperService::default());
    let sessions = TalosSessionStore::default();
    let config = b"context: synthetic\ncontexts:\n  synthetic:\n    endpoints: [192.0.2.1]\n    nodes: [192.0.2.1]\n    ca: YQ==\n    crt: Yg==\n    key: Yw==\n";
    let id = sessions
        .insert(Zeroizing::new(config.to_vec()))
        .unwrap_or_else(|e| panic!("insert synthetic session: {e:?}"))
        .session_id;
    let input = sessions
        .probe_input(&id, "192.0.2.1")
        .unwrap_or_else(|e| panic!("copy follow-up target: {e:?}"));
    let (events, mut first_events) = mpsc::unbounded_channel();
    let s = service.clone();
    let p = peer.executable.clone();
    let first_id = id.clone();
    let first = tokio::spawn(async move {
        s.talos_probe(
            &p,
            Zeroizing::new(b"cancel-hold-terminal".to_vec()),
            vec!["192.0.2.1".into()],
            "192.0.2.1".into(),
            first_id,
            move |event| events.send(event).map_err(|_| ()),
        )
        .await
    });
    assert_eq!(next(&mut first_events).await.sequence, "0");
    let s = service.clone();
    let p = peer.executable.clone();
    let mut status = tokio::spawn(async move { s.status(&p).await });
    peer.marker("status-1").await;
    assert!(
        service.stop_talos_probe(&id),
        "first session must own the first probe"
    );
    peer.marker("cancel-outcomes-sent").await;
    finished(first).await;
    assert!(
        timeout(OVERLAP, first_events.recv())
            .await
            .unwrap_or_else(|_| panic!("first callback must close before status drain"))
            .is_none()
    );
    assert!(
        !status.is_finished(),
        "the earlier status must still be draining when the first probe completes"
    );
    std::fs::remove_file(peer.dir.path().join("probe"))
        .unwrap_or_else(|e| panic!("clear first probe marker: {e}"));
    if wait_for_drain {
        assert!(
            timeout(Duration::from_secs(7), &mut status)
                .await
                .unwrap_or_else(|_| panic!("held status must time out within its bound"))
                .unwrap_or_else(|e| panic!("status task must not panic: {e}"))
                .is_err()
        );
    }
    let (events, mut followup_events) = mpsc::unbounded_channel();
    let mut followup = Box::pin(service.talos_probe(
        &peer.executable,
        input.config,
        input.endpoints,
        input.node,
        input.session_id,
        move |event| events.send(event).map_err(|_| ()),
    ));
    poll_fn(|cx| {
        assert!(
            followup.as_mut().poll(cx).is_pending(),
            "follow-up must yield before owner handoff"
        );
        Poll::Ready(())
    })
    .await;
    let foreign = service.stop_talos_probe("foreign-session");
    let stopped = service.stop_talos_probe(&id);
    let stopped_at_close = service.stop_talos_probe(&id);
    let removed = sessions
        .remove(&id)
        .unwrap_or_else(|e| panic!("remove synthetic session: {e:?}"));
    let result = timeout(Duration::from_secs(8), &mut followup).await;
    let survived = result.is_err();
    let mut snapshots = 0;
    let callback_closed = timeout(OVERLAP, async {
        while followup_events.recv().await.is_some() {
            snapshots += 1;
        }
    })
    .await
    .is_ok();
    let dispatched = peer.dir.path().join("probe").exists();
    if survived {
        assert!(
            service.stop_talos_probe(&id),
            "cleanup must cancel the leaked follow-up"
        );
        timeout(OVERLAP, &mut followup)
            .await
            .unwrap_or_else(|_| panic!("cleanup cancellation must finish"))
            .unwrap_or_else(|e| panic!("cleanup cancellation failed: {e:?}"));
    }
    drop(followup);
    if !wait_for_drain {
        assert!(
            timeout(Duration::from_secs(7), &mut status)
                .await
                .unwrap_or_else(|_| panic!("held status must time out within its bound"))
                .unwrap_or_else(|e| panic!("status task must not panic: {e}"))
                .is_err()
        );
    }
    service.shutdown().await;
    println!(
        "follow-up close: drain_first={wait_for_drain}, first_stop={stopped}, close_stop={stopped_at_close}, removed={removed}, dispatched={dispatched}, snapshots={snapshots}, survived={survived}, callback_closed_before_shutdown={callback_closed}"
    );
    assert!(
        !foreign,
        "a different session must not cancel the follow-up"
    );
    assert!(
        stopped && stopped_at_close,
        "the waiting follow-up must remain cancellable during the earlier status drain"
    );
    assert!(removed, "close removes the selected session");
    assert!(
        !dispatched,
        "a removed session's follow-up must not reach a helper"
    );
    assert_eq!(
        snapshots, 0,
        "a removed session's follow-up must not produce a snapshot"
    );
    assert!(
        !survived,
        "a removed session's follow-up must settle within the bound"
    );
    assert!(
        callback_closed,
        "the follow-up callback must close before global shutdown"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn closing_followup_session_during_previous_status_drain() {
    close_followup_around_status_drain(false).await;
}

#[tokio::test(flavor = "current_thread")]
async fn closing_followup_session_after_previous_status_drain_control() {
    close_followup_around_status_drain(true).await;
}
