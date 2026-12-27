//! Locked contract of TP04a (#39). Everything is synthetic: the API below is in
//! memory, opens no socket, and certificates are generated per test.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{FutureExt, future::BoxFuture};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::admission::{
    AdmissionError, AdmittedFixture, FixtureConnection, FixtureConnector, FixtureProfile,
    ManifestForm, ServerVersion, admit, c4_profile,
};
use super::ownership::{
    Cause, Failure, Limits, OwnedFixture, RunControl, RunFailure, Step, WatchPod, run_owned,
};

#[cfg(unix)]
#[path = "kubernetes_fixture_contract_command.rs"]
mod command;

const C4_MANIFEST: &str = "tests/fixtures/talos-c4.json";
const C4_REVIEWED: &str = include_str!("../../../tests/fixtures/talos-c4.json");
const NAMESPACE: &str = "bronzepilot-list-probe";
const LIVE_TEST: &str = "live_fixture_sets_up_restricted_reader_and_cleans_up_by_uid";
const SERVER_TEXT: &str = "synthetic-server-message";
const READER_TOKEN: &str = "synthetic-reader-token";
/// The plan limit, for stored objects and for recorded requests alike; one more
/// of either fails the test.
const MAX_RECORDS: usize = 2048;

const NAMESPACE_PATH: &str = "/api/v1/namespaces/bronzepilot-list-probe";
const ACCOUNT_PATH: &str = "/api/v1/namespaces/bronzepilot-list-probe/serviceaccounts/list-reader";
const ROLE_PATH: &str =
    "/apis/rbac.authorization.k8s.io/v1/namespaces/bronzepilot-list-probe/roles/list-reader";
const BINDING_PATH: &str =
    "/apis/rbac.authorization.k8s.io/v1/namespaces/bronzepilot-list-probe/rolebindings/list-reader";
const PODS_PATH: &str = "/api/v1/namespaces/bronzepilot-list-probe/pods";

fn pod_path(name: &str) -> String {
    format!("{PODS_PATH}/{name}")
}

fn list_pod(index: usize) -> String {
    pod_path(&format!("list-probe-{index:03}"))
}

fn token_path() -> String {
    format!("{ACCOUNT_PATH}/token")
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| panic!("the repository root must exist"))
        .canonicalize()
        .unwrap_or_else(|_| panic!("the repository root must resolve"))
}

// ---------------------------------------------------------------------------
// In-memory API
// ---------------------------------------------------------------------------

/// What happens to one chosen request. Each rule applies once.
enum Fault {
    /// Answer 403 without any effect.
    Refuse,
    /// Apply the effect, then drop the response.
    Lose,
    /// Apply the effect, then answer late.
    Delay(Duration),
    /// Signal cancellation, apply the effect, then answer late.
    Cancel(watch::Sender<bool>),
    /// Give the object a new UID before the request is handled.
    ReplaceFirst,
    /// Remove the object before the request is handled.
    VanishFirst,
    /// Handle the request, then create the same object again with a new UID.
    RecreateAfter,
    /// Handle the request, then create a Pod that nobody recorded.
    ForeignPodAfter,
    /// Handle the request, then give the namespace a new UID.
    ReplaceNamespaceAfter,
    /// Accept the delete but keep the object.
    Terminating,
    /// Answer the list with a continuation token.
    Continued,
    /// Apply the effect and never answer.
    Stall,
    /// Apply the effect, then send a body that never ends, one byte at a time.
    Trickle,
    /// Apply the effect, then send a fast body far beyond any reply's size.
    Flood,
    /// Apply the effect and answer after the caller's limit.
    Late(Duration),
}

/// How the body of an answer is delivered.
#[derive(Clone, Copy, Default, PartialEq)]
enum Shape {
    #[default]
    Whole,
    Stall,
    Trickle,
    Flood,
    Late,
}

/// The most a flooding answer offers, and the most a bounded reader may take.
const FLOOD_BYTES: usize = 64 * 1024 * 1024;
const RETAINED_BYTES: usize = 16 * 1024 * 1024;

/// Which Pod list is answered with a substitute body, once.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ListAt {
    /// The next one.
    Next,
    /// The first one that follows the last child's delete.
    Final,
}

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    query: String,
    delete_uid: Option<String>,
    delete_grace: Option<u64>,
    status: u16,
}

#[derive(Default)]
struct State {
    objects: BTreeMap<String, Value>,
    requests: Vec<Recorded>,
    rules: Vec<(&'static str, String, Fault)>,
    next_uid: u64,
    version: Option<Value>,
    /// The record bound was exceeded; sticky, so that every run can assert it.
    overflowed: bool,
    delayed: usize,
    delayed_completed: usize,
    /// Answer every Pod list that follows the last child's delete with a token.
    continue_after_children: bool,
    continued_after_children: usize,
    pod_list: Option<(ListAt, Value)>,
    pod_lists_substituted: usize,
    namespace_delete_at: Option<std::time::Instant>,
    flooded: usize,
}

impl State {
    fn insert(&mut self, path: &str, mut object: Value) -> Value {
        self.next_uid += 1;
        let name = path.rsplit('/').next().unwrap_or_default();
        object["metadata"]["name"] = json!(name);
        object["metadata"]["uid"] = json!(format!("uid-{}", self.next_uid));
        object["metadata"]["resourceVersion"] = json!(self.next_uid.to_string());
        if self.objects.len() >= MAX_RECORDS && !self.objects.contains_key(path) {
            self.overflowed = true;
        } else {
            self.objects.insert(path.to_owned(), object.clone());
        }
        object
    }

    /// The only way a request is recorded. `false` means over the bound.
    fn record(&mut self, request: Recorded) -> bool {
        if self.requests.len() >= MAX_RECORDS {
            self.overflowed = true;
            return false;
        }
        self.requests.push(request);
        true
    }

    fn replace(&mut self, path: &str) -> String {
        let object = self
            .objects
            .get(path)
            .cloned()
            .unwrap_or_else(|| panic!("the object to replace must exist: {path}"));
        uid_of(&self.insert(path, object))
    }
}

fn uid_of(object: &Value) -> String {
    object["metadata"]["uid"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn status(code: u16) -> (u16, Value) {
    (
        code,
        json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
               "message": SERVER_TEXT, "reason": "Synthetic", "code": code}),
    )
}

#[derive(Clone)]
struct Api {
    state: Arc<Mutex<State>>,
}

impl Api {
    fn new() -> Self {
        Self {
            state: Arc::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("the in-memory API must not be poisoned"))
    }

    fn on(&self, method: &'static str, path: impl Into<String>, fault: Fault) {
        self.state().rules.push((method, path.into(), fault));
    }

    fn exists(&self, path: &str) -> bool {
        self.state().objects.contains_key(path)
    }

    fn uid(&self, path: &str) -> String {
        uid_of(self.state().objects.get(path).unwrap_or(&Value::Null))
    }

    fn object_count(&self) -> usize {
        self.state().objects.len()
    }

    fn requests(&self) -> Vec<Recorded> {
        self.state().requests.clone()
    }

    fn count(&self, method: &str) -> usize {
        self.requests()
            .iter()
            .filter(|request| request.method == method)
            .count()
    }

    fn deletes_of(&self, path: &str) -> usize {
        self.requests()
            .iter()
            .filter(|request| request.method == "DELETE" && request.path == path)
            .count()
    }

    /// Late answers started and completed, read under one lock.
    fn late(&self) -> (usize, usize) {
        let state = self.state();
        (state.delayed, state.delayed_completed)
    }

    /// Bounds held and every late answer reached a caller that still waited.
    fn assert_sound(&self) {
        let state = self.state();
        assert!(!state.overflowed, "in-memory record bound exceeded");
        assert_eq!(
            state.delayed_completed, state.delayed,
            "a request in flight was dropped"
        );
    }

    /// Returns a client and a probe that dies with the last owner of the service.
    fn client(&self) -> (kube::Client, Weak<()>) {
        let alive = Arc::new(());
        let probe = Arc::downgrade(&alive);
        let service = Service {
            api: self.clone(),
            _alive: alive,
        };
        (kube::Client::new(service, "default"), probe)
    }

