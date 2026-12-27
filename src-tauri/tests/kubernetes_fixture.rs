//! Live preflight and list coverage for the single allowlisted Kubernetes fixture.
//!
//! The test reads credentials only through an explicit file reference, validates
//! the selected context, API endpoint, and CA fingerprint before opening the
//! production Kubernetes adapter, then reads the API version through that
//! adapter, then lists through the restricted reader and cleans up by UID.

#![cfg(feature = "native-test")]

#[path = "support/kubernetes_fixture_admission.rs"]
mod admission;
#[path = "support/kubernetes_fixture_command.rs"]
mod command;
#[path = "support/kubernetes_fixture_contract.rs"]
mod contract;
#[path = "support/kubernetes_fixture_f4.rs"]
mod f4;
#[path = "support/kubernetes_fixture_f4_gate.rs"]
mod f4_gate;
#[path = "support/kubernetes_fixture_ownership.rs"]
mod ownership;
#[path = "support/kubernetes_fixture_request.rs"]
mod request;

use futures_util::FutureExt;
use std::{
    fs,
    io::{Read, Write},
    panic::{AssertUnwindSafe, resume_unwind},
    path::{Path, PathBuf},
    time::Duration,
};

use bronzepilot::{
    kubernetes::{KubernetesSessionStore, PodWatchChange, PodWatchEnd, PodWatchReceiver},
    storage::{StorageRuntime, validate_kubeconfig},
};
use secrecy::{SecretBox, SecretString};
use zeroize::Zeroizing;

use admission::{
    AdmissionError, FixtureConnection, FixtureConnector, ServerVersion, admit, c4_profile,
    validate_manifest,
};
use command::{CommandLimits, ReaderWatch, report, retain_join};
use ownership::{Failure, Limits, OwnedFixture, RunControl, WatchPod, run_owned};
use request::{REQUEST_LIMIT, decode, request};

const EXPECTED_ENDPOINT: &str = "https://10.79.0.1:6443";
const EXPECTED_VERSION: &str = "v1.36.8";
const EXPECTED_CLUSTER_NAME: &str = "bronzepilot-c4";
const EXPECTED_CONTEXT: &str = "admin@bronzepilot-c4";
const EXPECTED_READER_CONTEXT: &str = "reader@bronzepilot-c4";
const EXPECTED_NAMESPACE: &str = "bronzepilot-list-probe";
const EXPECTED_SERVICE_ACCOUNT: &str = "list-reader";
const EXPECTED_ROLE: &str = "list-reader";
const EXPECTED_ROLE_BINDING: &str = "list-reader";
const EXPECTED_POD_PREFIX: &str = "list-probe-";
const EXPECTED_POD_COUNT: usize = 201;
const WATCH_POD_NAME: &str = "watch-probe-primary";
const RESUMED_WATCH_POD_NAME: &str = "watch-probe-resumed";
const MAX_CREDENTIAL_BYTES: u64 = 4 * 1024 * 1024;

