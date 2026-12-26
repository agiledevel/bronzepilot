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
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("profiles.db");
    let (ready_tx, ready_rx) = sync_channel(1);
    let (resume_tx, resume_rx) = sync_channel(1);
    let (journal_tx, journal_rx) = sync_channel(1);
    let worker_path = path.clone();
    let worker = thread::spawn(move || {
        AFTER_MIGRATION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                ready_tx.send(()).expect("report migration");
                resume_rx.recv_timeout(WATCHDOG).expect("resume opener");
            }))
        });
        AFTER_JOURNAL.with(|hook| *hook.borrow_mut() = Some(journal_tx));
        Database::open(&worker_path)
    });
    ready_rx.recv_timeout(WATCHDOG).expect("migration event");
    let peer = Connection::open(&path).expect("open peer");
    peer.execute_batch("BEGIN IMMEDIATE")
        .expect("reserve writer");
    let version: i64 = peer
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .expect("version");
    assert_eq!(version, 1);
    if release_before_attempt {
        peer.execute_batch("ROLLBACK").expect("release control");
    }
    resume_tx.send(()).expect("resume");
    let observed = journal_rx.recv_timeout(WATCHDOG);
    if !release_before_attempt {
        peer.execute_batch("ROLLBACK").expect("release writer");
    }
    let opened = worker.join().expect("join opener");
    observed.expect("journal event");
    let database =
        opened.unwrap_or_else(|_| panic!("one open must finish after transient contention"));
    let mode: String = database
        .connection
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .expect("journal mode");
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
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("profiles.db");
    let setup = Connection::open(&path).expect("setup");
    super::migrate(&mut { setup }).expect("migration");
    let peer = Connection::open(&path).expect("peer");
    peer.execute_batch("INSERT INTO preferences VALUES ('sentinel','synthetic')")
        .expect("sentinel");
    let (ready_tx, ready_rx) = sync_channel(1);
    let (resume_tx, resume_rx) = sync_channel(1);
    let worker_path = path.clone();
    let (done_tx, done_rx) = sync_channel(1);
    let worker = thread::spawn(move || {
        AFTER_MIGRATION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                ready_tx.send(()).expect("migration event");
                resume_rx.recv_timeout(WATCHDOG).expect("resume");
            }))
        });
        let start = Instant::now();
        let result = Database::open(&worker_path);
        done_tx.send((result, start.elapsed())).expect("result");
    });
    ready_rx.recv_timeout(WATCHDOG).expect("migration event");
    peer.execute_batch("BEGIN IMMEDIATE").expect("reserve");
    resume_tx.send(()).expect("resume");
    let result = done_rx.recv_timeout(WATCHDOG);
    peer.execute_batch("ROLLBACK").expect("release");
    worker.join().expect("join");
    let (result, elapsed) = result.expect("bounded result");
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
    let reopened = Database::open(&path).expect("explicit reopen");
    let sentinel: String = reopened
        .connection
        .query_row(
            "SELECT value FROM preferences WHERE name='sentinel'",
            [],
            |r| r.get(0),
        )
        .expect("sentinel");
    assert_eq!(sentinel, "synthetic");
    assert!(
        elapsed >= Duration::from_secs(4) && elapsed < WATCHDOG,
        "budget elapsed: {elapsed:?}"
    );
}

#[test]
fn four_open_connections_share_complete_configuration_and_data() {
    use std::sync::{Arc, Barrier};
    let dir = tempfile::tempdir().expect("temporary directory");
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
        worker.join().expect("join opener");
    }
    let databases: Vec<_> = results
        .into_iter()
        .map(|result| result.expect("bounded open").expect("open"))
        .collect();
    for database in &databases {
        let c = &database.connection;
        let version: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .expect("version");
        let foreign_keys: i64 = c
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .expect("foreign keys");
        let synchronous: i64 = c
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .expect("synchronous");
        let timeout: i64 = c
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .expect("timeout");
        let mode: String = c
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .expect("mode");
        let tables: i64 = c.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('profiles','credential_references','encrypted_values','preferences')", [], |r| r.get(0)).expect("tables");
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
        .expect("write");
    for database in &databases {
        let value: String = database
            .connection
            .query_row(
                "SELECT value FROM preferences WHERE name='sentinel'",
                [],
                |r| r.get(0),
            )
            .expect("read");
        assert_eq!(value, "synthetic");
    }
    drop(databases);
    let reopened = Database::open(&path).expect("reopen");
    let value: String = reopened
        .connection
        .query_row(
            "SELECT value FROM preferences WHERE name='sentinel'",
            [],
            |r| r.get(0),
        )
        .expect("read after reopen");
    assert_eq!(value, "synthetic");
}
