use daylight_core::commands::{Command, CommandError, TaskEdit};
use daylight_core::creation::{HabitDraft, TaskDraft};
use daylight_core::document::Value;
use daylight_core::engine::*;
use daylight_core::habits::{HabitKind, RangePreset, parse_day};
use daylight_core::storage::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::thread;
use std::time::Duration;

const ID: &str = "Task.md";
const URI: &str = "content://provider/tree/tasks/document/42";
const STAMP: &str = "2026-11-24T12:00:00-05:00";
const RAW: &str = include_str!("fixtures/preserved.md");

#[derive(Clone, Copy, Default)]
enum Fault {
    #[default]
    None,
    Backup,
    PartialWrite,
    Mismatch,
    Readback,
    CreateWrite,
    CreateValidPartial,
}

#[derive(Default)]
struct Memory {
    entries: Vec<ListedDocument>,
    files: BTreeMap<String, Vec<u8>>,
    backups: BTreeMap<String, Vec<u8>>,
    list_failure: bool,
    unreadable: BTreeSet<String>,
    fault: Fault,
    reads: usize,
    lists: usize,
    writes: usize,
    wrote: bool,
    creates: usize,
    provider_name: Option<String>,
    provider_logical_id: Option<String>,
    create_race: bool,
    backup_failure_id: Option<String>,
    change_during_backup: bool,
    hide_extensionless: bool,
}

struct Store {
    memory: Arc<Mutex<Memory>>,
    verification_gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

impl DocumentStorage for Store {
    fn replacement_mode(&self) -> ReplacementMode {
        ReplacementMode::RecoverableOverwrite
    }
    fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
        let (wrote, fault) = {
            let mut memory = self.memory.lock().unwrap();
            memory.reads += 1;
            if memory.unreadable.contains(id) {
                return Err(BackendError::Io("read denied".into()));
            }
            (memory.wrote, memory.fault)
        };
        if wrote {
            if let Some((reached, release)) = self.verification_gate.take() {
                reached.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            if matches!(fault, Fault::Readback) {
                return Err(BackendError::Io("readback denied".into()));
            }
        }
        Ok(self.memory.lock().unwrap().files.get(id).cloned())
    }
    fn backup(&mut self, id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError> {
        let mut memory = self.memory.lock().unwrap();
        if matches!(memory.fault, Fault::Backup) || memory.backup_failure_id.as_deref() == Some(id)
        {
            return Err(BackendError::Io("backup denied".into()));
        }
        let location = format!("recovery:{}", memory.backups.len());
        memory.backups.insert(location.clone(), original.to_vec());
        if memory.change_during_backup {
            memory
                .files
                .insert(id.into(), RAW.replace("home", "work").into_bytes());
        }
        Ok(RecoveryCopy { location })
    }
    fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError> {
        Ok(self.memory.lock().unwrap().backups[&copy.location].clone())
    }
    fn replace(
        &mut self,
        id: &str,
        expected: &[u8],
        replacement: &[u8],
    ) -> Result<(), BackendError> {
        let mut memory = self.memory.lock().unwrap();
        if memory.files.get(id).map(Vec::as_slice) != Some(expected) {
            return Err(BackendError::SourceChanged {
                actual: memory.files.get(id).map(|bytes| Fingerprint::of(bytes)),
            });
        }
        memory.writes += 1;
        memory.wrote = true;
        let bytes = match memory.fault {
            Fault::PartialWrite => replacement[..replacement.len() / 2].to_vec(),
            Fault::Mismatch => b"unexpected bytes".to_vec(),
            _ => replacement.to_vec(),
        };
        memory.files.insert(id.into(), bytes);
        if matches!(memory.fault, Fault::PartialWrite) {
            return Err(BackendError::Io("interrupted overwrite".into()));
        }
        Ok(())
    }
    fn create_new(
        &mut self,
        filename: &str,
        bytes: &[u8],
    ) -> Result<CreatedDocument, BackendError> {
        let mut memory = self.memory.lock().unwrap();
        if memory.create_race {
            memory.create_race = false;
            memory.entries.push(ListedDocument {
                logical_id: filename.into(),
                storage_id: "uri:raced".into(),
                filename: filename.into(),
            });
            memory
                .files
                .insert("uri:raced".into(), RAW.as_bytes().to_vec());
            return Err(BackendError::AlreadyExists);
        }
        if memory
            .entries
            .iter()
            .any(|entry| entry.filename == filename)
        {
            return Err(BackendError::AlreadyExists);
        }
        memory.creates += 1;
        let name = memory
            .provider_name
            .clone()
            .unwrap_or_else(|| filename.into());
        let created = CreatedDocument {
            logical_id: memory
                .provider_logical_id
                .clone()
                .unwrap_or_else(|| name.clone()),
            id: format!("content://provider/new/{}", memory.creates),
            filename: name,
        };
        memory.entries.push(ListedDocument {
            logical_id: created.logical_id.clone(),
            storage_id: created.id.clone(),
            filename: created.filename.clone(),
        });
        let bytes = if matches!(memory.fault, Fault::CreateWrite) {
            b"partial".to_vec()
        } else if matches!(memory.fault, Fault::CreateValidPartial) {
            bytes[..bytes.len() - 3].to_vec()
        } else if matches!(memory.fault, Fault::Mismatch) {
            b"wrong bytes".to_vec()
        } else {
            bytes.to_vec()
        };
        memory.files.insert(created.id.clone(), bytes);
        memory.wrote = true;
        if matches!(memory.fault, Fault::CreateWrite | Fault::CreateValidPartial) {
            return Err(BackendError::CreationFailed {
                created,
                message: "interrupted new file write".into(),
            });
        }
        Ok(created)
    }
}

impl VaultStorage for Store {
    fn list(&mut self) -> Result<Vec<ListedDocument>, BackendError> {
        let mut memory = self.memory.lock().unwrap();
        memory.lists += 1;
        if memory.list_failure {
            return Err(BackendError::Io("folder access revoked".into()));
        }
        Ok(memory
            .entries
            .iter()
            .filter(|entry| !memory.hide_extensionless || entry.filename.ends_with(".md"))
            .cloned()
            .collect())
    }
}

fn fixture() -> (Engine<Store>, Arc<Mutex<Memory>>) {
    let memory = Arc::new(Mutex::new(Memory::default()));
    add(&memory, ID, URI, ID, RAW.as_bytes());
    let engine = Engine::new(Store {
        memory: memory.clone(),
        verification_gate: None,
    });
    (engine, memory)
}

fn add(memory: &Mutex<Memory>, logical: &str, storage: &str, name: &str, raw: &[u8]) {
    let mut memory = memory.lock().unwrap();
    memory.entries.push(ListedDocument {
        logical_id: logical.into(),
        storage_id: storage.into(),
        filename: name.into(),
    });
    memory.files.insert(storage.into(), raw.to_vec());
}

fn query() -> ViewQuery {
    ViewQuery {
        day: parse_day("2026-11-24").unwrap(),
        today: parse_day("2026-11-24").unwrap(),
        habit_range: RangePreset::Week,
    }
}
fn log() -> Command {
    Command::AppendTime {
        date: query().day,
        minutes: 5,
        note: None,
    }
}
fn version(engine: &Engine<Store>) -> u64 {
    engine.document(ID).unwrap().0.revision
}

#[test]
fn refresh_and_queries_never_write_or_materialize_and_snapshots_are_owned() {
    let (engine, memory) = fixture();
    assert!(!engine.snapshot(query()).unwrap().loaded);
    assert_eq!(
        engine.execute(ID, 0, &log(), STAMP).unwrap_err(),
        EngineError::NotLoaded
    );
    add(
        &memory,
        "Daily.md",
        "uri:daily",
        "Daily.md",
        b"---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261101;FREQ:DAILY\n---\n",
    );
    let report = engine.refresh().unwrap();
    assert_eq!(
        (report.listed, report.read, report.parsed, report.reused),
        (2, 2, 2, 0)
    );
    let before = engine.snapshot(query()).unwrap();
    assert_eq!(before.day.rows().count(), 2);
    let mut historical = query();
    historical.day = parse_day("2025-11-24").unwrap();
    engine.snapshot(historical).unwrap();
    engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    assert_eq!(before.day.total_minutes, 0);
    assert_eq!(engine.snapshot(query()).unwrap().day.total_minutes, 5);
    let memory = memory.lock().unwrap();
    assert_eq!(memory.writes, 1);
    assert!(!String::from_utf8_lossy(&memory.files["uri:daily"]).contains("active_instances"));
}

#[test]
fn refresh_reads_contents_reuses_exact_bytes_and_detects_same_size_edits() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let old = version(&engine);
    let revision = engine.snapshot(query()).unwrap().revision;
    let report = engine.refresh().unwrap();
    assert_eq!((report.read, report.reused, report.parsed), (1, 1, 0));
    assert_eq!(engine.snapshot(query()).unwrap().revision, revision);
    let changed = RAW.replace("home", "work");
    assert_eq!(changed.len(), RAW.len());
    memory
        .lock()
        .unwrap()
        .files
        .insert(URI.into(), changed.into_bytes());
    let report = engine.refresh().unwrap();
    assert_eq!((report.read, report.reused, report.parsed), (1, 0, 1));
    assert!(version(&engine) > old);
    assert!(
        engine
            .snapshot(query())
            .unwrap()
            .day
            .rows()
            .next()
            .unwrap()
            .tags
            .contains(&"work".into())
    );
    assert!(matches!(
        engine.execute(ID, old, &log(), STAMP),
        Err(EngineError::StaleRevision { .. })
    ));
    assert_eq!(memory.lock().unwrap().writes, 0);
}

#[test]
fn successful_commands_publish_verified_documents_using_the_storage_uri() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let old = version(&engine);
    let result = engine.execute(ID, old, &log(), STAMP).unwrap();
    assert_eq!(result.receipt.document_id, URI);
    assert_eq!(result.document.logical_id, ID);
    assert_eq!(result.document.state, DocumentState::Ready);
    assert!(result.document.revision > old);
    assert!(result.document.undo_id.is_some());
    assert_eq!(result.receipt.document, engine.document(ID).unwrap().1);
    assert_eq!(
        memory.lock().unwrap().files[URI],
        result.receipt.document.raw().as_bytes()
    );
    assert!(matches!(
        engine.execute(ID, old, &log(), STAMP),
        Err(EngineError::StaleRevision { .. })
    ));
    assert_eq!(memory.lock().unwrap().writes, 1);
}

