//! Synthetic contract for non-replacing Linux key creation and confirmation.

use std::cell::RefCell;

use base64::{Engine, engine::general_purpose::STANDARD};

use super::{
    ACCOUNT_NAME, SERVICE_NAME, VaultError,
    provider::{self, Identity, Platform},
};

#[derive(Debug, PartialEq, Eq)]
struct IdentitySnapshot {
    linux: bool,
    service: String,
    account: String,
    target: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Create {
        identity: IdentitySnapshot,
        expected_payload: bool,
        replace: bool,
    },
    Recheck {
        identity: IdentitySnapshot,
    },
}

fn snapshot(identity: &Identity<'_>) -> IdentitySnapshot {
    IdentitySnapshot {
        linux: identity.platform == Platform::Linux,
        service: identity.service.to_owned(),
        account: identity.account.to_owned(),
        target: identity.target.as_deref().map(str::to_owned),
    }
}

fn expected_identity() -> IdentitySnapshot {
    IdentitySnapshot {
        linux: true,
        service: "dev.bronzepilot.encryption-key".to_owned(),
        account: "default".to_owned(),
        target: Some("default".to_owned()),
    }
}

fn run(
    create: Result<u64, VaultError>,
    recheck: Result<Vec<u64>, VaultError>,
) -> (Result<(), VaultError>, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let encoded = STANDARD.encode([73_u8; 32]);
    let result = provider::create_linux_with(
        SERVICE_NAME,
        ACCOUNT_NAME,
        &encoded,
        |identity, payload, replace| {
            events.borrow_mut().push(Event::Create {
                identity: snapshot(identity),
                expected_payload: payload == encoded,
                replace,
            });
            create
        },
        |identity| {
            events.borrow_mut().push(Event::Recheck {
                identity: snapshot(identity),
            });
            recheck
        },
    );
    (result, events.into_inner())
}

fn expected_create() -> Event {
    Event::Create {
        identity: expected_identity(),
        expected_payload: true,
        replace: false,
    }
}

fn expected_recheck() -> Event {
    Event::Recheck {
        identity: expected_identity(),
    }
}

#[test]
fn unique_matching_creation_is_non_replacing_and_confirmed() {
    let (result, events) = run(Ok(41), Ok(vec![41]));
    assert_eq!(events, vec![expected_create(), expected_recheck()]);
    assert_eq!(result, Ok(()));
}

#[test]
fn creation_failure_stops_before_recheck() {
    let (result, events) = run(Err(VaultError::Unavailable), Ok(vec![41]));
    assert_eq!(events, vec![expected_create()]);
    assert_eq!(result, Err(VaultError::Unavailable));
}

#[test]
fn failed_recheck_refuses_creation() {
    let (result, events) = run(Ok(41), Err(VaultError::Unavailable));
    assert_eq!(events, vec![expected_create(), expected_recheck()]);
    assert_eq!(result, Err(VaultError::Unavailable));
}

#[test]
fn missing_recheck_identity_refuses_creation() {
    let (result, events) = run(Ok(41), Ok(vec![]));
    assert_eq!(events, vec![expected_create(), expected_recheck()]);
    assert_eq!(result, Err(VaultError::Unavailable));
}

#[test]
fn different_recheck_identity_refuses_creation() {
    let (result, events) = run(Ok(41), Ok(vec![43]));
    assert_eq!(events, vec![expected_create(), expected_recheck()]);
    assert_eq!(result, Err(VaultError::Unavailable));
}

#[test]
fn multiple_distinct_recheck_identities_refuse_creation() {
    let (result, events) = run(Ok(41), Ok(vec![41, 43]));
    assert_eq!(events, vec![expected_create(), expected_recheck()]);
    assert_eq!(result, Err(VaultError::Unavailable));
}

#[test]
fn duplicate_recheck_identities_refuse_creation() {
    let (result, events) = run(Ok(41), Ok(vec![41, 41]));
    assert_eq!(events, vec![expected_create(), expected_recheck()]);
    assert_eq!(result, Err(VaultError::Unavailable));
}
