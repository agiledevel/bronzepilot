//! Synthetic contract for vault adapter behavior; this module never opens an OS vault.

use base64::{Engine, engine::general_purpose::STANDARD};

use super::VaultError;

#[path = "contract_seam.rs"]
pub(super) mod seam;

#[derive(Clone, Copy)]
enum ReadOutcome {
    Present,
    Missing,
    Denied,
    Ambiguous,
    Malformed,
    WrongLength,
}

#[derive(Clone)]
struct Store {
    outcome: ReadOutcome,
    reads: usize,
    writes: Vec<String>,
    write_fails: bool,
    setup_fails: bool,
    entropy_fails: bool,
}

impl Store {
    fn new(outcome: ReadOutcome) -> Self {
        Self {
            outcome,
            reads: 0,
            writes: Vec::new(),
            write_fails: false,
            setup_fails: false,
            entropy_fails: false,
        }
    }
}

const KEY: [u8; 32] = [41; 32];

#[test]
fn read_existing_key_without_writing() {
    let mut store = Store::new(ReadOutcome::Present);
    let key = seam::read(&mut store).unwrap_or_else(|_| panic!("existing synthetic key must load"));
    assert_eq!(key.expose_to_vault(), &KEY);
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn read_missing_key_never_creates_one() {
    let mut store = Store::new(ReadOutcome::Missing);
    assert_eq!(seam::read(&mut store).err(), Some(VaultError::Unavailable));
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn persistent_creation_only_follows_definitive_absence() {
    let mut store = Store::new(ReadOutcome::Missing);
    let key = seam::read_or_create(&mut store)
        .unwrap_or_else(|_| panic!("missing synthetic key must be created"));
    assert_eq!(store.reads, 1);
    assert_eq!(store.writes.len(), 1);
    let encoded = &store.writes[0];
    assert_eq!(encoded.len(), 44);
    let decoded = STANDARD
        .decode(encoded)
        .unwrap_or_else(|_| panic!("key must be standard base64"));
    assert_eq!(decoded.as_slice(), key.expose_to_vault());
}

#[test]
fn persistent_existing_key_is_not_replaced() {
    let mut store = Store::new(ReadOutcome::Present);
    let key = seam::read_or_create(&mut store)
        .unwrap_or_else(|_| panic!("existing synthetic key must load"));
    assert_eq!(key.expose_to_vault(), &KEY);
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn denied_lookup_fails_closed_without_a_write() {
    let mut store = Store::new(ReadOutcome::Denied);
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::Unavailable)
    );
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn ambiguous_lookup_fails_closed_without_a_write() {
    let mut store = Store::new(ReadOutcome::Ambiguous);
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::Unavailable)
    );
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn malformed_key_fails_without_replacement() {
    let mut store = Store::new(ReadOutcome::Malformed);
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::InvalidKey)
    );
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn failed_write_never_returns_a_key() {
    let mut store = Store::new(ReadOutcome::Missing);
    store.write_fails = true;
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::Unavailable)
    );
    assert_eq!(store.reads, 1);
    assert_eq!(store.writes.len(), 1);
}

#[test]
fn retry_rechecks_store_after_initial_denial() {
    let mut store = Store::new(ReadOutcome::Denied);
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::Unavailable)
    );
    store.outcome = ReadOutcome::Present;
    let key = seam::read_or_create(&mut store)
        .unwrap_or_else(|_| panic!("explicit retry must observe restored synthetic store"));
    assert_eq!(key.expose_to_vault(), &KEY);
    assert_eq!(store.reads, 2);
    assert!(store.writes.is_empty());
}

#[derive(Clone, Copy)]
struct LinuxItem {
    service: &'static str,
    account: &'static str,
    target: Option<&'static str>,
    default_collection: bool,
}

const SERVICE: &str = "dev.bronzepilot.encryption-key";
const ACCOUNT: &str = "default";

#[test]
fn linux_lookup_prioritizes_default_target_over_legacy_fallback() {
    let items = [
        LinuxItem {
            service: SERVICE,
            account: ACCOUNT,
            target: None,
            default_collection: true,
        },
        LinuxItem {
            service: SERVICE,
            account: ACCOUNT,
            target: Some("default"),
            default_collection: false,
        },
    ];
    assert_eq!(
        (
            items[0].service,
            items[0].account,
            items[0].target,
            items[0].default_collection
        ),
        (SERVICE, ACCOUNT, None, true)
    );
    assert_eq!(seam::linux_lookup(&items), Ok(Some(1)));
}