#[test]
fn stale_or_deleted_sources_require_reload_and_never_publish_the_prepared_edit() {
    for deleted in [false, true] {
        let (engine, memory) = fixture();
        engine.refresh().unwrap();
        let old = version(&engine);
        if deleted {
            memory.lock().unwrap().files.remove(URI);
        } else {
            memory
                .lock()
                .unwrap()
                .files
                .insert(URI.into(), RAW.replace("home", "work").into_bytes());
        }
        let EngineError::Commit(error) = engine.execute(ID, old, &log(), STAMP).unwrap_err() else {
            panic!()
        };
        assert_eq!(error.kind, FailureKind::StaleSource);
        let snapshot = engine.snapshot(query()).unwrap();
        assert_eq!(snapshot.day.rows().count(), 0);
        assert_eq!(snapshot.documents[0].state, DocumentState::NeedsReload);
        assert!(snapshot.documents[0].commit_error.is_some());
        assert_eq!(engine.document(ID).unwrap().1.raw(), RAW);
        assert!(matches!(
            engine.execute(ID, old, &log(), STAMP),
            Err(EngineError::ReloadRequired(_))
        ));
        assert_eq!(memory.lock().unwrap().writes, 0);
        engine.refresh().unwrap();
        if deleted {
            assert!(engine.snapshot(query()).unwrap().documents.is_empty());
        } else {
            assert_eq!(engine.document(ID).unwrap().0.state, DocumentState::Ready);
        }
    }
}

#[test]
fn backup_failure_preserves_confirmed_state_and_existing_undo() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let first = engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    memory.lock().unwrap().fault = Fault::Backup;
    let error = engine
        .execute(ID, first.document.revision, &log(), STAMP)
        .unwrap_err();
    assert!(matches!(
        error,
        EngineError::Commit(CommitError {
            phase: Phase::Backup,
            ..
        })
    ));
    assert_eq!(engine.document(ID).unwrap().0, first.document);
    assert_eq!(engine.snapshot(query()).unwrap().day.total_minutes, 5);
    memory.lock().unwrap().fault = Fault::None;
    engine
        .undo(ID, first.document.revision, first.document.undo_id.unwrap())
        .unwrap();
    assert_eq!(engine.document(ID).unwrap().1.raw(), RAW);
}