    /// Applies one request. `None` means that the response is lost.
    fn handle(
        &self,
        method: &str,
        uri: &http::Uri,
        body: &[u8],
    ) -> (Option<(u16, Value)>, Duration, Shape) {
        let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let mut state = self.state();
        let request_path = uri.path().to_owned();
        let query = uri.query().unwrap_or_default().to_owned();
        let is_token = request_path.ends_with("/token");
        let path = if method == "POST" && !is_token {
            let name = body["metadata"]["name"].as_str().unwrap_or_default();
            format!("{request_path}/{name}")
        } else {
            request_path
                .strip_suffix("/status")
                .unwrap_or(&request_path)
                .to_owned()
        };
        let fault = state
            .rules
            .iter()
            .position(|(rule_method, rule_path, _)| {
                *rule_method == method && (rule_path == "*" || *rule_path == path)
            })
            .map(|index| state.rules.remove(index).2);
        let mut delay = Duration::ZERO;
        let mut lose = false;
        let mut shape = Shape::Whole;
        match &fault {
            Some(Fault::Refuse) => {
                let recorded = state.record(Recorded {
                    method: method.to_owned(),
                    path,
                    query,
                    delete_uid: None,
                    delete_grace: None,
                    status: 403,
                });
                return (recorded.then(|| status(403)), delay, shape);
            }
            Some(Fault::Lose) => lose = true,
            Some(Fault::Stall) => shape = Shape::Stall,
            Some(Fault::Trickle) => shape = Shape::Trickle,
            Some(Fault::Flood) => shape = Shape::Flood,
            Some(Fault::Late(duration)) => {
                delay = *duration;
                shape = Shape::Late;
            }
            Some(Fault::Delay(duration)) => delay = *duration,
            Some(Fault::Cancel(sender)) => {
                let _ = sender.send(true);
                delay = Duration::from_millis(50);
            }
            Some(Fault::ReplaceFirst) => {
                state.replace(&path);
            }
            Some(Fault::VanishFirst) => {
                state.objects.remove(&path);
            }
            _ => {}
        }
        let delete_uid = body["preconditions"]["uid"].as_str().map(str::to_owned);
        let delete_grace = body["gracePeriodSeconds"].as_u64();
        let collection = path == PODS_PATH && method == "GET";
        let response = if method == "GET" && path == "/version" {
            (200, state.version.clone().unwrap_or(Value::Null))
        } else if collection {
            let items: Vec<Value> = state
                .objects
                .iter()
                .filter(|(key, _)| key.starts_with(&format!("{PODS_PATH}/")))
                .map(|(_, object)| object.clone())
                .collect();
            let mut list = json!({"apiVersion": "v1", "kind": "PodList",
                "metadata": {"resourceVersion": "1"}, "items": items});
            let child = format!("/namespaces/{NAMESPACE}/");
            let after_children = state.continue_after_children
                && state
                    .requests
                    .iter()
                    .any(|r| r.method == "DELETE" && r.status == 200)
                && !state.objects.keys().any(|key| key.contains(&child));
            if after_children {
                state.continued_after_children += 1;
            }
            if after_children || matches!(fault, Some(Fault::Continued)) {
                list["metadata"]["continue"] = json!("next-page");
            }
            let child_deleted_all = state
                .requests
                .iter()
                .any(|r| r.method == "DELETE" && r.status == 200)
                && !state.objects.keys().any(|key| key.contains(&child));
            if state
                .pod_list
                .as_ref()
                .is_some_and(|(at, _)| *at == ListAt::Next || child_deleted_all)
                && let Some((_, substitute)) = state.pod_list.take()
            {
                state.pod_lists_substituted += 1;
                list = substitute;
            }
            (200, list)
        } else if method == "POST" && is_token {
            (
                201,
                json!({"apiVersion": "authentication.k8s.io/v1", "kind": "TokenRequest",
                    "metadata": {}, "spec": {"audiences": []},
                    "status": {"token": READER_TOKEN,
                               "expirationTimestamp": "2030-01-01T00:00:00Z"}}),
            )
        } else if method == "POST" {
            if state.objects.contains_key(&path) {
                status(409)
            } else {
                (201, state.insert(&path, body))
            }
        } else if let Some(current) = state.objects.get(&path).cloned() {
            match method {
                "GET" => (200, current),
                "PUT" => {
                    let sent = uid_of(&body);
                    if !sent.is_empty() && sent != uid_of(&current) {
                        status(409)
                    } else {
                        let mut updated = current;
                        updated["status"] = body["status"].clone();
                        state.objects.insert(path.clone(), updated.clone());
                        (200, updated)
                    }
                }
                "DELETE" => {
                    if delete_uid
                        .as_ref()
                        .is_some_and(|uid| *uid != uid_of(&current))
                    {
                        status(409)
                    } else {
                        if !matches!(fault, Some(Fault::Terminating)) {
                            state.objects.remove(&path);
                            if path == NAMESPACE_PATH {
                                let child = format!("/namespaces/{NAMESPACE}/");
                                state.objects.retain(|key, _| !key.contains(&child));
                            }
                        }
                        (200, current)
                    }
                }
                _ => status(405),
            }
        } else {
            status(404)
        };
        match fault {
            Some(Fault::RecreateAfter) => {
                state.insert(&path, json!({"metadata": {}}));
            }
            Some(Fault::ForeignPodAfter) => {
                state.insert(&pod_path("foreign-pod"), json!({"metadata": {}}));
            }
            Some(Fault::ReplaceNamespaceAfter) => {
                state.replace(NAMESPACE_PATH);
            }
            _ => {}
        }
        if method == "DELETE" && path == NAMESPACE_PATH {
            state.namespace_delete_at = Some(std::time::Instant::now());
        }
        let recorded = state.record(Recorded {
            method: method.to_owned(),
            path,
            query,
            delete_uid,
            delete_grace,
            status: response.0,
        });
        // A late answer is meant to be abandoned, so it is not counted.
        if !delay.is_zero() && shape != Shape::Late {
            state.delayed += 1;
        }
        ((!lose && recorded).then_some(response), delay, shape)
    }
}

struct Service {
    api: Api,
    _alive: Arc<()>,
}

impl tower::Service<http::Request<kube::client::Body>> for Service {
    type Response = http::Response<TestBody>;
    type Error = std::io::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<kube::client::Body>) -> Self::Future {
        let api = self.api.clone();
        async move {
            let (parts, body) = request.into_parts();
            let bytes = body
                .collect_bytes()
                .await
                .map_err(|_| std::io::Error::other("unreadable request body"))?;
            let (response, delay, shape) = api.handle(parts.method.as_str(), &parts.uri, &bytes);
            if shape == Shape::Stall {
                std::future::pending::<()>().await;
            }
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
                // Reached only if the caller kept polling the request.
                if shape != Shape::Late {
                    api.state().delayed_completed += 1;
                }
            }
            let (code, value) =
                response.ok_or_else(|| std::io::Error::other("synthetic lost response"))?;
            http::Response::builder()
                .status(code)
                .header("content-type", "application/json")
                .body(match shape {
                    Shape::Trickle => TestBody::Trickle(Box::pin(tokio::time::sleep(DRIP))),
                    Shape::Flood => TestBody::Flood(api.clone()),
                    _ => TestBody::Whole(Some(value.to_string().into())),
                })
                .map_err(std::io::Error::other)
        }
        .boxed()
    }
}

const DRIP: Duration = Duration::from_millis(20);

enum TestBody {
    Whole(Option<bytes::Bytes>),
    Trickle(std::pin::Pin<Box<tokio::time::Sleep>>),
    Flood(Api),
}

