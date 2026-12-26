//! Synthetic Linux default-alias and direct-dependency contract.

use std::cell::Cell;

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
    specifiers: Cell<usize>,
}

impl Backend<'_> {
    fn resolve_alias(&self) -> Result<&'static str, VaultError> {
        self.alias_reads.set(self.alias_reads.get() + 1);
        match self.reply {
            AliasReply::Found(path) => Ok(path),
            AliasReply::Missing | AliasReply::Unavailable => Err(VaultError::Unavailable),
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
            Some(self.0.resolve_alias()?)
        } else {
            None
        };
        for (index, item) in self.0.items.iter().enumerate() {
            let default_collection = match alias {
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

#[test]
fn linux_direct_alias_dependency_is_exact_and_target_scoped() {
    let manifest = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
    let mut section = "";
    let mut declarations = Vec::new();
    let mut lines = manifest.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            assert!(
                !section.contains("dbus-secret-service"),
                "unsupported dependency table syntax"
            );
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().trim_matches('"').trim_matches('\'');
            if key == "dbus-secret-service" {
                let mut value = value.trim().to_owned();
                if value.starts_with('{') {
                    while !value.contains('}') {
                        let next = lines
                            .next()
                            .unwrap_or_else(|| panic!("dependency declaration must close"));
                        value.push_str(next.trim());
                    }
                }
                declarations.push((section, value));
            }
        }
    }
    assert_eq!(
        declarations.len(),
        1,
        "one direct Linux dependency is required"
    );
    assert_eq!(
        declarations[0].0,
        "[target.'cfg(target_os = \"linux\")'.dependencies]"
    );
    let value: String = declarations[0]
        .1
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let exact = |value: &str| value == "\"=4.2.1\"" || value == "'=4.2.1'";
    let pinned = if value.starts_with('{') && value.ends_with('}') {
        let fields = value[1..value.len() - 1].split(',').collect::<Vec<_>>();
        for field in &fields {
            if let Some((key, value)) = field.split_once('=') {
                match key.trim_matches('"').trim_matches('\'') {
                    "package" => assert!(
                        value == "\"dbus-secret-service\"" || value == "'dbus-secret-service'"
                    ),
                    "optional" => assert_eq!(value, "false"),
                    _ => {}
                }
            }
        }
        fields.iter().any(|field| {
            field.split_once('=').is_some_and(|(key, value)| {
                key.trim_matches('"').trim_matches('\'') == "version" && exact(value)
            })
        })
    } else {
        exact(&value)
    };
    assert!(
        pinned,
        "direct Linux dependency must be pinned exactly to 4.2.1"
    );
}

#[test]
fn resolved_default_alias_selects_actual_collection_not_guessed_name() {
    let items = [
        Item {
            target: None,
            collection: "/synthetic/guessed-default",
        },
        Item {
            target: None,
            collection: "/synthetic/actual-login",
        },
    ];
    let backend = Backend {
        reply: AliasReply::Found("/synthetic/actual-login"),
        items: &items,
        alias_reads: Cell::new(0),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Ok(Some(1)));
    assert_eq!(backend.alias_reads.get(), 1);
    assert_eq!(backend.specifiers.get(), 0);
}

#[test]
fn default_alias_does_not_match_another_collection_with_a_common_prefix() {
    let items = [Item {
        target: None,
        collection: "/synthetic/login-other",
    }];
    let backend = Backend {
        reply: AliasReply::Found("/synthetic/login"),
        items: &items,
        alias_reads: Cell::new(0),
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Ok(None));
    assert_eq!(backend.alias_reads.get(), 1);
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
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Err(VaultError::Unavailable));
    assert_eq!(backend.alias_reads.get(), 1);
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
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Err(VaultError::Unavailable));
    assert_eq!(backend.alias_reads.get(), 1);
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
        specifiers: Cell::new(0),
    };
    assert_eq!(lookup(&backend), Ok(Some(0)));
    assert_eq!(backend.alias_reads.get(), 0);
    assert_eq!(backend.specifiers.get(), 0);
}