#[test]
fn partial_writes_and_unverified_readback_keep_recovery_and_require_reload() {
    for fault in [Fault::PartialWrite, Fault::Mismatch, Fault::Readback] {
        let (engine, memory) = fixture();
        engine.refresh().unwrap();
        memory.lock().unwrap().fault = fault;
        let error = engine
            .execute(ID, version(&engine), &log(), STAMP)
            .unwrap_err();
        let EngineError::Commit(error) = error else {
            panic!()
        };
        assert!(error.context.write_may_have_occurred);
        assert!(error.context.recovery_verified);
        assert_eq!(
            memory.lock().unwrap().backups[&error.context.recovery.unwrap().location],
            RAW.as_bytes()
        );
        let snapshot = engine.snapshot(query()).unwrap();
        assert_eq!(snapshot.documents[0].state, DocumentState::NeedsReload);
        assert_eq!(snapshot.documents[0].undo_id, None);
        assert_eq!(snapshot.day.total_minutes, 0);
        assert_eq!(snapshot.day.rows().count(), 0);
        assert_eq!(engine.document(ID).unwrap().1.raw(), RAW);
        // Reload adopts whatever actually survived, never the unverified intent.
        memory.lock().unwrap().fault = Fault::None;
        engine.refresh().unwrap();
        if matches!(fault, Fault::Readback) {
            assert_eq!(engine.snapshot(query()).unwrap().day.total_minutes, 5);
        } else {
            assert!(engine.snapshot(query()).unwrap().documents.is_empty());
        }
    }
}

#[test]
fn malformed_unreadable_missing_and_conflict_files_are_isolated() {
    let (engine, memory) = fixture();
    add(
        &memory,
        "Broken.md",
        "uri:broken",
        "Broken.md",
        b"---\ntags: [task\n---\n",
    );
    add(
        &memory,
        "Encoding.md",
        "uri:encoding",
        "Encoding.md",
        &[0xff],
    );
    add(
        &memory,
        "Denied.md",
        "uri:denied",
        "Denied.md",
        RAW.as_bytes(),
    );
    add(
        &memory,
        "Missing.md",
        "uri:missing",
        "Missing.md",
        RAW.as_bytes(),
    );
    add(
        &memory,
        "Copy.md",
        "uri:copy",
        "Task.sync-conflict-20261124.md",
        RAW.as_bytes(),
    );
    add(
        &memory,
        "../Escape.md",
        "uri:escape",
        "../Escape.md",
        RAW.as_bytes(),
    );
    memory
        .lock()
        .unwrap()
        .unreadable
        .insert("uri:denied".into());
    memory.lock().unwrap().files.remove("uri:missing");
    engine.refresh().unwrap();
    let snapshot = engine.snapshot(query()).unwrap();
    assert_eq!(snapshot.documents.len(), 1);
    assert_eq!(snapshot.day.rows().count(), 1);
    assert_eq!(snapshot.load_issues.len(), 6);
    for kind in [
        LoadIssueKind::Parse,
        LoadIssueKind::Encoding,
        LoadIssueKind::Read,
        LoadIssueKind::Missing,
        LoadIssueKind::ConflictCopy,
        LoadIssueKind::InvalidIdentity,
    ] {
        assert!(snapshot.load_issues.iter().any(|issue| issue.kind == kind));
    }
    assert_eq!(memory.lock().unwrap().reads, 5);
}

#[test]
fn all_colliding_logical_storage_or_filename_entries_are_excluded() {
    for duplicate in ["logical", "storage", "filename"] {
        let (engine, memory) = fixture();
        add(
            &memory,
            if duplicate == "logical" {
                ID
            } else {
                "Other.md"
            },
            if duplicate == "storage" {
                URI
            } else {
                "uri:other"
            },
            if duplicate == "filename" {
                ID
            } else {
                "Other.md"
            },
            RAW.as_bytes(),
        );
        engine.refresh().unwrap();
        let snapshot = engine.snapshot(query()).unwrap();
        assert!(snapshot.documents.is_empty());
        assert_eq!(snapshot.load_issues.len(), 2);
        assert!(
            snapshot
                .load_issues
                .iter()
                .all(|issue| issue.kind == LoadIssueKind::DuplicateIdentity)
        );
        assert_eq!(memory.lock().unwrap().reads, 0);
    }
}

#[test]
fn failed_listing_retains_a_labelled_cached_view_and_blocks_saves_until_refresh() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let version = version(&engine);
    memory.lock().unwrap().list_failure = true;
    assert!(matches!(engine.refresh(), Err(EngineError::Backend(_))));
    let snapshot = engine.snapshot(query()).unwrap();
    assert!(snapshot.loaded);
    assert!(snapshot.refresh_error.is_some());
    assert_eq!(snapshot.day.rows().count(), 1);
    assert_eq!(
        engine.execute(ID, version, &log(), STAMP).unwrap_err(),
        EngineError::RefreshRequired
    );
    memory.lock().unwrap().list_failure = false;
    engine.refresh().unwrap();
    assert!(engine.snapshot(query()).unwrap().refresh_error.is_none());
    engine.execute(ID, version, &log(), STAMP).unwrap();
}

#[test]
fn refresh_tracks_deletions_and_identity_changes_without_ghost_rows() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let first = engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    {
        let mut memory = memory.lock().unwrap();
        let bytes = memory.files.remove(URI).unwrap();
        memory.files.insert("uri:renamed".into(), bytes);
        memory.entries[0].storage_id = "uri:renamed".into();
        memory.entries[0].filename = "Renamed.md".into();
    }
    engine.refresh().unwrap();
    let info = engine.document(ID).unwrap().0;
    assert_eq!(info.filename, "Renamed.md");
    assert!(info.revision > first.document.revision);
    assert_eq!(info.undo_id, None);
    engine.execute(ID, info.revision, &log(), STAMP).unwrap();
    memory.lock().unwrap().entries.clear();
    engine.refresh().unwrap();
    assert!(engine.snapshot(query()).unwrap().documents.is_empty());
    assert!(matches!(
        engine.document(ID),
        Err(EngineError::UnknownDocument(_))
    ));
}

#[test]
fn invalid_commands_do_not_write_or_change_revision() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let before = engine.document(ID).unwrap();
    let error = engine
        .execute(
            ID,
            before.0.revision,
            &Command::AppendTime {
                date: query().day,
                minutes: 0,
                note: None,
            },
            STAMP,
        )
        .unwrap_err();
    assert_eq!(error, EngineError::Command(CommandError::InvalidMinutes));
    assert_eq!(engine.document(ID).unwrap(), before);
    assert_eq!(memory.lock().unwrap().writes, 0);
    assert!(memory.lock().unwrap().backups.is_empty());
}