#[tokio::test]
#[ignore = "requires the allowlisted Talos/Kubernetes fixture"]
async fn live_fixture_sets_up_restricted_reader_and_cleans_up_by_uid() {
    assert_eq!(
        std::env::consts::OS,
        "linux",
        "the fixture socket authority requires Linux"
    );
    assert!(
        std::env::var_os("KUBECONFIG").is_none(),
        "the live harness must not inherit ambient kube configuration"
    );
    let root = repository_root();
    let profile = c4_profile().unwrap_or_else(|_| panic!("the checked C4 profile must be valid"));
    let manifest_path = std::env::var_os("BRONZEPILOT_KUBERNETES_FIXTURE_MANIFEST")
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("the harness must pass the checked talos-c4.json reference"));
    validate_manifest(&profile, &root, &manifest_path).unwrap_or_else(|_| {
        panic!("the harness must use the checked tests/fixtures/talos-c4.json")
    });
    let kubeconfig_path = external_input("BRONZEPILOT_KUBERNETES_FIXTURE_ADMIN_KUBECONFIG");
    let raw_kubeconfig = read_credential(&kubeconfig_path);
    let admitted = admit(
        &profile,
        &root,
        &manifest_path,
        &raw_kubeconfig,
        &LiveConnector,
    )
    .await
    .unwrap_or_else(|step| panic!("C4 admission refused at {step:?}"));

    let parsed = kube::config::Kubeconfig::from_yaml(
        std::str::from_utf8(&raw_kubeconfig)
            .unwrap_or_else(|_| panic!("the admitted kubeconfig must be UTF-8")),
    )
    .unwrap_or_else(|_| panic!("the admitted kubeconfig must parse"));
    let ca = parsed
        .clusters
        .first()
        .and_then(|entry| entry.cluster.as_ref())
        .and_then(|cluster| cluster.certificate_authority_data.as_deref())
        .unwrap_or_else(|| panic!("the admitted kubeconfig must contain an inline CA"));
    drop(raw_kubeconfig);

    let sessions = KubernetesSessionStore::new();
    let (_cancel, receiver) = tokio::sync::watch::channel(false);
    let result = AssertUnwindSafe(run_owned(
        admitted,
        RunControl {
            limits: Limits::LIVE,
            cancel: receiver,
        },
        async |owned| run_live_checks(owned, &sessions, ca).await,
    ))
    .catch_unwind()
    .await;
    let mut overdue = false;
    let closed = retain_join(Duration::from_secs(5), sessions.shutdown(), || {
        overdue = true;
        report(format_args!(
            "Fixture session shutdown overdue. Operator escalation required."
        ));
    })
    .await;
    match result {
        Ok(result) => result.unwrap_or_else(|failure| panic!("{failure}")),
        Err(payload) => resume_unwind(payload),
    }
    assert!(!overdue, "fixture shutdown exceeded its reporting deadline");
    assert_eq!(closed, Ok(()));
    println!(
        "fixture admin setup, restricted paginated Pod list, and UID-anchored cleanup passed: Kubernetes {} at the allowlisted endpoint",
        profile.git_version
    );
}

struct LiveConnector;
struct LiveConnection {
    sessions: KubernetesSessionStore,
    session_id: String,
}

impl FixtureConnector for LiveConnector {
    type Connection = LiveConnection;

    async fn connect(&self, kubeconfig: &[u8]) -> Result<LiveConnection, AdmissionError> {
        let mut runtime =
            StorageRuntime::open_native_test().map_err(|_| AdmissionError::Connect)?;
        let metadata = validate_kubeconfig(kubeconfig).map_err(|_| AdmissionError::Connect)?;
        let source = SecretBox::new(kubeconfig.to_vec().into_boxed_slice());
        let handle = runtime
            .store_kubeconfig(&metadata, source)
            .map_err(|_| AdmissionError::Connect)?
            .handle;
        let credential = runtime
            .resolve_kubeconfig_credential(&handle)
            .map_err(|_| AdmissionError::Connect)?;
        let sessions = KubernetesSessionStore::new();
        let session = sessions
            .open(&credential)
            .map_err(|_| AdmissionError::Connect)?;
        Ok(LiveConnection {
            sessions,
            session_id: session.session_id,
        })
    }
}

impl FixtureConnection for LiveConnection {
    async fn version(&self) -> Result<ServerVersion, AdmissionError> {
        // Keep the client private to the connector until admission compares the version.
        let client = self
            .sessions
            .client_for_fixture_harness(&self.session_id)
            .map_err(|_| AdmissionError::Connect)?;
        let input = http::Request::get("/version")
            .body(Vec::new())
            .map_err(kube::core::request::Error::BuildRequest);
        let body = request(&client, input, REQUEST_LIMIT)
            .await
            .map_err(|_| AdmissionError::Connect)?;
        decode(&body).map_err(|_| AdmissionError::Connect)
    }

    fn into_client(self) -> Result<kube::Client, AdmissionError> {
        self.sessions
            .client_for_fixture_harness(&self.session_id)
            .map_err(|_| AdmissionError::Connect)
    }
}

