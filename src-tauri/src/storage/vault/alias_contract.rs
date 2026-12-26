//! Synthetic Linux default-alias and direct-dependency contract.

use std::cell::{Cell, RefCell};

use super::{
    ACCOUNT_NAME, SERVICE_NAME, VaultError,
    provider::{self, Identity, LinuxCandidate, LinuxScope, Platform, Store},
};

#[path = "alias_contract_seam.rs"]
mod seam;

#[derive(Clone, Copy)]
enum AliasReply {
    Found(&'static str),
    Missing,
    Unavailable,
}

#[derive(Clone, Copy)]
struct Item {
    target: Option<&'static str>,
    collection: &'static str,
}

struct Backend<'a> {
    reply: AliasReply,
    items: &'a [Item],
    alias_reads: Cell<usize>,
    alias_name: RefCell<Option<String>>,
    specifiers: Cell<usize>,
}

impl Backend<'_> {
    fn read_alias(&self, alias: &str) -> Result<String, VaultError> {
        self.alias_reads.set(self.alias_reads.get() + 1);
        *self.alias_name.borrow_mut() = Some(alias.to_owned());
        match self.reply {
            AliasReply::Found(path) => Ok(path.to_owned()),
            // D-Bus uses the root object path to represent an unset alias.
            AliasReply::Missing => Ok("/".to_owned()),
            AliasReply::Unavailable => Err(VaultError::Unavailable),
        }
    }
}

struct FixtureStore<'a>(&'a Backend<'a>);

impl Store for FixtureStore<'_> {
    type Handle = Option<usize>;

    fn specifier(&self, _: &Identity<'_>) -> Result<Self::Handle, VaultError> {
        self.0.specifiers.set(self.0.specifiers.get() + 1);
        Ok(None)
    }

    fn visit_linux(
        &self,
        _: &Identity<'_>,
        scope: LinuxScope,
        mut visit: impl FnMut(LinuxCandidate<'_, Self::Handle>) -> Result<(), VaultError>,
    ) -> Result<(), VaultError> {
        let alias = if scope == LinuxScope::DefaultCollection {
            Some(seam::resolve_default_alias(|alias| {
                self.0.read_alias(alias)
            })?)
        } else {
            None
        };
        for (index, item) in self.0.items.iter().enumerate() {
            let default_collection = match alias.as_deref() {
                Some(path) => seam::is_default_collection(path, item.collection)?,
                None => false,
            };
            visit(LinuxCandidate {
                service: SERVICE_NAME,
                account: ACCOUNT_NAME,
                target: item.target,
                default_collection,
                handle: Some(index),
            })?;
        }
        Ok(())
    }
}

fn lookup(backend: &Backend<'_>) -> Result<Option<usize>, VaultError> {
    provider::entry_with(Platform::Linux, SERVICE_NAME, ACCOUNT_NAME, |_| {
        Ok(FixtureStore(backend))
    })
}

fn cargo_metadata(manifest: &std::path::Path, locked: bool) -> serde_json::Value {
    let mut command = std::process::Command::new(env!("CARGO"));
    command.args([
        "metadata",
        "--offline",
        "--no-deps",
        "--format-version",
        "1",
        "--manifest-path",
    ]);
    command.arg(manifest);
    if locked {
        command.arg("--locked");
    }
    let output = command
        .output()
        .unwrap_or_else(|_| panic!("offline Cargo metadata must run"));
    assert!(
        output.status.success(),
        "offline Cargo metadata must succeed"
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("Cargo metadata must be valid JSON"))
}

fn has_approved_direct_linux_pin(metadata: &serde_json::Value, package_name: &str) -> bool {
    let Some(packages) = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
    else {
        return false;
    };
    let Some(package) = packages.iter().find(|package| {
        package.get("name").and_then(serde_json::Value::as_str) == Some(package_name)
    }) else {
        return false;
    };
    let Some(dependencies) = package
        .get("dependencies")
        .and_then(serde_json::Value::as_array)
    else {
        return false;
    };
    let matching = dependencies
        .iter()
        .filter(|dependency| {
            dependency.get("name").and_then(serde_json::Value::as_str)
                == Some("dbus-secret-service")
        })
        .collect::<Vec<_>>();
    matching.len() == 1
        && matching[0].get("req").and_then(serde_json::Value::as_str) == Some("=4.2.1")
        && matching[0]
            .get("rename")
            .is_some_and(serde_json::Value::is_null)
        && matching[0]
            .get("target")
            .and_then(serde_json::Value::as_str)
            == Some("cfg(target_os = \"linux\")")
        && matching[0]
            .get("kind")
            .is_some_and(serde_json::Value::is_null)
        && matching[0]
            .get("optional")
            .and_then(serde_json::Value::as_bool)
            == Some(false)
}

fn synthetic_metadata(dependencies: &str) -> serde_json::Value {
    let directory =
        tempfile::tempdir().unwrap_or_else(|_| panic!("synthetic metadata directory must open"));
    let manifest = directory.path().join("Cargo.toml");
    let contents = format!(
        "[package]\nname = \"alias_scope_fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[lib]\npath = \"fixture.rs\"\n{dependencies}\n"
    );
    std::fs::write(&manifest, contents)
        .unwrap_or_else(|_| panic!("synthetic manifest must be written"));
    std::fs::write(directory.path().join("fixture.rs"), "")
        .unwrap_or_else(|_| panic!("synthetic source must be written"));
    cargo_metadata(&manifest, false)
}