#[test]
fn no_op_still_checks_storage_and_retains_revision_and_undo() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let first = engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    let result = engine
        .execute(
            ID,
            first.document.revision,
            &Command::Edit(TaskEdit::default()),
            STAMP,
        )
        .unwrap();
    assert_eq!(result.receipt.outcome, CommitOutcome::Unchanged);
    assert_eq!(result.document, first.document);
    assert_eq!(memory.lock().unwrap().writes, 1);
    memory
        .lock()
        .unwrap()
        .files
        .insert(URI.into(), RAW.as_bytes().to_vec());
    assert!(matches!(
        engine.execute(
            ID,
            result.document.revision,
            &Command::Edit(TaskEdit::default()),
            STAMP
        ),
        Err(EngineError::Commit(_))
    ));
}

#[test]
fn session_undo_is_ordered_exact_and_survives_an_unchanged_refresh() {
    let (engine, _memory) = fixture();
    engine.refresh().unwrap();
    let first = engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    let second = engine
        .execute(ID, first.document.revision, &log(), STAMP)
        .unwrap();
    assert_eq!(
        engine
            .undo(
                ID,
                second.document.revision,
                first.document.undo_id.unwrap()
            )
            .unwrap_err(),
        EngineError::UnknownUndo
    );
    engine.refresh().unwrap();
    let undo = engine
        .undo(
            ID,
            second.document.revision,
            second.document.undo_id.unwrap(),
        )
        .unwrap();
    assert_eq!(undo.receipt.document, first.receipt.document);
    assert_eq!(undo.document.undo_id, first.document.undo_id);
    let undo = engine
        .undo(ID, undo.document.revision, undo.document.undo_id.unwrap())
        .unwrap();
    assert_eq!(undo.receipt.document.raw(), RAW);
    assert_eq!(undo.document.undo_id, None);
    assert_eq!(
        engine
            .undo(ID, undo.document.revision, first.document.undo_id.unwrap())
            .unwrap_err(),
        EngineError::UnknownUndo
    );
}

#[test]
fn external_changes_clear_undo_and_restart_has_no_inherited_tokens() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let result = engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    {
        let mut memory = memory.lock().unwrap();
        let changed = String::from_utf8(memory.files[URI].clone())
            .unwrap()
            .replace("home", "work");
        memory.files.insert(URI.into(), changed.into_bytes());
    }
    engine.refresh().unwrap();
    assert_eq!(engine.document(ID).unwrap().0.undo_id, None);
    assert_eq!(
        engine
            .undo(ID, version(&engine), result.document.undo_id.unwrap())
            .unwrap_err(),
        EngineError::UnknownUndo
    );
    let restarted = Engine::new(Store {
        memory,
        verification_gate: None,
    });
    restarted.refresh().unwrap();
    assert_eq!(restarted.document(ID).unwrap().0.undo_id, None);
}

#[test]
fn undo_stack_is_bounded_and_preserves_the_retained_exact_chain() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let first = engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    for _ in 0..32 {
        engine.execute(ID, version(&engine), &log(), STAMP).unwrap();
    }
    for _ in 0..32 {
        let info = engine.document(ID).unwrap().0;
        engine
            .undo(ID, info.revision, info.undo_id.unwrap())
            .unwrap();
    }
    let info = engine.document(ID).unwrap().0;
    assert_eq!(info.undo_id, None);
    assert_eq!(engine.document(ID).unwrap().1, first.receipt.document);
    assert_eq!(memory.lock().unwrap().writes, 65);
}

#[test]
fn cloned_handles_serialize_concurrent_commands_and_reject_the_losing_revision() {
    let (engine, memory) = fixture();
    engine.refresh().unwrap();
    let version = version(&engine);
    let barrier = Arc::new(Barrier::new(3));
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let engine = engine.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                engine.execute(ID, version, &log(), STAMP)
            })
        })
        .collect();
    barrier.wait();
    let results: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(EngineError::StaleRevision { .. })))
            .count(),
        1
    );
    assert_eq!(engine.snapshot(query()).unwrap().day.total_minutes, 5);
    assert_eq!(memory.lock().unwrap().writes, 1);
}

#[test]
fn snapshots_wait_for_verification_and_cannot_observe_a_prepared_result() {
    let (_, memory) = fixture();
    let (reached_tx, reached_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let engine = Engine::new(Store {
        memory,
        verification_gate: Some((reached_tx, release_rx)),
    });
    engine.refresh().unwrap();
    let version = version(&engine);
    let writer = engine.clone();
    let writer = thread::spawn(move || writer.execute(ID, version, &log(), STAMP));
    reached_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let reader = engine.clone();
    let (result_tx, result_rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        result_tx.send(reader.snapshot(query())).unwrap();
    });
    assert!(result_rx.try_recv().is_err());
    release_tx.send(()).unwrap();
    let operation = writer.join().unwrap().unwrap();
    let snapshot = result_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    reader.join().unwrap();
    assert_eq!(snapshot.revision, operation.revision);
    assert_eq!(snapshot.day.total_minutes, 5);
}

#[test]
fn habit_commands_use_the_same_authority_and_projection_as_day_commands() {
    let (engine, memory) = fixture();
    add(&memory, "Water.md", "uri:water", "Water.md", b"---\ntags: [habit]\nhabit_type: limit\nhabit_goal: 5\nrecurrence: DTSTART:20261124;FREQ:DAILY\n---\n");
    engine.refresh().unwrap();
    let before = engine.snapshot(query()).unwrap();
    assert_eq!(before.habits.rows[0].projection.value, None);
    let info = engine.document("Water.md").unwrap().0;
    engine
        .execute(
            "Water.md",
            info.revision,
            &Command::SetHabitValue {
                date: query().day,
                value: 0.0,
            },
            STAMP,
        )
        .unwrap();
    let after = engine.snapshot(query()).unwrap();
    assert_eq!(after.habits.rows[0].projection.value, Some(0.0));
    assert!(after.habits.rows[0].projection.completed);
    assert_eq!(
        version(&engine),
        before
            .documents
            .iter()
            .find(|doc| doc.logical_id == ID)
            .unwrap()
            .revision
    );
    assert_eq!(
        engine.document("Water.md").unwrap().1.value("habit_type"),
        Some(&Value::String("limit".into()))
    );
}

