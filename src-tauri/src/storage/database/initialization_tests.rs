//! Event-controlled checks for file-backed initialization.
use super::{Database, StorageError};
use rusqlite::{Connection, Error, ErrorCode};
use std::{
    cell::RefCell,
    sync::mpsc::{SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

const WATCHDOG: Duration = Duration::from_secs(10);
thread_local! {
    static AFTER_MIGRATION: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
    static AFTER_JOURNAL: RefCell<Option<SyncSender<()>>> = const { RefCell::new(None) };
}

pub(super) fn after_migration() {
    AFTER_MIGRATION.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
}

// Observes a completed first attempt or a coordinated wait, without injecting
// errors or controlling the production result.
pub(super) fn journal_contention_point() {
    AFTER_JOURNAL.with(|hook| {
        if let Some(sender) = hook.borrow_mut().take() {
            let _ = sender.send(());
        }
    });
}

fn overlap(release_before_attempt: bool) {
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error:?}"));
    let path = dir.path().join("profiles.db");
    let (ready_tx, ready_rx) = sync_channel(1);
    let (resume_tx, resume_rx) = sync_channel(1);
    let (journal_tx, journal_rx) = sync_channel(1);
    let worker_path = path.clone();
    let worker = thread::spawn(move || {
        AFTER_MIGRATION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                ready_tx
                    .send(())
                    .unwrap_or_else(|error| panic!("report migration: {error:?}"));
                resume_rx
                    .recv_timeout(WATCHDOG)
                    .unwrap_or_else(|error| panic!("resume opener: {error:?}"));
            }))
        });
        AFTER_JOURNAL.with(|hook| *hook.borrow_mut() = Some(journal_tx));
        Database::open(&worker_path)
    });
    ready_rx
        .recv_timeout(WATCHDOG)
        .unwrap_or_else(|error| panic!("migration event: {error:?}"));
    let peer = Connection::open(&path).unwrap_or_else(|error| panic!("open peer: {error:?}"));
    peer.execute_batch("BEGIN IMMEDIATE")
        .unwrap_or_else(|error| panic!("reserve writer: {error:?}"));
    let version: i64 = peer
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap_or_else(|error| panic!("version: {error:?}"));
    assert_eq!(version, 1);
    if release_before_attempt {
        peer.execute_batch("ROLLBACK")
            .unwrap_or_else(|error| panic!("release control: {error:?}"));
    }
    resume_tx
        .send(())
        .unwrap_or_else(|error| panic!("resume: {error:?}"));
    let observed = journal_rx.recv_timeout(WATCHDOG);
    if !release_before_attempt {
        peer.execute_batch("ROLLBACK")
            .unwrap_or_else(|error| panic!("release writer: {error:?}"));
    }
    let opened = worker
        .join()
        .unwrap_or_else(|error| panic!("join opener: {error:?}"));
    observed.unwrap_or_else(|error| panic!("journal event: {error:?}"));
    let database =
        opened.unwrap_or_else(|_| panic!("one open must finish after transient contention"));
    let mode: String = database
        .connection
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap_or_else(|error| panic!("journal mode: {error:?}"));
    assert_eq!(mode, "wal");
}

#[test]
fn wal_transition_control_without_overlap() {
    overlap(true);
}

#[test]
fn wal_transition_recovers_from_transient_writer() {
    overlap(false);
}