#[test]
fn linux_direct_alias_dependency_is_exact_and_target_scoped() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert!(has_approved_direct_linux_pin(
        &cargo_metadata(&manifest, true),
        "bronzepilot"
    ));
}

#[test]
fn cargo_metadata_rejects_macos_only_pin_after_commented_header() {
    let metadata = synthetic_metadata(
        "[target.'cfg(target_os = \"linux\")'.dependencies]\n[target.'cfg(target_os = \"macos\")'.dependencies] # macOS dependencies\ndbus-secret-service = \"=4.2.1\"",
    );
    assert!(!has_approved_direct_linux_pin(
        &metadata,
        "alias_scope_fixture"
    ));
}

#[test]
fn cargo_metadata_accepts_exact_linux_pin_with_trailing_comments() {
    let metadata = synthetic_metadata(
        "[target.'cfg(target_os = \"linux\")'.dependencies] # Linux dependencies\ndbus-secret-service = { version = \"=4.2.1\", default-features = false } # exact pin",
    );
    assert!(has_approved_direct_linux_pin(
        &metadata,
        "alias_scope_fixture"
    ));
}

#[test]
fn cargo_metadata_rejects_sole_renamed_linux_pin() {
    let metadata = synthetic_metadata(
        "[target.'cfg(target_os = \"linux\")'.dependencies]\nsecret_service = { package = \"dbus-secret-service\", version = \"=4.2.1\" }",
    );
    assert!(!has_approved_direct_linux_pin(
        &metadata,
        "alias_scope_fixture"
    ));
}

#[test]
fn cargo_metadata_rejects_wrong_optional_global_and_renamed_other_target_pins() {
    let cases = [
        "[target.'cfg(target_os = \"linux\")'.dependencies]\ndbus-secret-service = \"4.2.1\"",
        "[target.'cfg(target_os = \"linux\")'.dependencies]\ndbus-secret-service = { version = \"=4.2.1\", optional = true }",
        "[dependencies]\ndbus-secret-service = \"=4.2.1\"",
        "[target.'cfg(target_os = \"linux\")'.dependencies]\ndbus-secret-service = \"=4.2.1\"\n[target.'cfg(target_os = \"windows\")'.dependencies] # renamed duplicate\nother-name = { package = \"dbus-secret-service\", version = \"=4.2.1\" }",
    ];
    for case in cases {
        assert!(!has_approved_direct_linux_pin(
            &synthetic_metadata(case),
            "alias_scope_fixture"
        ));
    }
}

#[test]
fn resolved_default_alias_selects_actual_collection_not_guessed_name() {
    let items = [
        Item {
            target: None,
            collection: "/synthetic/guessed_default",
        },
        Item {
            target: None,
            collection: "/synthetic/actual_login",
        },
    ];
    let backend = Backend {
        reply: AliasReply::Found("/synthetic/actual_login"),
        items: &items,
        alias_reads: Cell::new(0),
        alias_name: RefCell::new(None),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Ok(Some(1)));
    assert_eq!(backend.alias_reads.get(), 1);
    assert_eq!(backend.alias_name.borrow().as_deref(), Some("default"));
    assert_eq!(backend.specifiers.get(), 0);
}

#[test]
fn default_alias_does_not_match_another_collection_with_a_common_prefix() {
    let items = [Item {
        target: None,
        collection: "/synthetic/login_other",
    }];
    let backend = Backend {
        reply: AliasReply::Found("/synthetic/login"),
        items: &items,
        alias_reads: Cell::new(0),
        alias_name: RefCell::new(None),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Ok(None));
    assert_eq!(backend.alias_reads.get(), 1);
    assert_eq!(backend.alias_name.borrow().as_deref(), Some("default"));
    assert_eq!(backend.specifiers.get(), 1);
}

#[test]
fn absent_default_alias_fails_closed_without_a_specifier() {
    let items = [Item {
        target: None,
        collection: "/synthetic/login",
    }];
    let backend = Backend {
        reply: AliasReply::Missing,
        items: &items,
        alias_reads: Cell::new(0),
        alias_name: RefCell::new(None),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Err(VaultError::Unavailable));
    assert_eq!(backend.alias_reads.get(), 1);
    assert_eq!(backend.alias_name.borrow().as_deref(), Some("default"));
    assert_eq!(backend.specifiers.get(), 0);
}

#[test]
fn failed_default_alias_lookup_fails_closed_without_a_specifier() {
    let items = [Item {
        target: None,
        collection: "/synthetic/login",
    }];
    let backend = Backend {
        reply: AliasReply::Unavailable,
        items: &items,
        alias_reads: Cell::new(0),
        alias_name: RefCell::new(None),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Err(VaultError::Unavailable));
    assert_eq!(backend.alias_reads.get(), 1);
    assert_eq!(backend.alias_name.borrow().as_deref(), Some("default"));
    assert_eq!(backend.specifiers.get(), 0);
}

#[test]
fn exact_target_match_does_not_require_default_alias_resolution() {
    let items = [Item {
        target: Some("default"),
        collection: "/synthetic/unrelated",
    }];
    let backend = Backend {
        reply: AliasReply::Unavailable,
        items: &items,
        alias_reads: Cell::new(0),
        alias_name: RefCell::new(None),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Ok(Some(0)));
    assert_eq!(backend.alias_reads.get(), 0);
    assert!(backend.alias_name.borrow().is_none());
    assert_eq!(backend.specifiers.get(), 0);
}