#[test]
fn task_navigation_and_habit_backfill_have_independent_dates() {
    let (engine, memory) = fixture();
    add(&memory,"Water.md","uri:water","Water.md",b"---\ntags: [habit]\nhabit_type: limit\nhabit_goal: 5\nrecurrence: DTSTART:20261101;FREQ=DAILY\nhabit_entries: {'2026-11-23': 0}\n---\n");
    engine.refresh().unwrap();
    let snapshot = engine
        .snapshot_for(query(), parse_day("2026-11-23").unwrap())
        .unwrap();
    assert_eq!(snapshot.day.day, query().day);
    assert_eq!(snapshot.habits.day, parse_day("2026-11-23").unwrap());
    assert!(snapshot.habits.rows[0].projection.completed);
    assert_eq!(snapshot.habits.range.end(), query().today);
    assert_eq!(memory.lock().unwrap().writes, 0);
}

#[test]
fn detail_logged_date_is_independent_and_updates_after_each_verified_session() {
    let (engine, _memory) = fixture();
    engine.refresh().unwrap();
    let yesterday = parse_day("2026-11-23").unwrap();
    for _ in 0..2 {
        engine
            .execute(
                ID,
                version(&engine),
                &Command::AppendTime {
                    date: yesterday,
                    minutes: 10,
                    note: None,
                },
                STAMP,
            )
            .unwrap();
    }
    assert_eq!(engine.details(ID, yesterday).unwrap().logged_minutes, 20);
    assert_eq!(engine.details(ID, query().day).unwrap().logged_minutes, 0);
    assert_eq!(
        engine.details(ID, yesterday).unwrap().body,
        daylight_core::document::Document::parse(RAW)
            .unwrap()
            .body()
    );
}

fn habit_draft() -> HabitDraft {
    HabitDraft {
        kind: HabitKind::Limit { goal: 5.0 },
        starts_on: query().today,
        unit: Some("cups".into()),
        target_days_per_week: Some(5),
        body: "Habit notes\n".into(),
    }
}

fn daily(memory: &Mutex<Memory>, name: &str, uri: &str, extra: &str) {
    add(memory, name, uri, name, format!("---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261101;FREQ=DAILY\n{extra}---\nKeep body\n").as_bytes());
}

#[test]
fn capture_creates_once_then_reuses_case_insensitive_cold_repertoire() {
    let (engine, memory) = fixture();
    let draft = TaskDraft {
        scheduled: Some(query().today),
        body: "New body\n".into(),
        ..Default::default()
    };
    let created = engine
        .add_task("Read 12 🐘", &draft, query().today, STAMP)
        .unwrap();
    assert_eq!(created.outcome, CaptureOutcome::Created);
    let info = created.document.unwrap();
    assert_eq!(info.logical_id, "Read 12 🐘.md");
    assert_eq!(info.undo_id, None);
    assert_eq!(
        engine.document(&info.logical_id).unwrap().1.body(),
        "New body\n"
    );
    engine
        .execute(
            &info.logical_id,
            info.revision,
            &Command::Complete { date: query().day },
            STAMP,
        )
        .unwrap();
    let reused = engine
        .add_task("  READ   12 🐘.MD ", &draft, query().today, STAMP)
        .unwrap();
    assert_eq!(reused.outcome, CaptureOutcome::Reused);
    assert_eq!(reused.document.unwrap().logical_id, info.logical_id);
    assert_eq!(memory.lock().unwrap().creates, 1);
    let doc = engine.document(&info.logical_id).unwrap().1;
    assert!(doc.raw().contains("2026-11-24"));
    assert!(doc.value("complete_instances").is_some());
    assert_eq!(engine.snapshot(query()).unwrap().day.now.len(), 1);
}

#[test]
fn capture_reuse_keeps_dates_body_history_and_metadata_and_has_exact_undo() {
    let (engine, memory) = fixture();
    // Engine has not loaded yet; capture must inspect the complete repertoire.
    let draft = TaskDraft {
        floating: true,
        tags: vec!["fresh".into()],
        projects: vec!["new project".into()],
        contexts: vec!["creation only".into()],
        body: "Must not replace old body".into(),
        ..Default::default()
    };
    let reused = engine
        .add_task("task", &draft, query().today, STAMP)
        .unwrap();
    assert_eq!(reused.outcome, CaptureOutcome::Reused);
    let info = reused.document.unwrap();
    let doc = engine.document(ID).unwrap().1;
    assert_eq!(
        doc.value("scheduled"),
        Some(&Value::String("2026-11-23".into()))
    );
    assert_eq!(doc.value("status"), Some(&Value::String("float".into())));
    assert!(doc.raw().contains("2026-11-01"));
    assert!(doc.raw().contains("fresh"));
    assert!(doc.raw().contains("new project"));
    assert!(!doc.raw().contains("creation only"));
    assert_eq!(
        doc.body(),
        daylight_core::document::Document::parse(RAW)
            .unwrap()
            .body()
    );
    engine
        .undo(ID, info.revision, info.undo_id.unwrap())
        .unwrap();
    assert_eq!(engine.document(ID).unwrap().1.raw(), RAW);
    assert_eq!(memory.lock().unwrap().creates, 0);
}

#[test]
fn hot_repertoire_reuse_does_not_rescan_but_unknown_names_refresh_before_allocation() {
    let (engine, memory) = fixture();
    for index in 0..100 {
        let name = format!("Cold {index}.md");
        add(
            &memory,
            &name,
            &format!("uri:cold{index}"),
            &name,
            RAW.as_bytes(),
        );
    }
    engine.refresh().unwrap();
    let (lists, reads) = {
        let m = memory.lock().unwrap();
        (m.lists, m.reads)
    };
    let draft = TaskDraft {
        scheduled: Some(query().day),
        ..Default::default()
    };
    assert_eq!(
        engine
            .add_task("TASK", &draft, query().today, STAMP)
            .unwrap()
            .outcome,
        CaptureOutcome::Reused
    );
    assert_eq!(memory.lock().unwrap().lists, lists);
    assert_eq!(memory.lock().unwrap().reads - reads, 3);
    add(
        &memory,
        "External.md",
        "uri:external",
        "External.md",
        RAW.as_bytes(),
    );
    assert_eq!(
        engine
            .add_task("External", &draft, query().today, STAMP)
            .unwrap()
            .outcome,
        CaptureOutcome::Reused
    );
    assert_eq!(memory.lock().unwrap().lists, lists + 1);
    assert_eq!(memory.lock().unwrap().creates, 0);
}