impl http_body::Body for TestBody {
    type Data = bytes::Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        self: std::pin::Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        let frame = |bytes| Some(Ok(http_body::Frame::data(bytes)));
        match self.get_mut() {
            Self::Whole(body) => Poll::Ready(body.take().and_then(frame)),
            Self::Trickle(sleep) => {
                std::task::ready!(Future::poll(sleep.as_mut(), context));
                sleep.as_mut().reset(tokio::time::Instant::now() + DRIP);
                Poll::Ready(frame(bytes::Bytes::from_static(b" ")))
            }
            Self::Flood(api) => {
                let mut state = api.state();
                if state.flooded >= FLOOD_BYTES {
                    return Poll::Ready(None);
                }
                state.flooded += 64 * 1024;
                context.waker().wake_by_ref();
                Poll::Ready(frame(bytes::Bytes::from(vec![b' '; 64 * 1024])))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Profiles, connector, kubeconfigs
// ---------------------------------------------------------------------------

/// name, node version, image digest, API port, minor.
const KIND: [(&str, &str, &str, u16, &str); 3] = [
    (
        "bronzepilot-k135",
        "v1.35.8",
        "07b2536e30b803ed61d1677a79df6115f798ce64c80f9e22f6ed45afd09323c0",
        16435,
        "35",
    ),
    (
        "bronzepilot-k136",
        "v1.36.4",
        "099e049362a1526b2db71494e1947aae99bd16290d7c895f2b7ea312e3cbfaed",
        16436,
        "36",
    ),
    (
        "bronzepilot-k137",
        "v1.37.0",
        "a1ed56cfb0e7b93589bdf97c8cd566405a265939e3620fc4f5de89adff580ae5",
        16437,
        "37",
    ),
];

fn kind_yaml(name: &str, version: &str, digest: &str, port: u16) -> String {
    format!(
        "kind: Cluster\napiVersion: kind.x-k8s.io/v1alpha4\nname: {name}\nnetworking:\n  \
         apiServerAddress: \"127.0.0.1\"\n  apiServerPort: {port}\nnodes:\n  \
         - role: control-plane\n    image: kindest/node:{version}@sha256:{digest}\n"
    )
}

fn kind_profile(index: usize, ca_sha256: &str) -> FixtureProfile {
    let (name, version, digest, port, minor) = KIND[index];
    let qualified = format!("kind-{name}");
    FixtureProfile {
        form: ManifestForm::KindYaml,
        manifest: format!("tests/fixtures/kind/{name}.yaml"),
        reviewed: kind_yaml(name, version, digest, port),
        context: qualified.clone(),
        cluster: qualified.clone(),
        user: Some(qualified),
        endpoint: format!("https://127.0.0.1:{port}"),
        ca_sha256: ca_sha256.to_owned(),
        git_version: version.to_owned(),
        major: "1".to_owned(),
        minor: minor.to_owned(),
    }
}

/// The C4 profile with every real value except the CA fingerprint.
fn c4_synthetic(ca_sha256: &str) -> FixtureProfile {
    let mut profile =
        c4_profile().unwrap_or_else(|error| panic!("the C4 profile must exist: {error:?}"));
    profile.ca_sha256 = ca_sha256.to_owned();
    profile
}

/// Certificates generated for one test; nothing is stored in the repository.
struct Pki {
    ca: String,
    certificate: String,
    key: String,
    ca_sha256: String,
}

fn pki() -> Pki {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    fn made<T, E>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|_| panic!("synthetic certificate generation must succeed"))
    }
    let mut authority = made(CertificateParams::new(Vec::new()));
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority_key = made(KeyPair::generate());
    let ca = made(authority.self_signed(&authority_key)).pem();
    let client_key = made(KeyPair::generate());
    let issuer = Issuer::from_params(&authority, &authority_key);
    let leaf = made(CertificateParams::new(vec!["synthetic-admin".to_owned()]));
    let client = made(leaf.signed_by(&client_key, &issuer)).pem();
    Pki {
        ca_sha256: Sha256::digest(ca.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        ca: STANDARD.encode(&ca),
        certificate: STANDARD.encode(client),
        key: STANDARD.encode(client_key.serialize_pem()),
    }
}

/// The exact kubeconfig of one profile, as JSON (a YAML subset).
fn kubeconfig(profile: &FixtureProfile, pki: &Pki) -> Value {
    let user = profile
        .user
        .clone()
        .unwrap_or_else(|| profile.context.clone());
    json!({
        "apiVersion": "v1", "kind": "Config", "current-context": profile.context,
        "clusters": [{"name": profile.cluster, "cluster": {
            "server": profile.endpoint, "certificate-authority-data": pki.ca}}],
        "contexts": [{"name": profile.context, "context": {
            "cluster": profile.cluster, "user": user}}],
        "users": [{"name": user, "user": {
            "client-certificate-data": pki.certificate, "client-key-data": pki.key}}],
    })
}

fn version_body(profile: &FixtureProfile) -> Value {
    json!({"gitVersion": profile.git_version, "major": profile.major, "minor": profile.minor,
        "buildDate": "2030-01-01T00:00:00Z", "compiler": "gc", "gitCommit": "synthetic",
        "gitTreeState": "clean", "platform": "linux/amd64"})
}

#[derive(Default)]
struct Counters {
    connects: AtomicUsize,
    handovers: AtomicUsize,
}

struct Connector {
    api: Api,
    counters: Arc<Counters>,
    service: Mutex<Weak<()>>,
}

impl Connector {
    fn new(api: &Api) -> Self {
        Self {
            api: api.clone(),
            counters: Arc::default(),
            service: Mutex::default(),
        }
    }

    fn connects(&self) -> usize {
        self.counters.connects.load(Ordering::SeqCst)
    }

    fn handovers(&self) -> usize {
        self.counters.handovers.load(Ordering::SeqCst)
    }
}

struct Connection {
    client: kube::Client,
    counters: Arc<Counters>,
}

impl FixtureConnector for Connector {
    type Connection = Connection;

    async fn connect(&self, _kubeconfig: &[u8]) -> Result<Connection, AdmissionError> {
        self.counters.connects.fetch_add(1, Ordering::SeqCst);
        let (client, probe) = self.api.client();
        if let Ok(mut service) = self.service.lock() {
            *service = probe;
        }
        Ok(Connection {
            client,
            counters: Arc::clone(&self.counters),
        })
    }
}

impl FixtureConnection for Connection {
    async fn version(&self) -> Result<ServerVersion, AdmissionError> {
        let info = self
            .client
            .apiserver_version()
            .await
            .map_err(|_| AdmissionError::Connect)?;
        Ok(ServerVersion {
            git_version: info.git_version,
            major: info.major,
            minor: info.minor,
        })
    }

    fn into_client(self) -> Result<kube::Client, AdmissionError> {
        self.counters.handovers.fetch_add(1, Ordering::SeqCst);
        Ok(self.client)
    }
}

/// A private repository root that holds the profile's reviewed manifest.
struct Root {
    directory: tempfile::TempDir,
    manifest: PathBuf,
}

fn root_with(profile: &FixtureProfile, bytes: &str) -> Root {
    let directory = tempfile::tempdir().unwrap_or_else(|_| panic!("a scratch root is required"));
    let root = directory
        .path()
        .canonicalize()
        .unwrap_or_else(|_| panic!("the scratch root must resolve"));
    let manifest = root.join(&profile.manifest);
    let parent = manifest
        .parent()
        .unwrap_or_else(|| panic!("the manifest has a parent"));
    fs::create_dir_all(parent).unwrap_or_else(|_| panic!("the manifest directory is required"));
    fs::write(&manifest, bytes).unwrap_or_else(|_| panic!("the manifest must be written"));
    Root {
        directory,
        manifest,
    }
}

impl Root {
    fn path(&self) -> PathBuf {
        self.directory
            .path()
            .canonicalize()
            .unwrap_or_else(|_| panic!("the scratch root must resolve"))
    }
}

async fn attempt(
    profile: &FixtureProfile,
    root: &Root,
    manifest: &Path,
    config: &Value,
    api: &Api,
) -> (Result<AdmittedFixture, AdmissionError>, Connector) {
    let connector = Connector::new(api);
    let result = admit(
        profile,
        &root.path(),
        manifest,
        config.to_string().as_bytes(),
        &connector,
    )
    .await;
    (result, connector)
}

fn all_profiles(pki: &Pki) -> Vec<FixtureProfile> {
    let mut profiles = vec![c4_synthetic(&pki.ca_sha256)];
    profiles.extend((0..KIND.len()).map(|index| kind_profile(index, &pki.ca_sha256)));
    profiles
}

/// Admits the synthetic C4 fixture against `api`.
async fn admitted(api: &Api) -> (AdmittedFixture, Connector) {
    let pki = pki();
    let profile = c4_synthetic(&pki.ca_sha256);
    api.state().version = Some(version_body(&profile));
    let root = root_with(&profile, &profile.reviewed);
    let (result, connector) = attempt(
        &profile,
        &root,
        &root.manifest,
        &kubeconfig(&profile, &pki),
        api,
    )
    .await;
    let fixture = result.unwrap_or_else(|error| panic!("control admission failed: {error:?}"));
    (fixture, connector)
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

fn limits() -> Limits {
    Limits {
        setup: Duration::from_secs(20),
        cleanup: Duration::from_secs(20),
        namespace_gone: Duration::from_secs(5),
        request: Duration::from_secs(20),
    }
}

/// Runs the owned fixture with a cancellation channel and a hard test bound.
async fn run_with<C>(
    api: &Api,
    limits: Limits,
    cancel: watch::Receiver<bool>,
    check: C,
) -> Result<(), RunFailure>
where
    C: AsyncFnOnce(&mut OwnedFixture) -> Result<(), Failure>,
{
    let (fixture, _connector) = admitted(api).await;
    let control = RunControl { limits, cancel };
    let result = tokio::time::timeout(Duration::from_secs(60), run_owned(fixture, control, check))
        .await
        .unwrap_or_else(|_| panic!("the run must end within the test bound"));
    api.assert_sound();
    result
}

async fn run<C>(api: &Api, check: C) -> Result<(), RunFailure>
where
    C: AsyncFnOnce(&mut OwnedFixture) -> Result<(), Failure>,
{
    let (_sender, receiver) = watch::channel(false);
    run_with(api, limits(), receiver, check).await
}

async fn pass(_fixture: &mut OwnedFixture) -> Result<(), Failure> {
    Ok(())
}

fn failed(result: Result<(), RunFailure>) -> RunFailure {
    match result {
        Ok(()) => panic!("the run must fail"),
        Err(failure) => failure,
    }
}

fn succeeded(result: Result<(), RunFailure>) {
    if let Err(failure) = result {
        panic!("the run must succeed: {failure}");
    }
}

/// The failure of a run or of its cleanup carries `cause`.
fn has_cause(failure: &RunFailure, cause: Cause) -> bool {
    [failure.run, failure.cleanup]
        .iter()
        .flatten()
        .any(|entry| entry.cause == cause)
}

fn check_failure() -> Failure {
    Failure {
        step: Step::Check,
        cause: Cause::Failed,
    }
}

/// No delete request at all, and the run says what remains.
fn nothing_deleted(api: &Api, failure: &RunFailure) {
    assert_eq!(api.count("DELETE"), 0, "{failure}");
    assert!(!failure.remaining.is_empty(), "{failure}");
}

// ---------------------------------------------------------------------------
// Controls of the in-memory API itself (these pass without any harness code)
// ---------------------------------------------------------------------------

mod api_control {
    use k8s_openapi::api::{
        authentication::v1::TokenRequest,
        core::v1::{Namespace, Pod, ServiceAccount},
    };
    use kube::api::{DeleteParams, PostParams, Preconditions};

    use super::*;

    #[test]
    fn the_record_bound_covers_every_response_path() {
        let uri = http::Uri::from_static("/version");
        for fault in [None, Some(Fault::Refuse), Some(Fault::Lose)] {
            let api = Api::new();
            for _ in 0..MAX_RECORDS {
                api.handle("GET", &uri, b"");
            }
            assert!(!api.state().overflowed);
            if let Some(fault) = fault {
                api.on("GET", "/version", fault);
            }
            assert!(api.handle("GET", &uri, b"").0.is_none());
            assert!(api.state().overflowed);
            assert_eq!(api.requests().len(), MAX_RECORDS);
        }
        let api = Api::new();
        for index in 0..=MAX_RECORDS {
            api.state()
                .insert(&pod_path(&index.to_string()), json!({"metadata": {}}));
        }
        assert!(api.state().overflowed);
        assert_eq!(api.object_count(), MAX_RECORDS);
    }

    #[tokio::test]
    async fn the_late_continuation_appears_only_after_the_last_child() {
        let api = Api::new();
        let (client, _alive) = api.client();
        let pods: kube::Api<Pod> = kube::Api::namespaced(client, NAMESPACE);
        api.state().continue_after_children = true;
        api.state().insert(&pod_path("a"), json!({"metadata": {}}));
        api.state().insert(&pod_path("b"), json!({"metadata": {}}));
        for (name, continued) in [("a", false), ("b", true)] {
            assert!(pods.delete(name, &DeleteParams::default()).await.is_ok());
            let page = pods.list(&Default::default()).await;
            assert_eq!(
                page.ok().map(|page| page.metadata.continue_.is_some()),
                Some(continued),
                "{name}"
            );
        }
        assert_eq!(api.state().continued_after_children, 1);
    }

    #[tokio::test]
    async fn unfinished_answers_stay_unfinished_and_a_late_one_succeeds() {
        for fault in [Fault::Stall, Fault::Trickle] {
            let api = Api::new();
            let (client, _alive) = api.client();
            api.on("GET", "*", fault);
            let answer =
                tokio::time::timeout(Duration::from_millis(300), client.apiserver_version());
            assert!(answer.await.is_err());
        }
        let api = Api::new();
        let (client, _alive) = api.client();
        api.state().version = Some(version_body(&kind_profile(0, "unused")));
        api.on("GET", "*", Fault::Late(Duration::from_millis(100)));
        assert!(client.apiserver_version().await.is_ok());
        assert_eq!(api.late(), (0, 0), "a late answer is not counted");
        api.on("GET", "*", Fault::Flood);
        assert!(client.apiserver_version().await.is_err());
        assert_eq!(api.state().flooded, FLOOD_BYTES);
    }

    #[tokio::test]
    async fn only_an_awaited_late_answer_counts_as_completed() {
        let api = Api::new();
        let (client, _alive) = api.client();
        api.on("GET", "*", Fault::Delay(Duration::from_millis(200)));
        let dropped = tokio::time::timeout(Duration::from_millis(20), client.apiserver_version());
        assert!(dropped.await.is_err());
        assert_eq!(api.late(), (1, 0));
        api.on("GET", "*", Fault::Delay(Duration::from_millis(20)));
        let _ = client.apiserver_version().await;
        assert_eq!(api.late(), (2, 1));
    }

    #[tokio::test]
    async fn stores_uids_enforces_preconditions_cascades_and_loses_responses() {
        let api = Api::new();
        let (client, alive) = api.client();
        let namespaces: kube::Api<Namespace> = kube::Api::all(client.clone());
        let pods: kube::Api<Pod> = kube::Api::namespaced(client.clone(), NAMESPACE);
        let namespace: Namespace = serde_json::from_value(json!({"metadata": {"name": NAMESPACE}}))
            .unwrap_or_else(|_| panic!("a namespace must deserialize"));
        let pod: Pod = serde_json::from_value(json!({"metadata": {"name": "a"}}))
            .unwrap_or_else(|_| panic!("a Pod must deserialize"));
        assert!(matches!(namespaces.get_opt(NAMESPACE).await, Ok(None)));
        assert!(
            namespaces
                .create(&PostParams::default(), &namespace)
                .await
                .is_ok()
        );
        assert!(pods.create(&PostParams::default(), &pod).await.is_ok());
        let wrong = DeleteParams {
            preconditions: Some(Preconditions {
                uid: Some("uid-0".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(matches!(
            pods.delete("a", &wrong).await,
            Err(kube::Error::Api(response)) if response.code == 409
        ));
        assert!(api.exists(&pod_path("a")));
        assert_eq!(
            api.requests()
                .last()
                .and_then(|r| r.delete_uid.clone())
                .as_deref(),
            Some("uid-0")
        );
        assert!(
            namespaces
                .delete(NAMESPACE, &DeleteParams::default())
                .await
                .is_ok()
        );
        assert_eq!(api.object_count(), 0, "namespace deletion cascades");
        api.state().insert(NAMESPACE_PATH, json!({"metadata": {}}));
        api.state()
            .insert(&pod_path("bare"), json!({"metadata": {}}));
        assert!(matches!(namespaces.get_opt(NAMESPACE).await, Ok(Some(_))));
        let listed = pods.list(&Default::default()).await;
        assert!(matches!(listed, Ok(list) if list.items.len() == 1));
        let params = DeleteParams::default();
        assert!(namespaces.delete(NAMESPACE, &params).await.is_ok());

        let profile = kind_profile(0, "unused");
        api.state().version = Some(version_body(&profile));
        let connector = Connector::new(&api);
        let connection = connector.connect(b"").await;
        let version = match &connection {
            Ok(connection) => connection.version().await.ok(),
            Err(_) => None,
        };
        assert_eq!(
            version.map(|v| v.git_version),
            Some(profile.git_version.clone())
        );
        assert!(connection.and_then(FixtureConnection::into_client).is_ok());
        assert_eq!((connector.connects(), connector.handovers()), (1, 1));

        let accounts: kube::Api<ServiceAccount> = kube::Api::namespaced(client.clone(), NAMESPACE);
        let request = TokenRequest::default();
        let response: Result<TokenRequest, _> = accounts
            .create_subresource("token", "list-reader", &PostParams::default(), &request)
            .await;
        let token = response.ok().and_then(|response| response.status);
        assert_eq!(
            token.and_then(|status| status.token).as_deref(),
            Some(READER_TOKEN)
        );
        drop((accounts, connector));

        api.on("POST", NAMESPACE_PATH, Fault::Lose);
        assert!(
            namespaces
                .create(&PostParams::default(), &namespace)
                .await
                .is_err()
        );
        assert!(
            api.exists(NAMESPACE_PATH),
            "a lost response keeps the effect"
        );
        drop((namespaces, pods, client));
        released(&alive).await;
    }

    #[test]
    fn live_limits_are_the_planned_ones() {
        assert_eq!(Limits::LIVE.setup, Duration::from_secs(300));
        assert_eq!(Limits::LIVE.cleanup, Duration::from_secs(120));
        assert_eq!(Limits::LIVE.namespace_gone, Duration::from_secs(60));
        assert_eq!(Limits::LIVE.request, Duration::from_secs(30));
    }
}

/// Every owner of the in-memory service is gone within one second.
async fn released(alive: &Weak<()>) {
    tokio::time::timeout(Duration::from_secs(1), async {
        while alive.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the in-memory service must be released within one second"));
}

// ---------------------------------------------------------------------------
// Check 3: the ignored live test refuses every kind path
// ---------------------------------------------------------------------------

mod entry {
    use super::*;

    /// Runs this test binary with nothing inherited but the given variables.
    async fn child(arguments: &[&str], variables: &[(&str, &Path)]) -> (bool, String) {
        let executable =
            std::env::current_exe().unwrap_or_else(|_| panic!("the test binary must be known"));
        let mut command = tokio::process::Command::new(executable);
        command.args(arguments).env_clear().kill_on_drop(true);
        // Windows cannot start a process without this one.
        if let Some(value) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", value);
        }
        for (name, value) in variables {
            command.env(name, value);
        }
        let output = tokio::time::timeout(Duration::from_secs(30), command.output())
            .await
            .unwrap_or_else(|_| panic!("the child must end within its bound"))
            .unwrap_or_else(|_| panic!("the child must start"));
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.success(), text)
    }

    /// The credential is never a usable kubeconfig, so no variant can connect.
    async fn live_test(manifest: &str, credential_exists: bool) -> (bool, String) {
        let directory = tempfile::tempdir().unwrap_or_else(|_| panic!("scratch is required"));
        let credential = directory.path().join("admin.yaml");
        if credential_exists {
            fs::write(&credential, "synthetic, not a kubeconfig")
                .unwrap_or_else(|_| panic!("the synthetic file must be written"));
        }
        let manifest = repository_root().join(manifest);
        child(
            &["--ignored", "--exact", LIVE_TEST, "--nocapture"],
            &[
                ("BRONZEPILOT_KUBERNETES_FIXTURE_MANIFEST", &manifest),
                (
                    "BRONZEPILOT_KUBERNETES_FIXTURE_ADMIN_KUBECONFIG",
                    &credential,
                ),
            ],
        )
        .await
    }

    #[tokio::test]
    async fn exactly_one_ignored_test_exists() {
        let (success, text) = child(&["--list", "--ignored"], &[]).await;
        assert!(success, "{text}");
        let listed: Vec<&str> = text
            .lines()
            .filter(|line| line.ends_with(": test"))
            .collect();
        assert_eq!(listed, [format!("{LIVE_TEST}: test")]);
    }

    #[tokio::test]
    async fn control_the_c4_manifest_passes_to_the_credential_check() {
        let (success, text) = live_test(C4_MANIFEST, false).await;
        assert!(!success);
        assert!(text.contains("1 failed"), "{text}");
        assert!(
            text.contains("BRONZEPILOT_KUBERNETES_FIXTURE_ADMIN_KUBECONFIG"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn every_kind_path_fails_with_the_manifest_refusal() {
        for (name, ..) in KIND {
            let path = format!("tests/fixtures/kind/{name}.yaml");
            assert!(
                repository_root().join(&path).is_file(),
                "{path} is checked in"
            );
            for credential_exists in [true, false] {
                let (success, text) = live_test(&path, credential_exists).await;
                assert!(!success);
                assert!(text.contains("1 failed"), "{text}");
                assert!(text.contains("talos-c4.json"), "{text}");
                assert!(!text.contains("ADMIN_KUBECONFIG"), "{text}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The live path uses the tested helpers
// ---------------------------------------------------------------------------

/// A source tripwire, not proof: the live test cannot run offline past the
/// recorded CA fingerprint, so the reviewer still traces the call path.
mod wiring {
    const LIVE_SOURCE: &str = include_str!("../kubernetes_fixture.rs");

    #[test]
    fn the_live_harness_calls_admission_and_owned_cleanup() {
        for call in [
            "c4_profile(",
            "admit(",
            "run_owned(",
            ".remove_list_pods(",
            ".create_watch_pod(",
            ".mark_watch_pod_running(",
            ".delete_watch_pod(",
        ] {
            assert!(
                LIVE_SOURCE.contains(call),
                "the live harness must call {call}"
            );
        }
    }

    /// The source without any white space, so that formatting cannot matter.
    fn compact() -> String {
        LIVE_SOURCE.split_whitespace().collect()
    }

    #[test]
    fn both_socket_commands_keep_their_exact_arguments() {
        let source = compact();
        for arguments in [
            r#""-n","ss","-H","-nt","state","established","dst","10.79.0.1","dport","=",":6443""#,
            r#""-n","ss","-K","state","established","dst","10.79.0.1","dport","=",":6443""#,
        ] {
            assert_eq!(source.matches(arguments).count(), 1, "{arguments}");
        }
        assert!(source.contains(r#"new("sudo")"#));
        assert!(source.contains(".interrupt_sockets("));
        assert!(source.contains("CommandLimits::LIVE"));
    }

    #[test]
    fn the_live_harness_makes_no_blocking_process_call_or_unbounded_shutdown() {
        let source = compact();
        for call in ["std::process::", ".output()", ".status()"] {
            assert!(!source.contains(call), "{call}");
        }
        // The final session shutdown runs under its own five-second limit.
        assert!(source.contains("from_secs(5),sessions.shutdown()"));
    }

    #[test]
    fn the_live_harness_changes_no_object_itself() {
        for call in [
            ".create(",
            ".create_subresource(",
            ".delete(",
            ".delete_collection(",
            ".replace(",
            ".replace_status(",
            ".patch(",
            ".patch_status(",
        ] {
            // `str::replace` takes two arguments and is not used here either.
            assert!(
                !LIVE_SOURCE.contains(call),
                "only ownership may call {call}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Check 4: identity refusals open no connection
// ---------------------------------------------------------------------------

mod identity {
    use super::*;

    async fn refused(
        profile: &FixtureProfile,
        root: &Root,
        manifest: &Path,
        config: &Value,
        expected: AdmissionError,
        case: &str,
    ) {
        let api = Api::new();
        api.state().version = Some(version_body(profile));
        let (result, connector) = attempt(profile, root, manifest, config, &api).await;
        assert_eq!(result.err(), Some(expected), "{case}");
        assert_eq!(connector.connects(), 0, "{case}");
        assert!(api.requests().is_empty(), "{case}");
    }

    /// The untouched inputs are admitted, so each refusal below is meaningful.
    async fn control(profile: &FixtureProfile, pki: &Pki) -> Root {
        let root = root_with(profile, &profile.reviewed);
        let api = Api::new();
        api.state().version = Some(version_body(profile));
        let config = kubeconfig(profile, pki);
        let (result, connector) = attempt(profile, &root, &root.manifest, &config, &api).await;
        assert_eq!(result.err(), None, "control for {}", profile.context);
        assert_eq!(connector.connects(), 1);
        root
    }

    #[tokio::test]
    async fn altered_manifest_bytes_or_path() {
        let pki = pki();
        for profile in all_profiles(&pki) {
            let root = control(&profile, &pki).await;
            let config = kubeconfig(&profile, &pki);
            let elsewhere = root.path().join("copy");
            fs::write(&elsewhere, &profile.reviewed)
                .unwrap_or_else(|_| panic!("the copy must be written"));
            refused(
                &profile,
                &root,
                &elsewhere,
                &config,
                AdmissionError::Manifest,
                "path",
            )
            .await;
            for (case, bytes) in [
                ("appended", format!("{} ", profile.reviewed)),
                ("changed", profile.reviewed.replacen('1', "2", 1)),
            ] {
                assert_ne!(bytes, profile.reviewed);
                let altered = root_with(&profile, &bytes);
                refused(
                    &profile,
                    &altered,
                    &altered.manifest,
                    &config,
                    AdmissionError::Manifest,
                    case,
                )
                .await;
            }
        }
    }

    #[tokio::test]
    async fn altered_kubeconfig() {
        let pki = pki();
        let other = super::pki();
        for profile in all_profiles(&pki) {
            let root = control(&profile, &pki).await;
            let exact = kubeconfig(&profile, &pki);
            let mut cases: Vec<(&str, Value)> = Vec::new();
            let mut change = |case: &'static str, edit: &dyn Fn(&mut Value)| {
                let mut config = exact.clone();
                edit(&mut config);
                assert_ne!(config, exact, "{case}");
                cases.push((case, config));
            };
            change("current context", &|c| {
                c["current-context"] = json!("other")
            });
            change("context name", &|c| {
                c["current-context"] = json!("other");
                c["contexts"][0]["name"] = json!("other");
            });
            change("cluster reference", &|c| {
                c["contexts"][0]["context"]["cluster"] = json!("other");
            });
            change("cluster name", &|c| {
                c["contexts"][0]["context"]["cluster"] = json!("other");
                c["clusters"][0]["name"] = json!("other");
            });
            change("user reference", &|c| {
                c["contexts"][0]["context"]["user"] = json!("other");
            });
            if profile.user.is_some() {
                change("user name", &|c| {
                    c["contexts"][0]["context"]["user"] = json!("other");
                    c["users"][0]["name"] = json!("other");
                });
            }
            for (case, list) in [
                ("extra context", "contexts"),
                ("extra cluster", "clusters"),
                ("extra user", "users"),
            ] {
                change(case, &|c| {
                    let mut extra = c[list][0].clone();
                    extra["name"] = json!("extra");
                    if let Some(entries) = c[list].as_array_mut() {
                        entries.push(extra);
                    }
                });
            }
            change("endpoint", &|c| {
                c["clusters"][0]["cluster"]["server"] = json!("https://127.0.0.1:6443");
            });
            change("CA", &|c| {
                c["clusters"][0]["cluster"]["certificate-authority-data"] = json!(other.ca);
            });
            change("token", &|c| {
                c["users"][0]["user"] = json!({"token": "synthetic"})
            });
            change("token beside certificate", &|c| {
                c["users"][0]["user"]["token"] = json!("synthetic");
            });
            change("basic", &|c| {
                c["users"][0]["user"] = json!({"username": "a", "password": "b"});
            });
            change("basic beside certificate", &|c| {
                c["users"][0]["user"]["username"] = json!("a");
                c["users"][0]["user"]["password"] = json!("b");
            });
            change("exec", &|c| {
                c["users"][0]["user"]["exec"] = json!({"command": "false"})
            });
            change("auth provider", &|c| {
                c["users"][0]["user"]["auth-provider"] = json!({"name": "synthetic"});
            });
            change("token file", &|c| {
                c["users"][0]["user"]["tokenFile"] = json!("/synthetic/token");
            });
            // Otherwise exact inline credentials; only the import boundary can
            // refuse these two.
            change("certificate authority file", &|c| {
                c["clusters"][0]["cluster"]["certificate-authority"] = json!("/synthetic/ca");
            });
            change("insecure TLS", &|c| {
                c["clusters"][0]["cluster"]["insecure-skip-tls-verify"] = json!(true);
            });
            change("certificate file", &|c| {
                c["users"][0]["user"] =
                    json!({"client-certificate": "/synthetic/c", "client-key": "/synthetic/k"});
            });
            for (case, config) in &cases {
                refused(
                    &profile,
                    &root,
                    &root.manifest,
                    config,
                    AdmissionError::Kubeconfig,
                    case,
                )
                .await;
            }
        }
    }

    #[tokio::test]
    async fn another_profiles_kubeconfig() {
        let pki = pki();
        let profiles = all_profiles(&pki);
        for profile in &profiles {
            let root = control(profile, &pki).await;
            for other in profiles
                .iter()
                .filter(|other| other.context != profile.context)
            {
                let config = kubeconfig(other, &pki);
                let case = other.context.as_str();
                refused(
                    profile,
                    &root,
                    &root.manifest,
                    &config,
                    AdmissionError::Kubeconfig,
                    case,
                )
                .await;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Check 5: each version field is compared on its own
// ---------------------------------------------------------------------------

mod version {
    use super::*;

    #[tokio::test]
    async fn exact_tuple_admits_and_each_single_change_refuses() {
        let pki = pki();
        for profile in all_profiles(&pki) {
            let root = root_with(&profile, &profile.reviewed);
            let config = kubeconfig(&profile, &pki);
            for (field, wrong) in [
                (None, ""),
                (Some("gitVersion"), "v1.36.9"),
                (Some("major"), "2"),
                (Some("minor"), "34"),
            ] {
                let api = Api::new();
                let mut body = version_body(&profile);
                if let Some(field) = field {
                    body[field] = json!(wrong);
                }
                api.state().version = Some(body);
                let (result, connector) =
                    attempt(&profile, &root, &root.manifest, &config, &api).await;
                let requests: Vec<(String, String)> = api
                    .requests()
                    .into_iter()
                    .map(|request| (request.method, request.path))
                    .collect();
                assert_eq!(
                    requests,
                    [("GET".to_owned(), "/version".to_owned())],
                    "{field:?}"
                );
                assert_eq!(connector.connects(), 1, "{field:?}");
                if field.is_none() {
                    assert_eq!(result.err(), None, "{}", profile.context);
                    assert_eq!(connector.handovers(), 1);
                } else {
                    assert_eq!(result.err(), Some(AdmissionError::Version), "{field:?}");
                    assert_eq!(connector.handovers(), 0, "{field:?}");
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Check 6: the profiles equal the checked files
// ---------------------------------------------------------------------------

mod mapping {
    use super::*;

    #[test]
    fn c4_profile_equals_the_checked_manifest() {
        let profile =
            c4_profile().unwrap_or_else(|error| panic!("the C4 profile must exist: {error:?}"));
        let manifest: Value = serde_json::from_str(C4_REVIEWED)
            .unwrap_or_else(|_| panic!("the checked manifest must be JSON"));
        let kubernetes = &manifest["kubernetes"];
        assert_eq!(profile.form, ManifestForm::TalosJson);
        assert_eq!(profile.manifest, C4_MANIFEST);
        assert_eq!(profile.reviewed, C4_REVIEWED);
        assert_eq!(
            Some(profile.context.as_str()),
            kubernetes["contextName"].as_str()
        );
        assert_eq!(
            Some(profile.cluster.as_str()),
            manifest["contextName"].as_str()
        );
        assert_eq!(profile.user, None);
        assert_eq!(
            Some(profile.endpoint.as_str()),
            kubernetes["endpoint"].as_str()
        );
        assert_eq!(
            Some(profile.ca_sha256.as_str()),
            kubernetes["certificateAuthoritySha256"].as_str()
        );
        assert_eq!(
            Some(profile.git_version.as_str()),
            kubernetes["expectedServerVersion"].as_str()
        );
        assert_eq!(
            (profile.major.as_str(), profile.minor.as_str()),
            ("1", "36")
        );
    }

    #[tokio::test]
    async fn the_real_c4_profile_refuses_a_synthetic_authority() {
        let pki = pki();
        let profile =
            c4_profile().unwrap_or_else(|error| panic!("the C4 profile must exist: {error:?}"));
        let root = repository_root();
        let api = Api::new();
        let connector = Connector::new(&api);
        let config = kubeconfig(&profile, &pki).to_string();
        let result = admit(
            &profile,
            &root,
            &root.join(C4_MANIFEST),
            config.as_bytes(),
            &connector,
        )
        .await;
        assert_eq!(result.err(), Some(AdmissionError::Kubeconfig));
        assert_eq!(connector.connects(), 0);
    }

    #[tokio::test]
    async fn each_kind_profile_equals_its_checked_file() {
        let pki = pki();
        let root = repository_root();
        for index in 0..KIND.len() {
            let profile = kind_profile(index, &pki.ca_sha256);
            let path = root.join(&profile.manifest);
            assert_eq!(
                fs::read_to_string(&path).ok(),
                Some(profile.reviewed.clone()),
                "{}",
                profile.manifest
            );
            let api = Api::new();
            api.state().version = Some(version_body(&profile));
            let connector = Connector::new(&api);
            let config = kubeconfig(&profile, &pki).to_string();
            let result = admit(&profile, &root, &path, config.as_bytes(), &connector).await;
            assert_eq!(result.err(), None, "{}", profile.manifest);
        }
    }
}

// ---------------------------------------------------------------------------
// Check 7: no delete without proven ownership
// ---------------------------------------------------------------------------

mod ownership {
    use super::*;

    fn children() -> [String; 4] {
        [
            list_pod(0),
            BINDING_PATH.to_owned(),
            ROLE_PATH.to_owned(),
            ACCOUNT_PATH.to_owned(),
        ]
    }

    #[tokio::test]
    async fn a_whole_run_creates_and_removes_exactly_its_objects_by_uid() {
        let api = Api::new();
        let result = run(&api, async |fixture| {
            assert_eq!(fixture.reader_token(), READER_TOKEN);
            assert_eq!(api.object_count(), 205);
            fixture.remove_list_pods().await?;
            assert_eq!(api.object_count(), 4);
            let uid = fixture.create_watch_pod(WatchPod::Primary).await?;
            assert_eq!(uid, api.uid(&pod_path("watch-probe-primary")));
            fixture.mark_watch_pod_running(WatchPod::Primary).await?;
            fixture.delete_watch_pod(WatchPod::Primary).await?;
            let recreated = fixture.create_watch_pod(WatchPod::Primary).await?;
            assert_ne!(recreated, uid);
            fixture.create_watch_pod(WatchPod::Resumed).await?;
            Ok(())
        })
        .await;
        succeeded(result);
        assert_eq!(api.object_count(), 0);
        assert_eq!(api.count("PUT"), 1);
        let requests = api.requests();
        let deletes: Vec<&Recorded> = requests.iter().filter(|r| r.method == "DELETE").collect();
        // 201 list Pods, three watch Pods, three named objects and the namespace.
        // Repeating a delete for an absent object is harmless, so 404 may occur.
        assert_eq!(deletes.iter().filter(|r| r.status == 200).count(), 208);
        assert!(deletes.iter().all(|r| r.delete_uid.is_some()));
        assert!(deletes.iter().all(|r| r.status == 200 || r.status == 404));
        assert_eq!(
            deletes.last().map(|r| r.path.as_str()),
            Some(NAMESPACE_PATH)
        );
        let first_delete = requests.iter().position(|r| r.method == "DELETE");
        let before = &requests[..first_delete.unwrap_or(0)];
        for path in [NAMESPACE_PATH, ACCOUNT_PATH, ROLE_PATH, BINDING_PATH] {
            assert!(
                before.iter().any(|r| r.method == "GET" && r.path == path),
                "{path}"
            );
        }
        assert!(
            before
                .iter()
                .any(|r| r.path == PODS_PATH && r.query.contains("limit=500"))
        );
    }

    #[tokio::test]
    async fn an_existing_namespace_is_never_adopted() {
        let api = Api::new();
        api.state().insert(NAMESPACE_PATH, json!({"metadata": {}}));
        let uid = api.uid(NAMESPACE_PATH);
        let failure = failed(run(&api, pass).await);
        assert_eq!(
            failure.run,
            Some(Failure {
                step: Step::NamespaceCheck,
                cause: Cause::Existing
            })
        );
        assert_eq!(
            api.count("POST") + api.count("DELETE") + api.count("PUT"),
            0
        );
        assert_eq!(api.uid(NAMESPACE_PATH), uid);
    }

    #[tokio::test]
    async fn a_lost_create_response_means_no_delete() {
        for (path, step) in [
            (NAMESPACE_PATH.to_owned(), Step::CreateNamespace),
            (ROLE_PATH.to_owned(), Step::CreateRole),
            (list_pod(100), Step::CreatePod),
        ] {
            let api = Api::new();
            api.on("POST", path.clone(), Fault::Lose);
            let failure = failed(run(&api, pass).await);
            assert_eq!(
                failure.run,
                Some(Failure {
                    step,
                    cause: Cause::ResponseLost
                }),
                "{path}"
            );
            nothing_deleted(&api, &failure);
            assert!(api.exists(&path));
        }
    }

    #[tokio::test]
    async fn a_replacement_or_unknown_object_means_no_delete() {
        let mut targets = vec![
            NAMESPACE_PATH.to_owned(),
            list_pod(200),
            pod_path("foreign-pod"),
        ];
        targets.extend(children());
        for target in targets {
            let api = Api::new();
            let failure = failed(
                run(&api, async |_fixture| {
                    if api.exists(&target) {
                        api.state().replace(&target);
                    } else {
                        api.state().insert(&target, json!({"metadata": {}}));
                    }
                    Ok(())
                })
                .await,
            );
            assert!(
                has_cause(&failure, Cause::OwnershipChanged),
                "{target}: {failure}"
            );
            nothing_deleted(&api, &failure);
            assert!(api.exists(&target));
        }
    }

    #[tokio::test]
    async fn a_further_page_means_no_delete() {
        let api = Api::new();
        api.on("GET", PODS_PATH, Fault::Continued);
        let failure = failed(run(&api, pass).await);
        assert!(has_cause(&failure, Cause::OwnershipChanged), "{failure}");
        nothing_deleted(&api, &failure);
    }

    #[tokio::test]
    async fn a_further_page_at_the_final_check_keeps_the_namespace() {
        let api = Api::new();
        api.state().continue_after_children = true;
        let failure = failed(run(&api, pass).await);
        assert!(api.state().continued_after_children > 0, "{failure}");
        assert!(has_cause(&failure, Cause::OwnershipChanged), "{failure}");
        assert_eq!(api.deletes_of(NAMESPACE_PATH), 0);
        assert!(api.exists(NAMESPACE_PATH));
        assert!(!failure.remaining.is_empty());
    }

    /// An empty Pod list, clean apart from the given list metadata.
    fn empty_list(metadata: Option<Value>) -> Value {
        let mut list = json!({"apiVersion": "v1", "kind": "PodList", "items": []});
        if let Some(metadata) = metadata {
            list["metadata"] = metadata;
        }
        list
    }

    /// Lists that do not show the server's state at a version.
    fn unversioned_lists() -> [(&'static str, Value); 3] {
        [
            ("no metadata", empty_list(None)),
            ("no resourceVersion", empty_list(Some(json!({})))),
            (
                "empty resourceVersion",
                empty_list(Some(json!({"resourceVersion": ""}))),
            ),
        ]
    }

    fn substitute(at: ListAt, list: Value) -> Api {
        let api = Api::new();
        api.state().pod_list = Some((at, list));
        api
    }

    #[tokio::test]
    async fn control_a_complete_empty_list_is_accepted_at_every_preflight() {
        let complete = || empty_list(Some(json!({"resourceVersion": "1"})));
        for (at, removes) in [
            (ListAt::Next, true),
            (ListAt::Next, false),
            (ListAt::Final, false),
        ] {
            let api = substitute(at, complete());
            succeeded(
                run(&api, async |fixture| {
                    if removes {
                        fixture.remove_list_pods().await?;
                        assert_eq!(api.state().pod_lists_substituted, 1);
                    }
                    Ok(())
                })
                .await,
            );
            assert_eq!(api.state().pod_lists_substituted, 1, "{at:?}");
            assert_eq!(api.object_count(), 0, "{at:?}");
        }
    }

    #[tokio::test]
    async fn an_unversioned_list_refuses_list_removal() {
        for (case, list) in unversioned_lists() {
            let api = substitute(ListAt::Next, list);
            let failure = failed(
                run(&api, async |fixture| {
                    let refused = fixture.remove_list_pods().await;
                    assert!(refused.is_err(), "{case}");
                    assert_eq!(api.count("DELETE"), 0, "{case}");
                    refused
                })
                .await,
            );
            assert_eq!(api.state().pod_lists_substituted, 1, "{case}");
            assert_eq!(failure.run.map(|f| f.step), Some(Step::Preflight), "{case}");
            nothing_deleted(&api, &failure);
            assert!(api.exists(NAMESPACE_PATH), "{case}");
        }
    }

    #[tokio::test]
    async fn an_unversioned_list_at_the_first_cleanup_check_means_no_delete() {
        for (case, list) in unversioned_lists() {
            let api = substitute(ListAt::Next, list);
            let failure = failed(run(&api, pass).await);
            assert_eq!(api.state().pod_lists_substituted, 1, "{case}");
            assert_eq!(
                failure.cleanup.map(|f| f.step),
                Some(Step::Preflight),
                "{case}"
            );
            nothing_deleted(&api, &failure);
            assert!(api.exists(NAMESPACE_PATH), "{case}");
        }
    }

    #[tokio::test]
    async fn an_unversioned_list_at_the_final_check_keeps_the_namespace() {
        for (case, list) in unversioned_lists() {
            let api = substitute(ListAt::Final, list);
            let failure = failed(run(&api, pass).await);
            assert_eq!(api.state().pod_lists_substituted, 1, "{case}: {failure}");
            assert_eq!(
                failure.cleanup.map(|f| f.step),
                Some(Step::Preflight),
                "{case}"
            );
            assert_eq!(api.deletes_of(NAMESPACE_PATH), 0, "{case}");
            assert!(api.exists(NAMESPACE_PATH), "{case}");
            assert!(!failure.remaining.is_empty(), "{case}");
        }
    }

    /// The four places that run the ownership scan.
    #[derive(Clone, Copy, Debug)]
    enum Scan {
        ListRemoval,
        WatchDelete,
        FirstCleanup,
        FinalCheck,
    }

    /// The versioned empty-list control with one change.
    fn changed(change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Value {
        let mut list = empty_list(Some(json!({"resourceVersion": "1"})));
        match list.as_object_mut() {
            Some(fields) => change(fields),
            None => panic!("the control list is an object"),
        }
        list
    }

    /// Lists that do not show that the scan saw every Pod.
    fn ambiguous_lists() -> [(&'static str, Value); 9] {
        let set = |key: &'static str, value: Value| {
            changed(|list| {
                list.insert(key.to_owned(), value);
            })
        };
        let without = |keys: &[&str]| {
            changed(|list| {
                for key in keys {
                    assert!(list.remove(*key).is_some(), "{key}");
                }
            })
        };
        [
            (
                "remainingItemCount without a token",
                set(
                    "metadata",
                    json!({"resourceVersion": "1", "remainingItemCount": 1}),
                ),
            ),
            ("another list kind", set("kind", json!("ServiceList"))),
            ("the generic List kind", set("kind", json!("List"))),
            ("another apiVersion", set("apiVersion", json!("v2"))),
            ("no kind", without(&["kind"])),
            ("no apiVersion", without(&["apiVersion"])),
            ("no type fields", without(&["apiVersion", "kind"])),
            ("null items", set("items", Value::Null)),
            ("no items", without(&["items"])),
        ]
    }

    /// Runs one scan against the list. An error says how the guard let it pass.
    async fn scan_refuses(scan: Scan, list: Value) -> Result<(), String> {
        let at = match scan {
            Scan::FinalCheck => ListAt::Final,
            Scan::ListRemoval | Scan::WatchDelete | Scan::FirstCleanup => ListAt::Next,
        };
        let api = Api::new();
        let result = run(&api, async |fixture| match scan {
            Scan::ListRemoval => {
                api.state().pod_list = Some((at, list.clone()));
                fixture.remove_list_pods().await
            }
            Scan::WatchDelete => {
                fixture.create_watch_pod(WatchPod::Primary).await?;
                api.state().pod_list = Some((at, list.clone()));
                fixture.delete_watch_pod(WatchPod::Primary).await
            }
            Scan::FirstCleanup | Scan::FinalCheck => {
                api.state().pod_list = Some((at, list.clone()));
                Ok(())
            }
        })
        .await;
        assert_eq!(api.state().pod_lists_substituted, 1, "{scan:?}");
        let Err(failure) = result else {
            return Err("the run succeeded".to_owned());
        };
        let step = failure.cleanup.map(|f| f.step);
        if step != Some(Step::Preflight) {
            return Err(format!("not refused by the scan: {failure}"));
        }
        let (deletes, kept) = match scan {
            Scan::FinalCheck => (api.deletes_of(NAMESPACE_PATH), api.exists(NAMESPACE_PATH)),
            _ => (api.count("DELETE"), api.exists(NAMESPACE_PATH)),
        };
        if deletes != 0 || !kept || failure.remaining.is_empty() {
            return Err(format!("{deletes} deletes, namespace kept: {kept}"));
        }
        Ok(())
    }

    /// Every list is tried, so that one failure names all that pass the guard.
    async fn refuses_every_ambiguous_list(scan: Scan) {
        let mut accepted = Vec::new();
        for (case, list) in ambiguous_lists() {
            if let Err(how) = scan_refuses(scan, list).await {
                accepted.push(format!("{case}: {how}"));
            }
        }
        assert!(accepted.is_empty(), "{scan:?} accepted {accepted:#?}");
    }

    /// The unchanged list of each case passes every scan.
    #[tokio::test]
    async fn control_the_unchanged_list_passes_every_scan() {
        for scan in [
            Scan::ListRemoval,
            Scan::WatchDelete,
            Scan::FirstCleanup,
            Scan::FinalCheck,
        ] {
            assert_eq!(
                scan_refuses(scan, changed(|_| {})).await,
                Err("the run succeeded".to_owned()),
                "{scan:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_ambiguous_list_refuses_list_removal() {
        refuses_every_ambiguous_list(Scan::ListRemoval).await;
    }

    #[tokio::test]
    async fn an_ambiguous_list_refuses_watch_pod_deletion() {
        refuses_every_ambiguous_list(Scan::WatchDelete).await;
    }

    #[tokio::test]
    async fn an_ambiguous_list_at_the_first_cleanup_check_means_no_delete() {
        refuses_every_ambiguous_list(Scan::FirstCleanup).await;
    }

    #[tokio::test]
    async fn an_ambiguous_list_at_the_final_check_keeps_the_namespace() {
        refuses_every_ambiguous_list(Scan::FinalCheck).await;
    }

    #[tokio::test]
    async fn list_removal_and_watch_deletion_check_ownership_first() {
        for target in [list_pod(7), ROLE_PATH.to_owned(), NAMESPACE_PATH.to_owned()] {
            let api = Api::new();
            let failure = failed(
                run(&api, async |fixture| {
                    api.state().replace(&target);
                    let refused = fixture.remove_list_pods().await;
                    assert_eq!(api.count("DELETE"), 0, "{target}");
                    refused
                })
                .await,
            );
            assert!(has_cause(&failure, Cause::OwnershipChanged), "{failure}");
            nothing_deleted(&api, &failure);

            let api = Api::new();
            let failure = failed(
                run(&api, async |fixture| {
                    fixture.create_watch_pod(WatchPod::Primary).await?;
                    api.state().replace(&target);
                    let refused = fixture.delete_watch_pod(WatchPod::Primary).await;
                    assert_eq!(api.count("DELETE"), 0, "{target}");
                    refused
                })
                .await,
            );
            assert!(has_cause(&failure, Cause::OwnershipChanged), "{failure}");
            nothing_deleted(&api, &failure);
        }
    }

    #[tokio::test]
    async fn a_replaced_watch_pod_is_neither_updated_nor_deleted() {
        let api = Api::new();
        let path = pod_path("watch-probe-primary");
        let failure = failed(
            run(&api, async |fixture| {
                fixture.create_watch_pod(WatchPod::Primary).await?;
                api.state().replace(&path);
                fixture.mark_watch_pod_running(WatchPod::Primary).await
            })
            .await,
        );
        assert_eq!(
            failure.run,
            Some(Failure {
                step: Step::UpdateWatchPod,
                cause: Cause::OwnershipChanged
            })
        );
        assert_eq!(api.count("PUT"), 0);
        nothing_deleted(&api, &failure);

        let api = Api::new();
        let failure = failed(
            run(&api, async |fixture| {
                fixture.create_watch_pod(WatchPod::Primary).await?;
                api.state().replace(&path);
                fixture.delete_watch_pod(WatchPod::Primary).await
            })
            .await,
        );
        assert!(has_cause(&failure, Cause::OwnershipChanged), "{failure}");
        nothing_deleted(&api, &failure);
        assert!(api.exists(&path));
    }

    #[tokio::test]
    async fn a_child_recreated_after_its_delete_keeps_the_namespace() {
        for target in children() {
            let api = Api::new();
            api.on("DELETE", target.clone(), Fault::RecreateAfter);
            let failure = failed(run(&api, pass).await);
            assert!(
                has_cause(&failure, Cause::OwnershipChanged),
                "{target}: {failure}"
            );
            assert_eq!(api.deletes_of(&target), 1, "{target}");
            assert_eq!(api.deletes_of(NAMESPACE_PATH), 0, "{target}");
            assert!(
                api.exists(&target) && api.exists(NAMESPACE_PATH),
                "{target}"
            );
        }
        // The same after the check itself removed a list Pod or a watch Pod.
        for name in ["list-probe-000", "watch-probe-primary"] {
            let api = Api::new();
            let target = pod_path(name);
            let failure = failed(
                run(&api, async |fixture| {
                    if name.starts_with("watch") {
                        fixture.create_watch_pod(WatchPod::Primary).await?;
                        fixture.delete_watch_pod(WatchPod::Primary).await?;
                    } else {
                        fixture.remove_list_pods().await?;
                    }
                    api.state().insert(&target, json!({"metadata": {}}));
                    Ok(())
                })
                .await,
            );
            assert!(
                has_cause(&failure, Cause::OwnershipChanged),
                "{name}: {failure}"
            );
            assert_eq!(api.deletes_of(NAMESPACE_PATH), 0, "{name}");
            assert!(api.exists(&target) && api.exists(NAMESPACE_PATH), "{name}");
        }
    }

    #[tokio::test]
    async fn a_late_foreign_pod_or_namespace_change_keeps_the_namespace() {
        for fault in [Fault::ForeignPodAfter, Fault::ReplaceNamespaceAfter] {
            let api = Api::new();
            api.on("DELETE", ACCOUNT_PATH, fault);
            let failure = failed(run(&api, pass).await);
            assert!(has_cause(&failure, Cause::OwnershipChanged), "{failure}");
            assert_eq!(api.deletes_of(NAMESPACE_PATH), 0);
            assert!(api.exists(NAMESPACE_PATH));
        }
    }

    #[tokio::test]
    async fn an_object_already_gone_at_its_delete_counts_as_done() {
        let api = Api::new();
        api.on("DELETE", list_pod(3), Fault::VanishFirst);
        api.on("DELETE", ROLE_PATH, Fault::VanishFirst);
        succeeded(run(&api, pass).await);
        assert_eq!(api.object_count(), 0);
    }
}

// ---------------------------------------------------------------------------
// Check 8: replacement between check and delete
// ---------------------------------------------------------------------------

mod race {
    use super::*;

    /// One rejected request, the object survives, and nothing is deleted after it.
    fn stopped_at(api: &Api, target: &str, failure: &RunFailure) {
        assert!(has_cause(failure, Cause::Conflict), "{target}: {failure}");
        assert_eq!(api.deletes_of(target), 1, "{target}");
        assert!(api.exists(target), "{target}");
        let deletes: Vec<Recorded> = api
            .requests()
            .into_iter()
            .filter(|request| request.method == "DELETE")
            .collect();
        let last = deletes
            .last()
            .map(|request| (request.path.as_str(), request.status));
        assert_eq!(last, Some((target, 409)), "{target}");
    }

    #[tokio::test]
    async fn a_conflict_in_cleanup_stops_all_further_deletes() {
        for target in [
            list_pod(0),
            list_pod(100),
            BINDING_PATH.to_owned(),
            ROLE_PATH.to_owned(),
            ACCOUNT_PATH.to_owned(),
            NAMESPACE_PATH.to_owned(),
        ] {
            let api = Api::new();
            api.on("DELETE", target.clone(), Fault::ReplaceFirst);
            let failure = failed(run(&api, pass).await);
            stopped_at(&api, &target, &failure);
            assert!(api.exists(NAMESPACE_PATH));
        }
    }

    #[tokio::test]
    async fn a_lost_delete_response_stops_all_further_deletes() {
        for (target, during_check) in [
            (list_pod(3), false),
            (ROLE_PATH.to_owned(), false),
            (list_pod(3), true),
        ] {
            let api = Api::new();
            api.on("DELETE", target.clone(), Fault::Lose);
            let failure = failed(
                run(&api, async |fixture| {
                    if during_check {
                        fixture.remove_list_pods().await
                    } else {
                        Ok(())
                    }
                })
                .await,
            );
            assert!(
                has_cause(&failure, Cause::ResponseLost),
                "{target}: {failure}"
            );
            let requests = api.requests();
            let last = requests.iter().rfind(|request| request.method == "DELETE");
            assert_eq!(
                last.map(|request| request.path.as_str()),
                Some(target.as_str())
            );
            assert_eq!(api.deletes_of(&target), 1, "{target}");
            assert!(api.exists(NAMESPACE_PATH));
            assert!(!failure.remaining.is_empty());
        }
    }

    #[tokio::test]
    async fn a_conflict_during_the_check_also_stops_cleanup() {
        for (target, watch_case) in [
            (list_pod(100), false),
            (pod_path("watch-probe-primary"), true),
        ] {
            let api = Api::new();
            api.on("DELETE", target.clone(), Fault::ReplaceFirst);
            let failure = failed(
                run(&api, async |fixture| {
                    if watch_case {
                        fixture.create_watch_pod(WatchPod::Primary).await?;
                        fixture.delete_watch_pod(WatchPod::Primary).await
                    } else {
                        fixture.remove_list_pods().await
                    }
                })
                .await,
            );
            stopped_at(&api, &target, &failure);
        }
    }
}

// ---------------------------------------------------------------------------
// Check 9: partial setup, failures, limits and cancellation leave nothing
// ---------------------------------------------------------------------------

mod teardown {
    use super::*;

    fn nothing_left(api: &Api, failure: &RunFailure) {
        assert_eq!(api.object_count(), 0, "{failure}");
        assert_eq!(failure.cleanup, None, "{failure}");
        assert!(failure.remaining.is_empty(), "{failure}");
    }

    #[tokio::test]
    async fn a_definite_refusal_at_any_create_leaves_nothing() {
        for (path, step) in [
            (ACCOUNT_PATH.to_owned(), Step::CreateServiceAccount),
            (ROLE_PATH.to_owned(), Step::CreateRole),
            (BINDING_PATH.to_owned(), Step::CreateRoleBinding),
            (list_pod(0), Step::CreatePod),
            (list_pod(100), Step::CreatePod),
            (list_pod(200), Step::CreatePod),
            (token_path(), Step::RequestToken),
        ] {
            let api = Api::new();
            api.on("POST", path.clone(), Fault::Refuse);
            let failure = failed(run(&api, pass).await);
            assert_eq!(
                failure.run,
                Some(Failure {
                    step,
                    cause: Cause::Refused
                }),
                "{path}"
            );
            nothing_left(&api, &failure);
        }
    }

    #[tokio::test]
    async fn a_failed_or_panicking_check_leaves_nothing() {
        let api = Api::new();
        let failure = failed(run(&api, async |_fixture| Err(check_failure())).await);
        assert_eq!(failure.run, Some(check_failure()));
        nothing_left(&api, &failure);

        let api = Api::new();
        let outcome = std::panic::AssertUnwindSafe(run(&api, async |fixture| {
            assert_eq!(fixture.reader_token(), READER_TOKEN);
            panic!("synthetic check panic");
        }))
        .catch_unwind()
        .await;
        assert!(!matches!(outcome, Ok(Ok(()))));
        assert!(api.count("DELETE") > 0);
        assert_eq!(api.object_count(), 0);
    }

    #[tokio::test]
    async fn a_time_limit_between_requests_keeps_the_create_in_flight() {
        let api = Api::new();
        api.on("POST", list_pod(5), Fault::Delay(Duration::from_secs(4)));
        let (_sender, receiver) = watch::channel(false);
        let short = Limits {
            setup: Duration::from_secs(3),
            ..limits()
        };
        let failure = failed(run_with(&api, short, receiver, pass).await);
        assert_eq!(
            failure.run.map(|f| f.cause),
            Some(Cause::DeadlineExpired),
            "{failure}"
        );
        assert!(api.requests().iter().all(|r| r.path != list_pod(6)));
        assert_eq!(api.state().delayed_completed, 1);
        nothing_left(&api, &failure);
    }

    #[tokio::test]
    async fn a_cancellation_between_requests_keeps_the_create_in_flight() {
        let api = Api::new();
        let (sender, receiver) = watch::channel(false);
        api.on("POST", list_pod(5), Fault::Cancel(sender));
        let failure = failed(run_with(&api, limits(), receiver, pass).await);
        assert_eq!(
            failure.run.map(|f| f.cause),
            Some(Cause::Cancelled),
            "{failure}"
        );
        assert!(api.requests().iter().all(|r| r.path != list_pod(6)));
        nothing_left(&api, &failure);
    }

    #[tokio::test]
    async fn waits_end_at_the_limit_and_at_cancellation() {
        let api = Api::new();
        let (_sender, receiver) = watch::channel(false);
        let short = Limits {
            setup: Duration::from_secs(3),
            ..limits()
        };
        let failure = failed(
            run_with(&api, short, receiver, async |fixture| {
                fixture.wait(std::future::pending::<()>()).await
            })
            .await,
        );
        assert_eq!(
            failure.run.map(|f| f.cause),
            Some(Cause::DeadlineExpired),
            "{failure}"
        );
        nothing_left(&api, &failure);

        let api = Api::new();
        let (sender, receiver) = watch::channel(false);
        let failure = failed(
            run_with(&api, limits(), receiver, async |fixture| {
                let cancel = async {
                    let _ = sender.send(true);
                    std::future::pending::<()>().await;
                };
                fixture.wait(cancel).await
            })
            .await,
        );
        assert_eq!(
            failure.run.map(|f| f.cause),
            Some(Cause::Cancelled),
            "{failure}"
        );
        nothing_left(&api, &failure);
    }

    #[tokio::test]
    async fn both_failures_are_reported_without_server_text_or_identifiers() {
        let api = Api::new();
        api.on("DELETE", ROLE_PATH, Fault::Refuse);
        let failure = failed(run(&api, async |_fixture| Err(check_failure())).await);
        assert_eq!(failure.run, Some(check_failure()));
        assert_eq!(
            failure.cleanup,
            Some(Failure {
                step: Step::DeleteRole,
                cause: Cause::Refused
            })
        );
        let text = format!("{failure} {failure:?}");
        assert!(
            text.contains("Check") && text.contains("DeleteRole"),
            "{text}"
        );
        for secret in [SERVER_TEXT, READER_TOKEN, "uid-"] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[tokio::test]
    async fn the_cleanup_limit_keeps_the_delete_in_flight_and_stops() {
        let api = Api::new();
        // Whichever delete comes first; the plan leaves the order open.
        api.on("DELETE", "*", Fault::Delay(Duration::from_secs(4)));
        let (_sender, receiver) = watch::channel(false);
        let short = Limits {
            cleanup: Duration::from_secs(3),
            ..limits()
        };
        let failure = failed(run_with(&api, short, receiver, pass).await);
        // The late answer was awaited, not abandoned at the limit.
        assert_eq!(api.state().delayed_completed, 1, "{failure}");
        assert_eq!(
            failure.cleanup.map(|f| f.cause),
            Some(Cause::DeadlineExpired),
            "{failure}"
        );
        assert_eq!(api.count("DELETE"), 1);
        assert!(!failure.remaining.is_empty());
    }

    #[tokio::test]
    async fn a_namespace_that_stays_fails_within_its_limit() {
        let api = Api::new();
        api.on("DELETE", NAMESPACE_PATH, Fault::Terminating);
        let (_sender, receiver) = watch::channel(false);
        let short = Limits {
            namespace_gone: Duration::from_secs(1),
            ..limits()
        };
        let failure = failed(run_with(&api, short, receiver, pass).await);
        // Ends at its own limit, well before the 20 second cleanup limit.
        let deleted_at = api.state().namespace_delete_at;
        let waited = deleted_at.map(|at| at.elapsed()).unwrap_or_default();
        assert!(
            waited >= Duration::from_secs(1) && waited < Duration::from_secs(6),
            "waited {waited:?}"
        );
        assert_eq!(
            failure.cleanup,
            Some(Failure {
                step: Step::NamespaceGone,
                cause: Cause::DeadlineExpired
            })
        );
        assert!(!failure.remaining.is_empty());
    }

    #[tokio::test]
    async fn the_service_is_released_within_one_second() {
        for check_fails in [false, true] {
            let api = Api::new();
            let (fixture, connector) = admitted(&api).await;
            let probe = connector
                .service
                .lock()
                .map(|probe| probe.clone())
                .unwrap_or_else(|_| panic!("the probe must be readable"));
            assert!(probe.upgrade().is_some());
            let (_sender, cancel) = watch::channel(false);
            let control = RunControl {
                limits: limits(),
                cancel,
            };
            let result = run_owned(fixture, control, async |_fixture| {
                if check_fails {
                    Err(check_failure())
                } else {
                    Ok(())
                }
            })
            .await;
            assert_eq!(result.is_err(), check_fails);
            released(&probe).await;
            api.assert_sound();
        }
    }
}

// ---------------------------------------------------------------------------
// Check 11: every mutation has an absolute limit
// ---------------------------------------------------------------------------

mod ceiling {
    use super::*;

    /// The injected request limit; every other limit stays far above it.
    const REQUEST: Duration = Duration::from_secs(1);
    /// A run that has not ended by now was not bounded by the request limit.
    const BOUND: Duration = Duration::from_secs(12);

    fn short() -> Limits {
        Limits {
            request: REQUEST,
            ..limits()
        }
    }

    fn faults() -> [(&'static str, Fault); 3] {
        [
            ("stall", Fault::Stall),
            ("trickle", Fault::Trickle),
            ("late success", Fault::Late(Duration::from_secs(3))),
        ]
    }

    async fn bounded<C>(api: &Api, limits: Limits, case: &str, check: C) -> RunFailure
    where
        C: AsyncFnOnce(&mut OwnedFixture) -> Result<(), Failure>,
    {
        let (_sender, receiver) = watch::channel(false);
        let run = run_with(api, limits, receiver, check);
        failed(
            tokio::time::timeout(BOUND, run)
                .await
                .unwrap_or_else(|_| panic!("{case}: the request limit did not end the run")),
        )
    }

    fn lost(step: Step) -> Option<Failure> {
        Some(Failure {
            step,
            cause: Cause::ResponseLost,
        })
    }

    #[tokio::test]
    async fn an_unfinished_create_is_lost_and_nothing_is_deleted() {
        for (path, step) in [
            (NAMESPACE_PATH.to_owned(), Step::CreateNamespace),
            (list_pod(3), Step::CreatePod),
        ] {
            for (name, fault) in faults() {
                let case = format!("{name} {path}");
                let api = Api::new();
                api.on("POST", path.clone(), fault);
                let failure = bounded(&api, short(), &case, pass).await;
                assert_eq!(failure.run, lost(step), "{case}");
                nothing_deleted(&api, &failure);
                assert!(api.exists(&path), "{case}: the effect stays unknown");
            }
        }
    }

    #[tokio::test]
    async fn after_an_unfinished_create_in_the_check_nothing_changes() {
        for (name, fault) in faults() {
            let api = Api::new();
            api.on("POST", pod_path("watch-probe-primary"), fault);
            let failure = bounded(&api, short(), name, async |fixture| {
                let first = fixture.create_watch_pod(WatchPod::Primary).await;
                assert_eq!(first.err(), lost(Step::CreatePod), "{name}");
                let created = api.count("POST");
                assert!(fixture.create_watch_pod(WatchPod::Resumed).await.is_err());
                assert!(fixture.remove_list_pods().await.is_err());
                assert_eq!(api.count("DELETE"), 0, "{name}");
                assert_eq!(api.count("POST"), created, "{name}");
                Err(check_failure())
            })
            .await;
            nothing_deleted(&api, &failure);
        }
    }

    #[tokio::test]
    async fn an_unfinished_status_update_is_lost_and_nothing_changes_after_it() {
        for (name, fault) in faults() {
            let api = Api::new();
            api.on("PUT", pod_path("watch-probe-primary"), fault);
            let failure = bounded(&api, short(), name, async |fixture| {
                fixture.create_watch_pod(WatchPod::Primary).await?;
                let update = fixture.mark_watch_pod_running(WatchPod::Primary).await;
                assert_eq!(update.err(), lost(Step::UpdateWatchPod), "{name}");
                let created = api.count("POST");
                assert!(fixture.create_watch_pod(WatchPod::Resumed).await.is_err());
                assert!(fixture.delete_watch_pod(WatchPod::Primary).await.is_err());
                assert!(fixture.remove_list_pods().await.is_err());
                assert_eq!(api.count("POST"), created, "{name}");
                update
            })
            .await;
            assert_eq!(api.count("PUT"), 1, "{name}");
            nothing_deleted(&api, &failure);
        }
    }

    #[tokio::test]
    async fn exactly_one_unfinished_delete_is_attempted() {
        for during_check in [false, true] {
            for (name, fault) in faults() {
                let case = format!("{name}, during check: {during_check}");
                let api = Api::new();
                api.on("DELETE", "*", fault);
                let failure = bounded(&api, short(), &case, async |fixture| {
                    if !during_check {
                        return Ok(());
                    }
                    let removal = fixture.remove_list_pods().await;
                    let created = api.count("POST");
                    assert!(fixture.create_watch_pod(WatchPod::Primary).await.is_err());
                    assert_eq!(api.count("POST"), created, "{name}");
                    removal
                })
                .await;
                assert!(
                    has_cause(&failure, Cause::ResponseLost),
                    "{case}: {failure}"
                );
                assert_eq!(api.count("DELETE"), 1, "{case}");
                assert!(api.exists(NAMESPACE_PATH), "{case}");
                assert!(!failure.remaining.is_empty(), "{case}");
            }
        }
    }

    #[tokio::test]
    async fn a_lost_token_response_still_cleans_up() {
        for (name, fault) in faults() {
            let api = Api::new();
            api.on("POST", token_path(), fault);
            let failure = bounded(&api, short(), name, pass).await;
            assert_eq!(failure.run, lost(Step::RequestToken), "{name}");
            assert_eq!(failure.cleanup, None, "{name}: {failure}");
            assert_eq!(api.object_count(), 0, "{name}");
        }
    }

    #[tokio::test]
    async fn an_endless_fast_body_is_not_retained() {
        let api = Api::new();
        api.on("POST", NAMESPACE_PATH, Fault::Flood);
        let limits = Limits {
            request: Duration::from_secs(5),
            ..limits()
        };
        let failure = bounded(&api, limits, "flood", pass).await;
        assert_eq!(failure.run, lost(Step::CreateNamespace));
        let taken = api.state().flooded;
        assert!(taken <= RETAINED_BYTES, "read {taken} bytes of one reply");
        nothing_deleted(&api, &failure);
    }

    #[tokio::test]
    async fn control_stalled_reads_end_under_the_phase_limits() {
        for path in [NAMESPACE_PATH, PODS_PATH] {
            let api = Api::new();
            api.on("GET", path, Fault::Stall);
            let limits = Limits {
                setup: Duration::from_secs(3),
                cleanup: Duration::from_secs(3),
                ..limits()
            };
            let failure = bounded(&api, limits, path, pass).await;
            assert!(
                has_cause(&failure, Cause::DeadlineExpired),
                "{path}: {failure}"
            );
            assert_eq!(api.count("DELETE"), 0);
        }
    }

    // Check 13, on the serialized requests of the real deletion paths.
    #[tokio::test]
    async fn only_the_watch_delete_keeps_the_default_grace_period() {
        for removed_in_check in [true, false] {
            let api = Api::new();
            let primary = pod_path("watch-probe-primary");
            succeeded(
                run(&api, async |fixture| {
                    if removed_in_check {
                        fixture.remove_list_pods().await?;
                    }
                    fixture.create_watch_pod(WatchPod::Primary).await?;
                    fixture.delete_watch_pod(WatchPod::Primary).await?;
                    // Left for cleanup.
                    fixture.create_watch_pod(WatchPod::Primary).await?;
                    fixture.create_watch_pod(WatchPod::Resumed).await?;
                    Ok(())
                })
                .await,
            );
            let deletes: Vec<Recorded> = api
                .requests()
                .into_iter()
                .filter(|request| request.method == "DELETE" && request.status == 200)
                .collect();
            assert!(deletes.iter().all(|request| request.delete_uid.is_some()));
            let watch: Vec<Option<u64>> = deletes
                .iter()
                .filter(|request| request.path == primary)
                .map(|request| request.delete_grace)
                .collect();
            assert_eq!(watch, [None, Some(0)], "watch case, then cleanup");
            let others: Vec<&Recorded> = deletes
                .iter()
                .filter(|request| {
                    request.path.starts_with(&format!("{PODS_PATH}/")) && request.path != primary
                })
                .collect();
            assert_eq!(others.len(), 202);
            assert!(others.iter().all(|request| request.delete_grace == Some(0)));
        }
    }
}

// ---------------------------------------------------------------------------
// Check 10: the reviewed kubeconfig forms import and open a session
// ---------------------------------------------------------------------------

mod import {
    use bronzepilot::{
        kubernetes::KubernetesSessionStore,
        storage::{StorageRuntime, validate_kubeconfig},
    };
    use secrecy::SecretBox;

    use super::*;

    #[test]
    fn control_import_refuses_only_the_added_tls_field() {
        let pki = pki();
        let profile = kind_profile(0, &pki.ca_sha256);
        let exact = kubeconfig(&profile, &pki);
        assert!(validate_kubeconfig(exact.to_string().as_bytes()).is_ok());
        for (field, value) in [
            ("certificate-authority", json!("/synthetic/ca")),
            ("insecure-skip-tls-verify", json!(true)),
        ] {
            let mut changed = exact.clone();
            changed["clusters"][0]["cluster"][field] = value;
            assert!(
                validate_kubeconfig(changed.to_string().as_bytes()).is_err(),
                "{field}"
            );
        }
    }

    #[tokio::test]
    async fn c4_and_kind_forms_import_and_open_without_a_request() {
        let pki = pki();
        let mut forms: Vec<FixtureProfile> = (0..KIND.len())
            .map(|index| kind_profile(index, &pki.ca_sha256))
            .collect();
        // The C4 form is written out here so that this check needs no harness code.
        let mut c4 = kind_profile(0, &pki.ca_sha256);
        c4.context = "admin@bronzepilot-c4".to_owned();
        c4.cluster = "bronzepilot-c4".to_owned();
        c4.user = Some("admin@bronzepilot-c4".to_owned());
        c4.endpoint = "https://10.79.0.1:6443".to_owned();
        forms.push(c4);

        let mut runtime = StorageRuntime::open_native_test()
            .unwrap_or_else(|_| panic!("isolated in-memory storage must open"));
        let sessions = KubernetesSessionStore::new();
        for profile in forms {
            let bytes = kubeconfig(&profile, &pki).to_string().into_bytes();
            let metadata = validate_kubeconfig(&bytes)
                .unwrap_or_else(|error| panic!("{} must import: {error}", profile.context));
            assert_eq!(metadata.context_name, profile.context);
            let handle = runtime
                .store_kubeconfig(&metadata, SecretBox::new(bytes.into_boxed_slice()))
                .unwrap_or_else(|_| panic!("the credential must store"))
                .handle;
            let credential = runtime
                .resolve_kubeconfig_credential(&handle)
                .unwrap_or_else(|_| panic!("the credential must resolve"));
            let session = sessions
                .open(&credential)
                .unwrap_or_else(|_| panic!("{} must open a session", profile.context));
            assert_eq!(sessions.close(&session.session_id).await, Ok(true));
        }
    }
}