async fn run_live_checks(
    owned: &mut OwnedFixture,
    sessions: &KubernetesSessionStore,
    ca: &str,
) -> Result<(), Failure> {
    let reader_kubeconfig = write_reader_kubeconfig(EXPECTED_ENDPOINT, ca, owned.reader_token());
    let mut reader_bytes = read_credential(reader_kubeconfig.path());
    let reader_metadata = validate_kubeconfig(&reader_bytes).unwrap_or_else(|_| {
        panic!("the restricted fixture kubeconfig must pass import validation")
    });
    assert_eq!(reader_metadata.context_name, EXPECTED_READER_CONTEXT);
    let reader_yaml = std::str::from_utf8(&reader_bytes)
        .unwrap_or_else(|_| panic!("the restricted fixture kubeconfig must be UTF-8"));
    let reader_config = kube::config::Kubeconfig::from_yaml(reader_yaml)
        .unwrap_or_else(|_| panic!("the restricted fixture kubeconfig must parse"));
    let reader_user = reader_config
        .auth_infos
        .iter()
        .find(|user| user.name == EXPECTED_SERVICE_ACCOUNT)
        .and_then(|user| user.auth_info.as_ref())
        .unwrap_or_else(|| panic!("the restricted kubeconfig must select its ServiceAccount"));
    assert!(reader_user.token.is_some());
    assert!(reader_user.client_certificate.is_none());
    assert!(reader_user.client_certificate_data.is_none());
    assert!(reader_user.client_key.is_none());
    assert!(reader_user.client_key_data.is_none());
    let mut runtime = StorageRuntime::open_native_test()
        .unwrap_or_else(|_| panic!("isolated in-memory credential storage must open"));
    let reader_source = SecretBox::new(std::mem::take(&mut *reader_bytes).into_boxed_slice());
    let reader_handle = runtime
        .store_kubeconfig(&reader_metadata, reader_source)
        .unwrap_or_else(|_| panic!("the restricted credential must store in isolated memory"))
        .handle;
    let reader_credential = runtime
        .resolve_kubeconfig_credential(&reader_handle)
        .unwrap_or_else(|_| panic!("the restricted fixture credential must resolve"));
    let reader_session = sessions
        .open(&reader_credential)
        .unwrap_or_else(|_| panic!("the restricted fixture session must open"));
    let snapshot = owned
        .wait(sessions.list_pods(&reader_session.session_id, EXPECTED_NAMESPACE, None, None))
        .await?;
    let snapshot =
        snapshot.unwrap_or_else(|_| panic!("restricted paginated Pod list must succeed"));
    assert_eq!(snapshot.items.len(), EXPECTED_POD_COUNT);
    assert!(snapshot.complete);
    assert!(!snapshot.resource_version.is_empty());
    let names = snapshot
        .items
        .iter()
        .map(|pod| pod.name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let expected_names = (0..EXPECTED_POD_COUNT)
        .map(|index| format!("{EXPECTED_POD_PREFIX}{index:03}"))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names.len(),
        EXPECTED_POD_COUNT,
        "list must contain no duplicates"
    );
    assert!(
        names
            .iter()
            .copied()
            .eq(expected_names.iter().map(String::as_str)),
        "list must contain exactly the allowlisted names"
    );
    owned.remove_list_pods().await?;
    run_live_watch_case(owned, sessions, &reader_session.session_id).await?;
    // Report counts and presence flags only. Every projection carries the
    // Kubernetes UID, which the security scan treats as identifying data, so
    // printing a collection built from the snapshot is reported even when only
    // its length is written. The item count is asserted above, so report the
    // asserted allowlist constant instead of reading the collection again.
    println!(
        "restricted list: items={EXPECTED_POD_COUNT}, unique={}, complete={}, resource_version_present={}",
        names.len(),
        snapshot.complete,
        !snapshot.resource_version.is_empty()
    );
    assert_eq!(
        owned
            .join_reader(sessions.close(&reader_session.session_id))
            .await?,
        Ok(true)
    );
    Ok(())
}

