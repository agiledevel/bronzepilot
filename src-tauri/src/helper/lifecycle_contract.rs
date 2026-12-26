//! Test-only observation of helper replacement ordering.

use super::{service::HelperService, supervisor::TEST_LIFECYCLE};
use std::{path::Path, process::Command, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::timeout};
use zeroize::Zeroizing;

#[path = "../../tests/support/watcher_cleanup.rs"]
mod watcher_cleanup;

struct Fixture(tempfile::TempDir);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::write(self.0.path().join("descendant-release"), b"");
        let limit = std::time::Instant::now() + Duration::from_secs(3);
        while self.0.path().join("watcher-started").exists()
            && !self.0.path().join("descendant-exit").exists()
            && std::time::Instant::now() < limit
        {
            std::thread::yield_now();
        }
        if self.0.path().join("watcher-started").exists()
            && !self.0.path().join("descendant-exit").exists()
        {
            self.0.disable_cleanup(true);
            if !std::thread::panicking() {
                panic!("descendant exit was not confirmed; fixture directory retained");
            }
            return;
        }
        self.0.disable_cleanup(true);
        if let Err(error) = watcher_cleanup::remove_fixture(self.0.path()) {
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
async fn marker(path: &Path) {
    timeout(Duration::from_secs(3), async {
        while !path.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("synthetic peer barrier missing"));
}

#[tokio::test]
async fn replacement_starts_only_after_original_reaped() {
    let fixture = Fixture(tempfile::tempdir().unwrap_or_else(|e| panic!("temporary fixture: {e}")));
    let path = fixture
        .0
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
        .arg(&path)
        .arg("./testdata/statusprobehelper")
        .current_dir(helper)
        .output()
        .unwrap_or_else(|e| panic!("build peer: {e}"));
    assert!(output.status.success(), "peer build must succeed");
    std::fs::copy(
        &path,
        fixture
            .0
            .path()
            .join(format!("watcher{}", std::env::consts::EXE_SUFFIX)),
    )
    .unwrap_or_else(|e| panic!("copy watcher: {e}"));
    *TEST_LIFECYCLE
        .lock()
        .unwrap_or_else(|e| panic!("lifecycle observer: {e}")) = Some((path.clone(), Vec::new()));
    let service = Arc::new(HelperService::default());
    let (events, mut received) = mpsc::unbounded_channel();
    let s = service.clone();
    let p = path.clone();
    let probe = tokio::spawn(async move {
        s.talos_probe(
            &p,
            Zeroizing::new(b"desc-status".to_vec()),
            vec!["192.0.2.1".into()],
            "192.0.2.1".into(),
            "owner".into(),
            move |event| events.send(event).map_err(|_| ()),
        )
        .await
    });
    timeout(Duration::from_secs(3), received.recv())
        .await
        .unwrap_or_else(|_| panic!("probe snapshot must arrive"))
        .unwrap_or_else(|| panic!("probe ended before snapshot"));
    marker(&fixture.0.path().join("descendant-ready")).await;
    let s = service.clone();
    let p = path.clone();
    let first = tokio::spawn(async move { s.status(&p).await });
    marker(&fixture.0.path().join("status-1")).await;
    let s = service.clone();
    let p = path.clone();
    let mut second = tokio::spawn(async move { s.status(&p).await });
    let settled = timeout(Duration::from_secs(7), &mut second).await;
    let observed = TEST_LIFECYCLE
        .lock()
        .unwrap_or_else(|e| panic!("lifecycle observer: {e}"))
        .as_ref()
        .map(|(_, events)| events.clone())
        .unwrap_or_default();
    std::fs::write(fixture.0.path().join("descendant-release"), b"")
        .unwrap_or_else(|e| panic!("release descendant: {e}"));
    marker(&fixture.0.path().join("descendant-exit")).await;
    timeout(Duration::from_secs(8), service.shutdown())
        .await
        .unwrap_or_else(|_| panic!("shutdown must finish"));
    first.abort();
    probe.abort();
    *TEST_LIFECYCLE
        .lock()
        .unwrap_or_else(|e| panic!("lifecycle observer: {e}")) = None;
    assert!(
        settled.is_ok(),
        "replacement admission must settle while descendant holds stderr; lifecycle: {observed:?}"
    );
    assert_eq!(
        observed,
        ["start", "reaped", "start"],
        "original reaping must precede replacement creation"
    );
    std::fs::remove_file(&path)
        .unwrap_or_else(|e| panic!("remove peer executable after descendant exit: {e}"));
    assert!(!path.exists());
}