#[test]
fn linux_lookup_falls_back_to_default_collection_for_legacy_entry() {
    let items = [LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: None,
        default_collection: true,
    }];
    assert_eq!(seam::linux_lookup(&items), Ok(Some(0)));
}

#[test]
fn linux_lookup_never_selects_other_service_or_account() {
    let items = [
        LinuxItem {
            service: "synthetic-other-service",
            account: ACCOUNT,
            target: Some("default"),
            default_collection: true,
        },
        LinuxItem {
            service: SERVICE,
            account: "synthetic-other-account",
            target: Some("default"),
            default_collection: true,
        },
    ];
    assert_eq!(seam::linux_lookup(&items), Ok(None));
}

fn target_manifest(target: &str) -> &'static str {
    let manifest = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
    let marker = format!("[target.'cfg(target_os = \"{target}\")'.dependencies]");
    let rest = manifest.split_once(&marker).map_or("", |(_, rest)| rest);
    rest.split_once("\n[").map_or(rest, |(section, _)| section)
}

fn dependency_block(section: &str, name: &str) -> String {
    let Some((_, rest)) = section.split_once(&format!("{name} = {{")) else {
        return String::new();
    };
    let body = rest.split_once('}').map_or("", |(body, _)| body);
    body.chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .replace(",]", "]")
}

fn assert_store(target: &str, name: &str, version: &str, feature: Option<&str>, others: &[&str]) {
    let section = target_manifest(target);
    let block = dependency_block(section, name);
    assert!(
        block.contains(&format!("version=\"={version}\"")),
        "missing exact target provider pin"
    );
    assert!(block.contains("default-features=false"));
    match feature {
        Some(feature) => assert!(block.contains(&format!("features=[\"{feature}\"]"))),
        None => {
            // Accept only the supported inline-table keys, with no optional features.
            let raw = section
                .split_once(&format!("\n{name} = {{"))
                .and_then(|(_, rest)| rest.split_once('}').map(|(body, _)| body))
                .unwrap_or("");
            let raw = raw.trim().strip_suffix(',').unwrap_or(raw.trim());
            let mut saw_version = false;
            let mut saw_defaults = false;
            let mut saw_features = false;
            for field in raw.split(',') {
                let (key, value) = field.split_once('=').unwrap_or(("", ""));
                let value = value.trim();
                match key.trim() {
                    "version" if !saw_version && value == format!("\"={version}\"") => {
                        saw_version = true;
                    }
                    "default-features" if !saw_defaults && value == "false" => {
                        saw_defaults = true;
                    }
                    "features"
                        if !saw_features
                            && value
                                .chars()
                                .filter(|ch| !ch.is_whitespace())
                                .eq("[]".chars()) =>
                    {
                        saw_features = true;
                    }
                    _ => panic!("unsupported Windows provider declaration"),
                }
            }
            assert!(saw_version && saw_defaults);
        }
    }
    for other in others {
        assert!(!section.contains(other));
    }
}

#[test]
fn linux_declares_only_the_approved_native_store() {
    assert_store(
        "linux",
        "dbus-secret-service-keyring-store",
        "1.1.0",
        Some("crypto-rust"),
        &["apple-native-keyring-store", "windows-native-keyring-store"],
    );
}

#[test]
fn macos_declares_only_the_approved_native_store() {
    assert_store(
        "macos",
        "apple-native-keyring-store",
        "1.0.3",
        Some("keychain"),
        &[
            "dbus-secret-service-keyring-store",
            "windows-native-keyring-store",
        ],
    );
}

#[test]
fn windows_declares_only_the_approved_native_store() {
    assert_store(
        "windows",
        "windows-native-keyring-store",
        "1.1.0",
        None,
        &[
            "dbus-secret-service-keyring-store",
            "apple-native-keyring-store",
        ],
    );
}

