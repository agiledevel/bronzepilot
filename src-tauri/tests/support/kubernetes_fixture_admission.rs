//! The one admission path of the Kubernetes fixture harness.
//!
//! Order: manifest, kubeconfig, connect, version. A refusal at the first two
//! steps opens no connection, and the connector hands over its client only after
//! the version matched. The C4 live test and the locked contract share it.

use std::{fs, io::Read, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use bronzepilot::storage::validate_kubeconfig;
use kube::config::Kubeconfig;
use sha2::{Digest, Sha256};

use super::{
    EXPECTED_CLUSTER_NAME, EXPECTED_CONTEXT, EXPECTED_ENDPOINT, EXPECTED_NAMESPACE,
    EXPECTED_POD_COUNT, EXPECTED_POD_PREFIX, EXPECTED_ROLE, EXPECTED_ROLE_BINDING,
    EXPECTED_SERVICE_ACCOUNT, EXPECTED_VERSION, validate_fixture_identity,
};

const C4_MANIFEST: &str = "tests/fixtures/talos-c4.json";
const C4_REVIEWED: &str = include_str!("../../../tests/fixtures/talos-c4.json");

/// Which reviewed manifest form a profile belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ManifestForm {
    /// The checked Talos fixture manifest, also held to the C4 identity validator.
    TalosJson,
    /// A kind cluster configuration.
    KindYaml,
}

/// The reviewed identity that a manifest, a kubeconfig and a server must match.
#[derive(Clone, Debug)]
pub(super) struct FixtureProfile {
    /// Which manifest rules apply.
    pub(super) form: ManifestForm,
    /// Repository-relative manifest path.
    pub(super) manifest: String,
    /// Reviewed manifest bytes, compiled into the test.
    pub(super) reviewed: String,
    /// Exact context name.
    pub(super) context: String,
    /// Exact cluster name.
    pub(super) cluster: String,
    /// Exact user name, or `None` when only the reference must resolve.
    pub(super) user: Option<String>,
    /// Exact API endpoint.
    pub(super) endpoint: String,
    /// Independently supplied SHA-256 of the inline CA bytes, lowercase hex.
    pub(super) ca_sha256: String,
    /// Exact `gitVersion`.
    pub(super) git_version: String,
    /// Exact major version.
    pub(super) major: String,
    /// Exact minor version.
    pub(super) minor: String,
}

/// Why admission refused. No variant carries server text or credential data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AdmissionError {
    /// The manifest path, bytes or C4 identity differ.
    Manifest,
    /// The kubeconfig is not exactly the reviewed identity.
    Kubeconfig,
    /// The connector or the version request failed.
    Connect,
    /// The server version differs.
    Version,
}

/// The three compared fields of `GET /version`.
#[derive(Clone, Debug, serde::Deserialize)]
pub(super) struct ServerVersion {
    /// `gitVersion`.
    #[serde(rename = "gitVersion")]
    pub(super) git_version: String,
    /// `major`.
    pub(super) major: String,
    /// `minor`.
    pub(super) minor: String,
}

/// Opens one connection from an admitted kubeconfig. Injected so that the locks
/// use an in-memory service and the live test uses the session store.
pub(super) trait FixtureConnector {
    /// The opened, not yet admitted connection.
    type Connection: FixtureConnection;

    /// Opens a connection without sending a request.
    async fn connect(&self, kubeconfig: &[u8]) -> Result<Self::Connection, AdmissionError>;
}

/// A connection whose client stays hidden until the version matched.
pub(super) trait FixtureConnection {
    /// Sends exactly one `GET /version`.
    async fn version(&self) -> Result<ServerVersion, AdmissionError>;

    /// Hands over the client; called only after the version matched.
    fn into_client(self) -> Result<kube::Client, AdmissionError>;
}

/// Proof of admission. Only this module constructs it, and setup accepts
/// nothing else.
pub(super) struct AdmittedFixture {
    client: kube::Client,
}

impl AdmittedFixture {
    /// The client of the admitted fixture.
    pub(super) fn into_client(self) -> kube::Client {
        self.client
    }
}

/// The real C4 profile, with the CA fingerprint recorded in the checked manifest.
///
/// # Errors
///
/// Returns [`AdmissionError::Manifest`] when the compiled manifest is unusable.
pub(super) fn c4_profile() -> Result<FixtureProfile, AdmissionError> {
    let manifest: serde_json::Value =
        serde_json::from_str(C4_REVIEWED).map_err(|_| AdmissionError::Manifest)?;
    let kubernetes = &manifest["kubernetes"];
    let ca = kubernetes["certificateAuthoritySha256"]
        .as_str()
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .ok_or(AdmissionError::Manifest)?;
    if manifest["contextName"].as_str() != Some(EXPECTED_CLUSTER_NAME)
        || kubernetes["namespace"].as_str() != Some(EXPECTED_NAMESPACE)
        || kubernetes["serviceAccount"].as_str() != Some(EXPECTED_SERVICE_ACCOUNT)
        || kubernetes["role"].as_str() != Some(EXPECTED_ROLE)
        || kubernetes["roleBinding"].as_str() != Some(EXPECTED_ROLE_BINDING)
        || kubernetes["podNamePrefix"].as_str() != Some(EXPECTED_POD_PREFIX)
        || kubernetes["podCount"].as_u64() != Some(EXPECTED_POD_COUNT as u64)
    {
        return Err(AdmissionError::Manifest);
    }
    Ok(FixtureProfile {
        form: ManifestForm::TalosJson,
        manifest: C4_MANIFEST.to_owned(),
        reviewed: C4_REVIEWED.to_owned(),
        context: EXPECTED_CONTEXT.to_owned(),
        cluster: EXPECTED_CLUSTER_NAME.to_owned(),
        user: None,
        endpoint: EXPECTED_ENDPOINT.to_owned(),
        ca_sha256: ca.to_owned(),
        git_version: EXPECTED_VERSION.to_owned(),
        major: "1".to_owned(),
        minor: "36".to_owned(),
    })
}

