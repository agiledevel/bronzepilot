//! The one admission path of the Kubernetes fixture harness.
//!
//! Order: manifest, kubeconfig, connect, version. A refusal at the first two
//! steps opens no connection, and the connector hands over its client only after
//! the version matched. The C4 live test and the locked contract share it.
//!
//! Contract stub: the implementer fills the functions.

use std::path::Path;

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
    /// Contract stub only.
    Unfilled,
}

/// The three compared fields of `GET /version`.
#[derive(Clone, Debug)]
pub(super) struct ServerVersion {
    /// `gitVersion`.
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
    Err(AdmissionError::Unfilled)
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
    _profile: &FixtureProfile,
    _repository_root: &Path,
    _manifest: &Path,
    _kubeconfig: &[u8],
    _connector: &C,
) -> Result<AdmittedFixture, AdmissionError> {
    Err(AdmissionError::Unfilled)
}