#[test]
fn approved_core_replaces_the_old_keyring_package() {
    let manifest = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
    let dependencies = manifest
        .split_once("\n[dependencies]\n")
        .map_or("", |(_, rest)| rest)
        .split_once("\n[")
        .map_or("", |(section, _)| section);
    let block = dependency_block(dependencies, "keyring-core");
    assert!(block.contains("version=\"=1.1.1\""));
    assert!(block.contains("default-features=false"));
    assert!(!manifest.contains("keyring = {"));
}

#[test]
fn linux_legacy_fallback_keeps_old_default_collection_search_semantics() {
    // The old collection fallback searched service and account without a target filter.
    let items = [LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: Some("synthetic-alternate"),
        default_collection: true,
    }];
    assert_eq!(seam::linux_lookup(&items), Ok(Some(0)));
}

#[test]
fn linux_legacy_fallback_does_not_search_other_collections() {
    let items = [LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: None,
        default_collection: false,
    }];
    assert_eq!(seam::linux_lookup(&items), Ok(None));
}

#[derive(Clone, Copy)]
enum Platform {
    Linux,
    MacOs,
    Windows,
}

#[derive(Debug, PartialEq, Eq)]
struct Identity {
    service: &'static str,
    account: &'static str,
    target: Option<&'static str>,
    scope: &'static str,
}

#[test]
fn linux_uses_existing_service_account_and_default_target() {
    assert_eq!(
        seam::identity(Platform::Linux),
        Some(Identity {
            service: SERVICE,
            account: ACCOUNT,
            target: Some("default"),
            scope: "secret-service"
        })
    );
}

#[test]
fn macos_uses_existing_generic_password_service_and_account() {
    assert_eq!(
        seam::identity(Platform::MacOs),
        Some(Identity {
            service: SERVICE,
            account: ACCOUNT,
            target: None,
            scope: "generic-password"
        })
    );
}

#[test]
fn windows_uses_existing_generic_credential_target() {
    assert_eq!(
        seam::identity(Platform::Windows),
        Some(Identity {
            service: SERVICE,
            account: ACCOUNT,
            target: Some("default.dev.bronzepilot.encryption-key"),
            scope: "generic-credential"
        })
    );
}

#[test]
fn wrong_length_decoded_key_is_never_replaced() {
    let mut store = Store::new(ReadOutcome::WrongLength);
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::InvalidKey)
    );
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn random_failure_never_writes_or_returns_a_key() {
    let mut store = Store::new(ReadOutcome::Missing);
    store.entropy_fails = true;
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::RandomUnavailable)
    );
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn explicit_retry_recovers_from_provider_setup_failure() {
    let mut store = Store::new(ReadOutcome::Present);
    store.setup_fails = true;
    assert_eq!(
        seam::read_or_create(&mut store).err(),
        Some(VaultError::Unavailable)
    );
    assert_eq!(store.reads, 0);
    assert!(store.writes.is_empty());
    store.setup_fails = false;
    let key = seam::read_or_create(&mut store)
        .unwrap_or_else(|_| panic!("retry must rebuild the restored provider"));
    assert_eq!(key.expose_to_vault(), &KEY);
    assert_eq!(store.reads, 1);
    assert!(store.writes.is_empty());
}

#[test]
fn linux_exact_target_ambiguity_fails_closed() {
    let item = LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: Some("default"),
        default_collection: false,
    };
    assert_eq!(
        seam::linux_lookup(&[item, item]),
        Err(VaultError::Unavailable)
    );
}

#[test]
fn linux_default_collection_ambiguity_fails_closed() {
    let item = LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: None,
        default_collection: true,
    };
    assert_eq!(
        seam::linux_lookup(&[item, item]),
        Err(VaultError::Unavailable)
    );
}

#[test]
fn linux_incomplete_exact_lookup_does_not_fall_back() {
    let item = LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: None,
        default_collection: true,
    };
    assert_eq!(
        seam::linux_lookup_with_failure(&[item], Some(super::provider::LinuxScope::ExactTarget),),
        Err(VaultError::Unavailable)
    );
}

#[test]
fn linux_exact_match_does_not_visit_the_failing_fallback() {
    let item = LinuxItem {
        service: SERVICE,
        account: ACCOUNT,
        target: Some("default"),
        default_collection: false,
    };
    assert_eq!(
        seam::linux_lookup_with_failure(
            &[item],
            Some(super::provider::LinuxScope::DefaultCollection),
        ),
        Ok(Some(0))
    );
}