/// Checks the reviewed manifest before the live entry reads a credential reference.
pub(super) fn validate_manifest(
    profile: &FixtureProfile,
    root: &Path,
    path: &Path,
) -> Result<(), AdmissionError> {
    let expected = root.join(&profile.manifest);
    if path.as_os_str() != expected.as_os_str()
        || path.canonicalize().as_deref().ok() != Some(path)
        || !fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
    {
        return Err(AdmissionError::Manifest);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| {
            file.take(profile.reviewed.len() as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| AdmissionError::Manifest)?;
    if bytes != profile.reviewed.as_bytes() {
        return Err(AdmissionError::Manifest);
    }
    if profile.form == ManifestForm::TalosJson {
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| AdmissionError::Manifest)?;
        // The offline contract substitutes an independent CA on its profile.
        // The live profile takes the recorded value from these same reviewed bytes.
        manifest["kubernetes"]["certificateAuthoritySha256"] =
            serde_json::Value::String(profile.ca_sha256.clone());
        validate_fixture_identity(
            &manifest,
            Some(&profile.context),
            Some(&profile.endpoint),
            &profile.ca_sha256,
        )
        .map_err(|_| AdmissionError::Manifest)?;
    }
    Ok(())
}

fn validate_identity(profile: &FixtureProfile, bytes: &[u8]) -> Result<(), AdmissionError> {
    let refused = AdmissionError::Kubeconfig;
    validate_kubeconfig(bytes).map_err(|_| refused)?;
    let source = std::str::from_utf8(bytes).map_err(|_| refused)?;
    let config = Kubeconfig::from_yaml(source).map_err(|_| refused)?;
    let ([context], [cluster], [user]) = (
        config.contexts.as_slice(),
        config.clusters.as_slice(),
        config.auth_infos.as_slice(),
    ) else {
        return Err(refused);
    };
    let reference = context.context.as_ref().ok_or(refused)?;
    let endpoint = cluster.cluster.as_ref().ok_or(refused)?;
    let auth = user.auth_info.as_ref().ok_or(refused)?;
    if config.current_context.as_deref() != Some(&profile.context)
        || context.name != profile.context
        || cluster.name != profile.cluster
        || reference.cluster != cluster.name
        || reference.user.as_deref() != Some(&user.name)
        || profile
            .user
            .as_ref()
            .is_some_and(|expected| *expected != user.name)
        || endpoint.server.as_deref() != Some(&profile.endpoint)
        || endpoint.certificate_authority.is_some()
        || endpoint.insecure_skip_tls_verify == Some(true)
        || auth.client_certificate_data.is_none()
        || auth.client_key_data.is_none()
        || auth.client_certificate.is_some()
        || auth.client_key.is_some()
        || auth.token.is_some()
        || auth.token_file.is_some()
        || auth.username.is_some()
        || auth.password.is_some()
        || auth.impersonate.is_some()
        || auth.impersonate_uid.is_some()
        || auth.impersonate_groups.is_some()
        || auth.impersonate_user_extra.is_some()
        || auth.exec.is_some()
        || auth.auth_provider.is_some()
    {
        return Err(refused);
    }
    let ca = endpoint
        .certificate_authority_data
        .as_deref()
        .ok_or(refused)?;
    let decoded = STANDARD.decode(ca).map_err(|_| refused)?;
    let fingerprint: String = Sha256::digest(decoded)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if fingerprint != profile.ca_sha256 {
        return Err(refused);
    }
    Ok(())
}

/// Admits one fixture or refuses it.
///
/// `manifest` must be the canonical, symlink-free file at
/// `repository_root/profile.manifest` with the reviewed bytes. The kubeconfig
/// must pass the import validator and hold exactly one context, cluster and
/// user, with inline client certificate and key as the only authentication.
/// The substituted `profile.ca_sha256` is the independent CA value on every
/// branch, including the C4 identity validator.
///
/// # Errors
///
/// Returns the first failing step.
pub(super) async fn admit<C: FixtureConnector>(
    profile: &FixtureProfile,
    repository_root: &Path,
    manifest: &Path,
    kubeconfig: &[u8],
    connector: &C,
) -> Result<AdmittedFixture, AdmissionError> {
    validate_manifest(profile, repository_root, manifest)?;
    validate_identity(profile, kubeconfig)?;
    let connection = connector.connect(kubeconfig).await?;
    let version = connection.version().await?;
    if version.git_version != profile.git_version
        || version.major != profile.major
        || version.minor != profile.minor
    {
        return Err(AdmissionError::Version);
    }
    Ok(AdmittedFixture {
        client: connection.into_client()?,
    })
}