async fn run_live_watch_case(
    owned: &mut OwnedFixture,
    sessions: &KubernetesSessionStore,
    reader_session_id: &str,
) -> Result<(), Failure> {
    let subscription_id = owned
        .wait(sessions.start_pod_watch(reader_session_id, EXPECTED_NAMESPACE, None, None))
        .await?
        .unwrap_or_else(|_| panic!("the fixture reader must open a Pod watch"));
    let mut receiver = sessions
        .take_pod_watch_receiver(reader_session_id, &subscription_id)
        .unwrap_or_else(|_| panic!("the live fixture watch receiver must be available"));
    let initial_generation = owned
        .wait(async {
            loop {
                let message = next_watch_message(&mut receiver, Duration::from_secs(60)).await;
                if matches!(message.change, PodWatchChange::SnapshotComplete) {
                    break message.generation;
                }
            }
        })
        .await?;

    let original_uid = owned.create_watch_pod(WatchPod::Primary).await?;
    owned.wait(wait_for_watch_change(&mut receiver, Duration::from_secs(30), |change| {
        matches!(change, PodWatchChange::Upsert(pod) if pod.name == WATCH_POD_NAME && pod.uid == original_uid)
    })).await?;

    owned.mark_watch_pod_running(WatchPod::Primary).await?;
    owned.wait(wait_for_watch_change(&mut receiver, Duration::from_secs(30), |change| {
        matches!(change, PodWatchChange::Upsert(pod) if pod.name == WATCH_POD_NAME && pod.uid == original_uid && pod.phase == "Running")
    })).await?;

    owned.delete_watch_pod(WatchPod::Primary).await?;
    owned.wait(wait_for_watch_change(&mut receiver, Duration::from_secs(30), |change| {
        matches!(change, PodWatchChange::Delete { uid, name } if name == WATCH_POD_NAME && uid == &original_uid)
    })).await?;

    let recreated_uid = owned.create_watch_pod(WatchPod::Primary).await?;
    assert!(
        recreated_uid != original_uid,
        "the recreated watch probe must have a different UID"
    );
    owned.wait(wait_for_watch_change(&mut receiver, Duration::from_secs(30), |change| {
        matches!(change, PodWatchChange::Upsert(pod) if pod.name == WATCH_POD_NAME && pod.uid == recreated_uid)
    })).await?;
    println!("live watch: add, status change, delete, and same-name recreation passed");

    interrupt_fixture_watch(owned, sessions, reader_session_id, &subscription_id).await?;
    let resumed_uid = owned.create_watch_pod(WatchPod::Resumed).await?;
    owned
        .wait(wait_for_resumed_watch_pod(
            &mut receiver,
            initial_generation,
            &resumed_uid,
        ))
        .await?;
    assert_eq!(
        sessions.cancel_pod_watch(reader_session_id, &subscription_id),
        Ok(true)
    );
    assert_eq!(
        owned
            .join_reader(sessions.stop_pod_watch(reader_session_id, &subscription_id))
            .await?,
        Ok(true)
    );
    println!("live watch: recovered after endpoint socket reset and delivered the resumed Pod UID");
    Ok(())
}

#[cfg(target_os = "linux")]
async fn interrupt_fixture_watch(
    owned: &mut OwnedFixture,
    sessions: &KubernetesSessionStore,
    reader_session_id: &str,
    subscription_id: &str,
) -> Result<(), Failure> {
    let remaining = owned.remaining_names();
    use f4::{Client, ExistingReporter, LiveEvidence, LiveReport, LiveTransport};
    let output = LiveReport::open().map_err(|_| socket_failure())?;
    let mut reporter = ExistingReporter { output: &output };
    let mut client = Client::new(LiveTransport::default());
    let mut evidence = LiveEvidence::default();
    let mut lifecycle = LiveCutoff {
        sessions,
        output: Some(&output),
        evidence: Some(&mut evidence),
    };
    owned.interrupt_sockets_f4(&mut client, CommandLimits::LIVE, ReaderWatch {
        sessions,
        session_id: reader_session_id,
        subscription_id,
        latched: &|cutoff| output.note(format_args!("Fixture socket command unresolved. Reader cutoff {cutoff:?}. Cleanup unresolved. Remaining objects {remaining:?}.\n")),
        overdue: &|failure| output.note(format_args!("Fixture reader join overdue ({failure:?}). Operator escalation required.\n")),
    }, &mut reporter, &mut lifecycle).await
}

#[cfg(not(target_os = "linux"))]
async fn interrupt_fixture_watch(
    _owned: &mut OwnedFixture,
    _sessions: &KubernetesSessionStore,
    _reader_session_id: &str,
    _subscription_id: &str,
) -> Result<(), Failure> {
    Err(socket_failure())
}

fn socket_failure() -> Failure {
    Failure {
        step: ownership::Step::SocketCommand,
        cause: ownership::Cause::Failed,
    }
}

#[cfg(target_os = "linux")]
struct LiveCutoff<'a> {
    sessions: &'a KubernetesSessionStore,
    output: Option<&'a f4::LiveReport>,
    evidence: Option<&'a mut dyn f4::SupervisorEvidence>,
}

#[cfg(target_os = "linux")]
impl<'a> f4::UnresolvedLifecycle for LiveCutoff<'a> {
    type Join = std::pin::Pin<Box<dyn Future<Output = ()> + 'a>>;

    fn stop_and_cutoff(&mut self, session: &str, subscription: &str) -> command::ReaderCutoff {
        if matches!(
            self.sessions.cancel_pod_watch(session, subscription),
            Ok(true)
        ) {
            command::ReaderCutoff::Closed
        } else {
            command::ReaderCutoff::Unproved
        }
    }