#[test]
fn recurring_habit_note_or_requested_series_collisions_never_fork_or_reset() {
    for raw in [
        "---\ntags: [task]\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n",
        "---\ntags: [habit]\n---\n",
        "---\ntags: [note]\n---\n",
    ] {
        let (engine, memory) = fixture();
        memory
            .lock()
            .unwrap()
            .files
            .insert(URI.into(), raw.as_bytes().to_vec());
        assert!(matches!(
            engine.add_task("TASK", &TaskDraft::default(), query().today, STAMP),
            Err(EngineError::TitleConflict(_))
        ));
        assert!(matches!(
            engine.add_habit("task", &habit_draft(), query().today, STAMP),
            Err(EngineError::TitleConflict(_))
        ));
        assert_eq!(memory.lock().unwrap().creates, 0);
        assert_eq!(memory.lock().unwrap().writes, 0);
    }
    let (engine, memory) = fixture();
    let draft = TaskDraft {
        recurrence: Some(
            daylight_core::recurrence::Rule::parse("DTSTART:20261124;FREQ=DAILY").unwrap(),
        ),
        ..Default::default()
    };
    assert!(matches!(
        engine.add_task("Task", &draft, query().today, STAMP),
        Err(EngineError::TitleConflict(_))
    ));
    assert_eq!(memory.lock().unwrap().creates, 0);
}

#[test]
fn ambiguous_case_names_or_unreadable_matching_files_block_capture() {
    let (engine, memory) = fixture();
    add(&memory, "task.md", "uri:case", "task.md", RAW.as_bytes());
    assert!(matches!(
        engine.add_task("TASK", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::TitleConflict(_))
    ));
    assert_eq!(memory.lock().unwrap().creates, 0);
    let (engine, memory) = fixture();
    memory.lock().unwrap().unreadable.insert(URI.into());
    assert!(matches!(
        engine.add_task("Task", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::TitleConflict(_))
    ));
    assert_eq!(memory.lock().unwrap().creates, 0);
}

#[test]
fn capture_reuse_checks_source_again_and_does_not_fork_on_stale_save() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().change_during_backup = true;
    let draft = TaskDraft {
        scheduled: Some(query().today),
        ..Default::default()
    };
    let error = engine
        .add_task("Task", &draft, query().today, STAMP)
        .unwrap_err();
    assert!(matches!(
        error,
        EngineError::Commit(CommitError {
            kind: FailureKind::StaleSource,
            ..
        })
    ));
    assert_eq!(
        engine.document(ID).unwrap().0.state,
        DocumentState::NeedsReload
    );
    assert_eq!(memory.lock().unwrap().creates, 0);
    assert_eq!(memory.lock().unwrap().writes, 0);
    assert_eq!(
        memory.lock().unwrap().files[URI],
        RAW.replace("home", "work").as_bytes()
    );
}

#[test]
fn raced_new_name_is_not_suffixed_and_retry_reads_and_reuses_the_existing_file() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().create_race = true;
    assert!(matches!(
        engine.add_task("New", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::Commit(CommitError {
            kind: FailureKind::AlreadyExists,
            ..
        }))
    ));
    let result = engine
        .add_task("New", &TaskDraft::default(), query().today, STAMP)
        .unwrap();
    assert_eq!(result.outcome, CaptureOutcome::Reused);
    assert_eq!(result.document.unwrap().filename, "New.md");
    assert_eq!(memory.lock().unwrap().creates, 0);
    assert!(engine.snapshot(query()).unwrap().creation_issues.is_empty());
}

#[test]
fn actual_provider_identity_is_published_and_requested_title_alias_prevents_repeat_creation() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().provider_name = Some("Cleaned.md".into());
    memory.lock().unwrap().provider_logical_id = Some("logical-cleaned".into());
    let result = engine
        .add_task("Requested", &TaskDraft::default(), query().today, STAMP)
        .unwrap();
    let info = result.document.unwrap();
    assert_eq!(info.filename, "Cleaned.md");
    assert_eq!(info.logical_id, "logical-cleaned");
    assert_eq!(result.receipt.document_id, "content://provider/new/1");
    let repeated = engine
        .add_task("REQUESTED", &TaskDraft::default(), query().today, STAMP)
        .unwrap();
    assert_eq!(repeated.outcome, CaptureOutcome::Reused);
    assert_eq!(repeated.document.unwrap().logical_id, info.logical_id);
    assert_eq!(memory.lock().unwrap().creates, 1);
}

#[test]
fn verified_provider_collision_returns_committed_receipt_and_publication_warning() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().provider_logical_id = Some(ID.into());
    let result = engine
        .add_task("New", &TaskDraft::default(), query().today, STAMP)
        .unwrap();
    assert_eq!(result.outcome, CaptureOutcome::Created);
    assert_eq!(result.receipt.outcome, CommitOutcome::Created);
    assert!(result.document.is_none());
    assert!(result.publication_warning.is_some());
    let snapshot = engine.snapshot(query()).unwrap();
    assert!(snapshot.refresh_error.is_some());
    assert!(snapshot.publication_warning.is_some());
    assert_eq!(engine.document(ID).unwrap().1.raw(), RAW);
    assert_eq!(memory.lock().unwrap().files[URI], RAW.as_bytes());
    assert_eq!(
        engine
            .execute(ID, version(&engine), &log(), STAMP)
            .unwrap_err(),
        EngineError::RefreshRequired
    );
}

#[test]
fn partial_creation_is_retained_and_blocks_duplicate_retry_until_removed() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().fault = Fault::CreateWrite;
    let error = engine
        .add_task("New", &TaskDraft::default(), query().today, STAMP)
        .unwrap_err();
    let EngineError::Commit(error) = error else {
        panic!()
    };
    let created = error.context.created.unwrap();
    assert_eq!(memory.lock().unwrap().files[&created.id], b"partial");
    assert_eq!(engine.snapshot(query()).unwrap().creation_issues.len(), 1);
    memory.lock().unwrap().fault = Fault::None;
    assert!(matches!(
        engine.add_task("NEW", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::UnresolvedCreation(_))
    ));
    assert_eq!(memory.lock().unwrap().creates, 1);
    {
        let mut memory = memory.lock().unwrap();
        memory.files.remove(&created.id);
        memory
            .entries
            .retain(|entry| entry.storage_id != created.id);
    }
    let result = engine
        .add_task("New", &TaskDraft::default(), query().today, STAMP)
        .unwrap();
    assert_eq!(result.outcome, CaptureOutcome::Created);
    assert_eq!(memory.lock().unwrap().creates, 2);
    assert!(engine.snapshot(query()).unwrap().creation_issues.is_empty());
}