#[test]
fn persistent_writer_exhausts_budget_and_can_reopen() {
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error:?}"));
    let path = dir.path().join("profiles.db");
    let setup = Connection::open(&path).unwrap_or_else(|error| panic!("setup: {error:?}"));
    super::migrate(&mut { setup }).unwrap_or_else(|error| panic!("migration: {error:?}"));
    let peer = Connection::open(&path).unwrap_or_else(|error| panic!("peer: {error:?}"));
    peer.execute_batch("INSERT INTO preferences VALUES ('sentinel','synthetic')")
        .unwrap_or_else(|error| panic!("sentinel: {error:?}"));
    let (ready_tx, ready_rx) = sync_channel(1);
    let (resume_tx, resume_rx) = sync_channel(1);
    let worker_path = path.clone();
    let (done_tx, done_rx) = sync_channel(1);
    let worker = thread::spawn(move || {
        AFTER_MIGRATION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                ready_tx
                    .send(())
                    .unwrap_or_else(|error| panic!("migration event: {error:?}"));
                resume_rx
                    .recv_timeout(WATCHDOG)
                    .unwrap_or_else(|error| panic!("resume: {error:?}"));
            }))
        });
        let start = Instant::now();
        let result = Database::open(&worker_path);
        done_tx
            .send((result, start.elapsed()))
            .unwrap_or_else(|error| panic!("result: {error:?}"));
    });
    ready_rx
        .recv_timeout(WATCHDOG)
        .unwrap_or_else(|error| panic!("migration event: {error:?}"));
    peer.execute_batch("BEGIN IMMEDIATE")
        .unwrap_or_else(|error| panic!("reserve: {error:?}"));
    resume_tx
        .send(())
        .unwrap_or_else(|error| panic!("resume: {error:?}"));
    let result = done_rx.recv_timeout(WATCHDOG);
    peer.execute_batch("ROLLBACK")
        .unwrap_or_else(|error| panic!("release: {error:?}"));
    worker
        .join()
        .unwrap_or_else(|error| panic!("join: {error:?}"));
    let (result, elapsed) = result.unwrap_or_else(|error| panic!("bounded result: {error:?}"));
    assert_eq!(
        result.as_ref().err().map(ToString::to_string).as_deref(),
        Some("storage database operation failed")
    );
    match result {
        Err(StorageError::Database(Error::SqliteFailure(code, _))) => {
            assert_eq!(code.code, ErrorCode::DatabaseBusy)
        }
        _ => panic!("expected busy storage failure"),
    }
    let reopened =
        Database::open(&path).unwrap_or_else(|error| panic!("explicit reopen: {error:?}"));
    let sentinel: String = reopened
        .connection
        .query_row(
            "SELECT value FROM preferences WHERE name='sentinel'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|error| panic!("sentinel: {error:?}"));
    assert_eq!(sentinel, "synthetic");
    assert!(
        elapsed >= Duration::from_secs(4) && elapsed < WATCHDOG,
        "budget elapsed: {elapsed:?}"
    );
}

#[test]
fn four_open_connections_share_complete_configuration_and_data() {
    use std::sync::{Arc, Barrier};
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("temporary directory: {error:?}"));
    let path = dir.path().join("profiles.db");
    let barrier = Arc::new(Barrier::new(4));
    let mut receivers = Vec::new();
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let path = path.clone();
            let barrier = Arc::clone(&barrier);
            let (sender, receiver) = sync_channel(1);
            receivers.push(receiver);
            thread::spawn(move || {
                barrier.wait();
                let _ = sender.send(Database::open(&path));
            })
        })
        .collect();
    let results: Vec<_> = receivers
        .into_iter()
        .map(|receiver| receiver.recv_timeout(WATCHDOG))
        .collect();
    for worker in workers {
        worker
            .join()
            .unwrap_or_else(|error| panic!("join opener: {error:?}"));
    }
    let databases: Vec<_> = results
        .into_iter()
        .map(|result| {
            result
                .unwrap_or_else(|error| panic!("bounded open: {error:?}"))
                .unwrap_or_else(|error| panic!("open: {error:?}"))
        })
        .collect();
    for database in &databases {
        let c = &database.connection;
        let version: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap_or_else(|error| panic!("version: {error:?}"));
        let foreign_keys: i64 = c
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .unwrap_or_else(|error| panic!("foreign keys: {error:?}"));
        let synchronous: i64 = c
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .unwrap_or_else(|error| panic!("synchronous: {error:?}"));
        let timeout: i64 = c
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .unwrap_or_else(|error| panic!("timeout: {error:?}"));
        let mode: String = c
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap_or_else(|error| panic!("mode: {error:?}"));
        let tables: i64 = c.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('profiles','credential_references','encrypted_values','preferences')", [], |r| r.get(0)).unwrap_or_else(|error| panic!("tables: {error:?}"));
        assert_eq!(
            (
                version,
                foreign_keys,
                synchronous,
                timeout,
                mode.as_str(),
                tables
            ),
            (1, 1, 2, 5000, "wal", 4)
        );
    }
    databases[0]
        .connection
        .execute(
            "INSERT INTO preferences VALUES ('sentinel','synthetic')",
            [],
        )
        .unwrap_or_else(|error| panic!("write: {error:?}"));
    for database in &databases {
        let value: String = database
            .connection
            .query_row(
                "SELECT value FROM preferences WHERE name='sentinel'",
                [],
                |r| r.get(0),
            )
            .unwrap_or_else(|error| panic!("read: {error:?}"));
        assert_eq!(value, "synthetic");
    }
    drop(databases);
    let reopened = Database::open(&path).unwrap_or_else(|error| panic!("reopen: {error:?}"));
    let value: String = reopened
        .connection
        .query_row(
            "SELECT value FROM preferences WHERE name='sentinel'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|error| panic!("read after reopen: {error:?}"));
    assert_eq!(value, "synthetic");
}