    fn escalate(&mut self, _cutoff: command::ReaderCutoff) {}

    fn reserve_evidence(&mut self, records: usize, max_bytes: usize) -> Result<(), ()> {
        self.evidence
            .as_mut()
            .ok_or(())?
            .reserve(records, max_bytes)
    }

    fn emit_evidence(&mut self, record: f4::EvidenceRecord) -> Result<(), ()> {
        self.evidence.as_mut().ok_or(())?.emit(record)
    }

    fn evidence_lost(&mut self) {
        if let Some(evidence) = &mut self.evidence {
            evidence.evidence_lost();
        }
    }

    fn begin_join(&mut self, session: &str) -> Self::Join {
        let session = session.to_owned();
        let sessions = self.sessions;
        let output = self.output;
        Box::pin(async move {
            if !matches!(sessions.close(&session).await, Ok(true))
                && let Some(output) = output
            {
                output.note(format_args!("Fixture reader session join unproved.\n"));
            }
        })
    }
}

async fn wait_for_resumed_watch_pod(
    receiver: &mut PodWatchReceiver,
    initial_generation: u64,
    expected_uid: &str,
) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = next_watch_message(receiver, Duration::from_secs(30)).await;
            if message.generation < initial_generation {
                panic!("the recovered watch returned a stale generation");
            }
            match &message.change {
                PodWatchChange::SnapshotBatch(items)
                    if items.iter().any(|pod| pod.uid == expected_uid) =>
                {
                    break;
                }
                PodWatchChange::Upsert(pod) if pod.uid == expected_uid => {
                    break;
                }
                PodWatchChange::Stale => {
                    panic!("the interrupted watch became stale before the resumed Pod arrived");
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the recovered live watch must deliver the resumed Pod"));
}

async fn wait_for_watch_change(
    receiver: &mut PodWatchReceiver,
    deadline: Duration,
    matches: impl Fn(&PodWatchChange) -> bool,
) {
    tokio::time::timeout(deadline, async {
        loop {
            let message = next_watch_message(receiver, deadline).await;
            if matches(&message.change) {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the fixture watch did not deliver the expected change"));
}

async fn next_watch_message(
    receiver: &mut PodWatchReceiver,
    timeout: Duration,
) -> bronzepilot::kubernetes::PodWatchMessage {
    tokio::time::timeout(timeout, receiver.messages.recv())
        .await
        .unwrap_or_else(|_| panic!("the fixture watch event deadline expired"))
        .unwrap_or_else(|| {
            let end = receiver
                .terminal
                .try_recv()
                .ok()
                .unwrap_or(PodWatchEnd::Failed);
            panic!("the fixture watch ended before the expected event: {end:?}")
        })
}

fn write_reader_kubeconfig(
    endpoint: &str,
    certificate_authority_data: &str,
    token: &str,
) -> tempfile::NamedTempFile {
    let config = kube::config::Kubeconfig {
        clusters: vec![kube::config::NamedCluster {
            name: EXPECTED_CLUSTER_NAME.to_owned(),
            cluster: Some(kube::config::Cluster {
                server: Some(endpoint.to_owned()),
                certificate_authority_data: Some(certificate_authority_data.to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        }],
        contexts: vec![kube::config::NamedContext {
            name: EXPECTED_READER_CONTEXT.to_owned(),
            context: Some(kube::config::Context {
                cluster: EXPECTED_CLUSTER_NAME.to_owned(),
                user: Some(EXPECTED_SERVICE_ACCOUNT.to_owned()),
                namespace: Some(EXPECTED_NAMESPACE.to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        }],
        current_context: Some(EXPECTED_READER_CONTEXT.to_owned()),
        kind: Some("Config".to_owned()),
        api_version: Some("v1".to_owned()),
        auth_infos: vec![kube::config::NamedAuthInfo {
            name: EXPECTED_SERVICE_ACCOUNT.to_owned(),
            auth_info: Some(kube::config::AuthInfo {
                token: Some(SecretString::from(token)),
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    };
    let serialized = Zeroizing::new(
        serde_json::to_vec(&config)
            .unwrap_or_else(|_| panic!("the restricted kubeconfig must serialize")),
    );
    let mut file = tempfile::NamedTempFile::new()
        .unwrap_or_else(|_| panic!("a private temporary restricted kubeconfig must be created"));
    file.write_all(serialized.as_slice())
        .unwrap_or_else(|_| panic!("the restricted kubeconfig must be written"));
    file.as_file()
        .sync_all()
        .unwrap_or_else(|_| panic!("the restricted kubeconfig must be flushed"));
    let repository_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| panic!("the repository root must exist"));
    assert!(
        !file.path().starts_with(repository_root),
        "the restricted kubeconfig must stay outside the repository"
    );
    file
}

fn external_input(name: &str) -> PathBuf {
    let path = std::env::var_os(name)
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("the harness must pass the {name} file reference"));
    let canonical = path
        .canonicalize()
        .unwrap_or_else(|_| panic!("the {name} file reference must exist"));
    let root = repository_root();
    assert!(
        !canonical.starts_with(root),
        "the {name} file reference must stay outside the repository"
    );
    canonical
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|root| root.canonicalize().ok())
        .unwrap_or_else(|| panic!("the repository root must resolve"))
}

fn read_credential(path: &Path) -> Zeroizing<Vec<u8>> {
    let metadata = fs::metadata(path)
        .unwrap_or_else(|_| panic!("the explicit kubeconfig metadata must be readable"));
    assert!(
        metadata.is_file(),
        "the explicit kubeconfig must be a regular file"
    );
    assert!(
        metadata.len() > 0 && metadata.len() <= MAX_CREDENTIAL_BYTES,
        "the explicit kubeconfig must fit the documented credential size bound"
    );
    let mut bytes = Zeroizing::new(Vec::new());
    fs::File::open(path)
        .unwrap_or_else(|_| panic!("the explicit kubeconfig must be readable"))
        .take(MAX_CREDENTIAL_BYTES + 1)
        .read_to_end(&mut bytes)
        .unwrap_or_else(|_| panic!("the explicit kubeconfig must be readable"));
    assert!(
        (bytes.len() as u64) <= MAX_CREDENTIAL_BYTES,
        "the explicit kubeconfig grew beyond its bound while being read"
    );
    bytes
}

// Pure preflight: this must run before opening a client or requesting /version.
fn validate_fixture_identity(
    manifest: &serde_json::Value,
    context: Option<&str>,
    endpoint: Option<&str>,
    fingerprint: &str,
) -> Result<(), &'static str> {
    if manifest["fixtureId"].as_str() != Some(EXPECTED_CLUSTER_NAME)
        || manifest["kubernetes"]["expectedServerVersion"].as_str() != Some(EXPECTED_VERSION)
        || manifest["kubernetes"]["contextName"].as_str() != Some(EXPECTED_CONTEXT)
        || context != Some(EXPECTED_CONTEXT)
        || manifest["kubernetes"]["endpoint"].as_str() != Some(EXPECTED_ENDPOINT)
        || endpoint != Some(EXPECTED_ENDPOINT)
        || manifest["kubernetes"]["certificateAuthoritySha256"].as_str() != Some(fingerprint)
    {
        return Err("fixture identity mismatch");
    }
    Ok(())
}

#[test]
fn wrong_fixture_id_version_ca_and_context_are_rejected() {
    let valid = serde_json::json!({
        "fixtureId": EXPECTED_CLUSTER_NAME,
        "kubernetes": {"endpoint": EXPECTED_ENDPOINT, "contextName": EXPECTED_CONTEXT,
            "expectedServerVersion": EXPECTED_VERSION, "certificateAuthoritySha256": "a".repeat(64)}
    });
    assert!(
        validate_fixture_identity(
            &valid,
            Some(EXPECTED_CONTEXT),
            Some(EXPECTED_ENDPOINT),
            &"a".repeat(64)
        )
        .is_ok()
    );
    for field in [
        "fixtureId",
        "expectedServerVersion",
        "certificateAuthoritySha256",
        "contextName",
    ] {
        let mut wrong = valid.clone();
        if field == "fixtureId" {
            wrong[field] = serde_json::json!("wrong");
        } else {
            wrong["kubernetes"][field] = serde_json::json!("b".repeat(64));
        }
        assert!(
            validate_fixture_identity(
                &wrong,
                Some(EXPECTED_CONTEXT),
                Some(EXPECTED_ENDPOINT),
                &"a".repeat(64)
            )
            .is_err()
        );
    }
    assert!(
        validate_fixture_identity(
            &valid,
            Some("wrong-context"),
            Some(EXPECTED_ENDPOINT),
            &"a".repeat(64)
        )
        .is_err()
    );
}