#[test]
fn provider_extensionless_object_is_not_mistaken_for_a_deleted_failed_create() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().provider_name = Some("Extensionless".into());
    memory.lock().unwrap().hide_extensionless = true;
    assert!(matches!(
        engine.add_task("New", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::Commit(CommitError {
            kind: FailureKind::InvalidIdentity,
            ..
        }))
    ));
    let report = engine.refresh().unwrap();
    assert_eq!(report.recovery_reads, 1);
    assert_eq!(engine.snapshot(query()).unwrap().creation_issues.len(), 1);
    assert!(matches!(
        engine.add_task("New", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::UnresolvedCreation(_))
    ));
    assert_eq!(memory.lock().unwrap().creates, 1);
    assert!(
        memory
            .lock()
            .unwrap()
            .files
            .contains_key("content://provider/new/1")
    );
}

#[test]
fn parseable_partial_creation_is_excluded_and_cannot_be_mutated_by_maintenance() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().fault = Fault::CreateValidPartial;
    memory.lock().unwrap().provider_name = Some("Cleaned.md".into());
    let draft = TaskDraft {
        recurrence: Some(
            daylight_core::recurrence::Rule::parse("DTSTART:20261101;FREQ=DAILY").unwrap(),
        ),
        body: "Keep this entire note\n".into(),
        ..Default::default()
    };
    assert!(matches!(
        engine.add_task("New", &draft, query().today, STAMP),
        Err(EngineError::Commit(_))
    ));
    memory.lock().unwrap().fault = Fault::None;
    let partial = memory.lock().unwrap().files["content://provider/new/1"].clone();
    let report = engine
        .maintain_today(parse_day("2026-11-25").unwrap(), STAMP)
        .unwrap();
    assert!(
        report
            .outcomes
            .iter()
            .any(|outcome| outcome.logical_id == "Cleaned.md"
                && matches!(outcome.result, Err(EngineError::ReloadRequired(_))))
    );
    let snapshot = engine.snapshot(query()).unwrap();
    assert!(
        !snapshot
            .day
            .rows()
            .any(|row| row.id.document_id == "Cleaned.md")
    );
    let info = engine.document("Cleaned.md").unwrap().0;
    assert_eq!(info.state, DocumentState::NeedsReload);
    assert!(matches!(
        engine.execute("Cleaned.md", info.revision, &log(), STAMP),
        Err(EngineError::ReloadRequired(_))
    ));
    assert!(matches!(
        engine.add_task("Cleaned", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::UnresolvedCreation(_))
    ));
    assert_eq!(
        memory.lock().unwrap().files["content://provider/new/1"],
        partial
    );
}

#[test]
fn failed_create_readback_can_reconcile_exact_intended_bytes_without_allocating_again() {
    let (engine, memory) = fixture();
    memory.lock().unwrap().fault = Fault::Readback;
    assert!(matches!(
        engine.add_task("New", &TaskDraft::default(), query().today, STAMP),
        Err(EngineError::Commit(_))
    ));
    memory.lock().unwrap().fault = Fault::None;
    let result = engine
        .add_task("new", &TaskDraft::default(), query().today, STAMP)
        .unwrap();
    assert_eq!(result.outcome, CaptureOutcome::Reused);
    assert_eq!(memory.lock().unwrap().creates, 1);
    assert!(engine.snapshot(query()).unwrap().creation_issues.is_empty());
}

#[test]
fn new_habit_is_created_through_verified_storage_and_existing_history_is_never_reset() {
    let (engine, memory) = fixture();
    let result = engine
        .add_habit("Water", &habit_draft(), query().today, STAMP)
        .unwrap();
    let info = result.document.unwrap();
    assert_eq!(info.logical_id, "Water.md");
    engine
        .execute(
            &info.logical_id,
            info.revision,
            &Command::SetHabitValue {
                date: query().day,
                value: 0.0,
            },
            STAMP,
        )
        .unwrap();
    assert!(matches!(
        engine.add_habit("WATER", &habit_draft(), query().today, STAMP),
        Err(EngineError::TitleConflict(_))
    ));
    assert!(
        engine.snapshot(query()).unwrap().habits.rows[0]
            .projection
            .completed
    );
    assert_eq!(memory.lock().unwrap().creates, 1);
}

#[test]
fn invalid_capture_and_maintenance_inputs_fail_before_storage_access() {
    let (engine, memory) = fixture();
    let draft = TaskDraft {
        start_time: Some("bad".into()),
        ..Default::default()
    };
    assert!(matches!(
        engine.add_task("New", &draft, query().today, STAMP),
        Err(EngineError::Command(_))
    ));
    assert!(matches!(
        engine.maintain_today(query().today, "bad timestamp"),
        Err(EngineError::Command(CommandError::InvalidTimestamp))
    ));
    let memory = memory.lock().unwrap();
    assert_eq!((memory.reads, memory.writes, memory.creates), (0, 0, 0));
}

#[test]
fn explicit_lifecycle_maintenance_is_idempotent_and_retains_yesterdays_pending_work() {
    let (engine, memory) = fixture();
    daily(
        &memory,
        "Daily.md",
        "uri:daily",
        "active_instances: ['2026-11-20']\n",
    );
    let report = engine.maintain_today(query().today, STAMP).unwrap();
    assert_eq!(report.skipped, 1);
    assert_eq!(report.outcomes.len(), 1);
    assert_eq!(
        report.outcomes[0].result.as_ref().unwrap().receipt.outcome,
        CommitOutcome::Replaced
    );
    let revision = engine.snapshot(query()).unwrap().revision;
    let report = engine.maintain_today(query().today, STAMP).unwrap();
    assert_eq!(
        report.outcomes[0].result.as_ref().unwrap().receipt.outcome,
        CommitOutcome::Unchanged
    );
    assert_eq!(engine.snapshot(query()).unwrap().revision, revision);
    assert_eq!(memory.lock().unwrap().backups.len(), 1);
    let tomorrow = parse_day("2026-11-25").unwrap();
    engine.maintain_today(tomorrow, STAMP).unwrap();
    let mut view = query();
    view.day = tomorrow;
    view.today = tomorrow;
    let snapshot = engine.snapshot(view).unwrap();
    let daily_past: Vec<_> = snapshot
        .day
        .past
        .iter()
        .filter(|row| row.id.document_id == "Daily.md")
        .collect();
    assert_eq!(daily_past.len(), 2);
    assert!(
        daily_past
            .iter()
            .any(|row| row.id.instance_date == Some(query().today))
    );
    assert_eq!(memory.lock().unwrap().writes, 2);
    assert!(
        !engine
            .document("Daily.md")
            .unwrap()
            .1
            .raw()
            .contains("2026-11-21")
    );
}

#[test]
fn maintenance_skips_nonopen_tasks_and_does_not_resurrect_resolved_or_override_targets() {
    let (engine, memory) = fixture();
    for (index, status) in ["done", "float", "closed", "mystery"].iter().enumerate() {
        add(&memory, &format!("Status{index}.md"), &format!("uri:status{index}"), &format!("Status{index}.md"), format!("---\ntags: [task]\nstatus: {status}\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n").as_bytes());
    }
    daily(
        &memory,
        "Complete.md",
        "uri:complete",
        "complete_instances: ['2026-11-24']\n",
    );
    daily(
        &memory,
        "Skipped.md",
        "uri:skipped",
        "skipped_instances: ['2026-11-24']\n",
    );
    daily(
        &memory,
        "Moved.md",
        "uri:moved",
        "rescheduled_instances: {'2026-11-23': '2026-11-24'}\n",
    );
    let report = engine.maintain_today(query().today, STAMP).unwrap();
    assert_eq!(report.skipped, 5);
    assert_eq!(report.outcomes.len(), 3);
    assert!(report.outcomes.iter().all(
        |outcome| outcome.result.as_ref().unwrap().receipt.outcome == CommitOutcome::Unchanged
    ));
    assert_eq!(memory.lock().unwrap().writes, 0);
}

#[test]
fn maintenance_reports_partial_success_and_retries_failures_without_rewriting_successes() {
    let (engine, memory) = fixture();
    daily(&memory, "A.md", "uri:a", "");
    daily(&memory, "B.md", "uri:b", "");
    daily(&memory, "BadRule.md", "uri:bad", "");
    memory.lock().unwrap().files.insert(
        "uri:bad".into(),
        b"---\ntags: [task]\nrecurrence: unsupported\n---\n".to_vec(),
    );
    memory.lock().unwrap().backup_failure_id = Some("uri:a".into());
    let report = engine.maintain_today(query().today, STAMP).unwrap();
    assert!(
        report
            .outcomes
            .iter()
            .find(|outcome| outcome.logical_id == "A.md")
            .unwrap()
            .result
            .is_err()
    );
    assert!(
        report
            .outcomes
            .iter()
            .find(|outcome| outcome.logical_id == "BadRule.md")
            .unwrap()
            .result
            .is_err()
    );
    assert_eq!(
        report
            .outcomes
            .iter()
            .find(|outcome| outcome.logical_id == "B.md")
            .unwrap()
            .result
            .as_ref()
            .unwrap()
            .receipt
            .outcome,
        CommitOutcome::Replaced
    );
    assert_eq!(memory.lock().unwrap().writes, 1);
    memory.lock().unwrap().backup_failure_id = None;
    let report = engine.maintain_today(query().today, STAMP).unwrap();
    assert_eq!(
        report
            .outcomes
            .iter()
            .find(|outcome| outcome.logical_id == "B.md")
            .unwrap()
            .result
            .as_ref()
            .unwrap()
            .receipt
            .outcome,
        CommitOutcome::Unchanged
    );
    assert_eq!(memory.lock().unwrap().writes, 2);
}

#[test]
fn maintenance_preserves_undo_on_noop_and_clears_it_when_source_bytes_change() {
    let (engine, memory) = fixture();
    daily(
        &memory,
        "Daily.md",
        "uri:daily",
        "active_instances: ['2026-11-24']\n",
    );
    engine.refresh().unwrap();
    let info = engine.document("Daily.md").unwrap().0;
    let operation = engine
        .execute("Daily.md", info.revision, &log(), STAMP)
        .unwrap();
    let token = operation.document.undo_id.unwrap();
    engine.maintain_today(query().today, STAMP).unwrap();
    assert_eq!(engine.document("Daily.md").unwrap().0.undo_id, Some(token));
    engine
        .maintain_today(parse_day("2026-11-25").unwrap(), STAMP)
        .unwrap();
    let info = engine.document("Daily.md").unwrap().0;
    assert_eq!(info.undo_id, None);
    assert_eq!(
        engine.undo("Daily.md", info.revision, token).unwrap_err(),
        EngineError::UnknownUndo
    );
}

#[test]
fn concurrent_capture_refreshes_and_reuses_instead_of_allocating_two_files() {
    let (engine, memory) = fixture();
    let barrier = Arc::new(Barrier::new(3));
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let engine = engine.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                engine
                    .add_task("New", &TaskDraft::default(), query().today, STAMP)
                    .unwrap()
                    .outcome
            })
        })
        .collect();
    barrier.wait();
    let outcomes: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == CaptureOutcome::Created)
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == CaptureOutcome::Reused)
            .count(),
        1
    );
    assert_eq!(memory.lock().unwrap().creates, 1);
}

#[test]
fn child_link_commit_failure_during_rename_keeps_old_and_new_parent_available() {
    let (engine, memory) = fixture();
    let child = "---\ntags: [task]\nparentId: Task.md\n---\nChild notes\n";
    add(
        &memory,
        "A child.md",
        "uri:a",
        "A child.md",
        child.as_bytes(),
    );
    add(
        &memory,
        "Z child.md",
        "uri:z",
        "Z child.md",
        child.as_bytes(),
    );
    engine.refresh().unwrap();
    memory.lock().unwrap().backup_failure_id = Some("uri:z".into());
    assert!(matches!(
        engine.rename(ID, version(&engine), "Renamed"),
        Err(EngineError::Commit(_))
    ));
    let (_, old) = engine.document(ID).unwrap();
    let (_, new) = engine.document("Renamed.md").unwrap();
    assert_eq!(old.raw(), RAW);
    assert_eq!(new.raw(), RAW);
    assert_eq!(
        engine
            .document("A child.md")
            .unwrap()
            .1
            .value("parentId")
            .unwrap()
            .as_str(),
        Some("Renamed.md")
    );
    assert_eq!(
        engine
            .document("Z child.md")
            .unwrap()
            .1
            .value("parentId")
            .unwrap()
            .as_str(),
        Some(ID)
    );
}
