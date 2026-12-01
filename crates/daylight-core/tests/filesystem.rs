#![cfg(feature = "filesystem")]
use daylight_core::commands::{Command, prepare};
use daylight_core::creation::{self, TaskDraft};
use daylight_core::document::Document;
use daylight_core::habits::parse_day;
use daylight_core::storage::filesystem::FilesystemStorage;
use daylight_core::storage::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const STAMP: &str = "2026-11-24T12:00:00-05:00";

struct TempVault(PathBuf);
impl TempVault {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "daylight-core-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        }
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn original() -> Document {
    Document::parse(include_str!("fixtures/preserved.md").replace('\n', "\r\n")).unwrap()
}

#[test]
fn real_filesystem_commit_recovery_and_undo_preserve_exact_bytes() {
    let vault = TempVault::new();
    let mut storage = FilesystemStorage::open(vault.path()).unwrap();
    let original = original();
    fs::write(vault.path().join("Task.md"), original.raw()).unwrap();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: parse_day("2026-11-24").unwrap(),
        },
        STAMP,
    )
    .unwrap();
    let receipt = commit_update(&mut storage, "Task.md", &original, &prepared.document).unwrap();
    assert_eq!(receipt.replacement_mode, ReplacementMode::AtomicRename);
    assert_eq!(
        fs::read(vault.path().join("Task.md")).unwrap(),
        prepared.document.raw().as_bytes()
    );
    assert_eq!(
        storage
            .read_backup(receipt.recovery.as_ref().unwrap())
            .unwrap(),
        original.raw().as_bytes()
    );
    let restored = prepared.undo.unwrap().apply(&receipt.document).unwrap();
    let undo = commit_update(&mut storage, "Task.md", &receipt.document, &restored).unwrap();
    assert_eq!(undo.document.raw(), original.raw());
    assert_eq!(
        storage.read("Task.md").unwrap().unwrap(),
        original.raw().as_bytes()
    );
    assert_eq!(
        fs::read_dir(vault.path().join(".daylight-recovery"))
            .unwrap()
            .count(),
        2
    );
    assert!(fs::read_dir(vault.path()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("daylight-stage")
    }));
}

#[test]
fn native_creation_is_exclusive_and_its_result_is_reparsed_by_the_shared_core() {
    let vault = TempVault::new();
    let mut storage = FilesystemStorage::open(vault.path()).unwrap();
    let candidate = creation::task(
        "Read 12 🐘",
        &TaskDraft::default(),
        parse_day("2026-11-24").unwrap(),
        STAMP,
    )
    .unwrap();
    let receipt = commit_create(&mut storage, &candidate).unwrap();
    let bytes = fs::read(vault.path().join(&candidate.filename)).unwrap();
    assert_eq!(
        Document::parse(String::from_utf8(bytes.clone()).unwrap()).unwrap(),
        receipt.document
    );
    assert_eq!(
        commit_create(&mut storage, &candidate).unwrap_err().kind,
        FailureKind::AlreadyExists
    );
    assert_eq!(
        fs::read(vault.path().join(&candidate.filename)).unwrap(),
        bytes
    );
}

#[test]
fn stale_and_deleted_native_files_are_not_replaced_or_recreated() {
    let vault = TempVault::new();
    let mut storage = FilesystemStorage::open(vault.path()).unwrap();
    let original = original();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: parse_day("2026-11-24").unwrap(),
        },
        STAMP,
    )
    .unwrap();
    let path = vault.path().join("Task.md");
    fs::write(&path, "external version").unwrap();
    assert_eq!(
        commit_update(&mut storage, "Task.md", &original, &prepared.document)
            .unwrap_err()
            .kind,
        FailureKind::StaleSource
    );
    assert_eq!(fs::read(&path).unwrap(), b"external version");
    fs::remove_file(&path).unwrap();
    assert_eq!(
        commit_update(&mut storage, "Task.md", &original, &prepared.document)
            .unwrap_err()
            .kind,
        FailureKind::StaleSource
    );
    assert!(!path.exists());
    assert!(!vault.path().join(".daylight-recovery").exists());
}

#[test]
fn native_adapter_refuses_path_escape_and_missing_root() {
    let vault = TempVault::new();
    let mut storage = FilesystemStorage::open(vault.path()).unwrap();
    for id in [
        "../Outside.md",
        "/tmp/Outside.md",
        "nested/Task.md",
        "bad\\Task.md",
    ] {
        assert!(matches!(
            storage.read(id),
            Err(BackendError::InvalidIdentity(_))
        ));
    }
    assert!(FilesystemStorage::open(vault.path().join("missing")).is_err());
    assert!(!vault.path().join("missing").exists());
    assert!(
        storage
            .read_backup(&RecoveryCopy {
                location: "/tmp/Outside.md".into()
            })
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn replacement_preserves_original_permissions_and_backups_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let vault = TempVault::new();
    let mut storage = FilesystemStorage::open(vault.path()).unwrap();
    let original = original();
    let path = vault.path().join("Task.md");
    fs::write(&path, original.raw()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: parse_day("2026-11-24").unwrap(),
        },
        STAMP,
    )
    .unwrap();
    let receipt = commit_update(&mut storage, "Task.md", &original, &prepared.document).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(
        fs::metadata(receipt.recovery.unwrap().location)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[cfg(unix)]
#[test]
fn symlink_documents_and_recovery_directories_are_not_followed() {
    use std::os::unix::fs::symlink;
    let vault = TempVault::new();
    let outside = TempVault::new();
    let mut storage = FilesystemStorage::open(vault.path()).unwrap();
    let external = outside.path().join("Outside.md");
    fs::write(&external, "external").unwrap();
    symlink(&external, vault.path().join("Linked.md")).unwrap();
    assert!(matches!(
        storage.read("Linked.md"),
        Err(BackendError::InvalidIdentity(_))
    ));
    symlink(outside.path(), vault.path().join(".daylight-recovery")).unwrap();
    let original = original();
    fs::write(vault.path().join("Task.md"), original.raw()).unwrap();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: parse_day("2026-11-24").unwrap(),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        commit_update(&mut storage, "Task.md", &original, &prepared.document)
            .unwrap_err()
            .phase,
        Phase::Backup
    );
    assert_eq!(fs::read(&external).unwrap(), b"external");
    assert_eq!(
        storage.read("Task.md").unwrap().unwrap(),
        original.raw().as_bytes()
    );
}

#[test]
fn engine_native_load_log_undo_and_external_refresh_round_trip() {
    use daylight_core::engine::{DocumentState, Engine, ViewQuery};
    use daylight_core::habits::RangePreset;

    let vault = TempVault::new();
    let original = original();
    let path = vault.path().join("Task.md");
    fs::write(&path, original.raw()).unwrap();
    fs::write(vault.path().join("ignored.txt"), "not a task").unwrap();
    fs::create_dir(vault.path().join(".daylight-recovery")).unwrap();
    let engine = Engine::new(FilesystemStorage::open(vault.path()).unwrap());
    let query = ViewQuery {
        day: parse_day("2026-11-24").unwrap(),
        today: parse_day("2026-11-24").unwrap(),
        habit_range: RangePreset::Week,
    };
    assert_eq!(engine.refresh().unwrap().listed, 1);
    assert_eq!(
        fs::read_dir(vault.path().join(".daylight-recovery"))
            .unwrap()
            .count(),
        0
    );
    let before = engine.snapshot(query).unwrap();
    let result = engine
        .execute(
            "Task.md",
            before.documents[0].revision,
            &Command::AppendTime {
                date: query.day,
                minutes: 10,
                note: Some("engine smoke".into()),
            },
            STAMP,
        )
        .unwrap();
    assert_eq!(engine.snapshot(query).unwrap().day.total_minutes, 10);
    assert_eq!(
        fs::read(&path).unwrap(),
        result.receipt.document.raw().as_bytes()
    );
    let undone = engine
        .undo(
            "Task.md",
            result.document.revision,
            result.document.undo_id.unwrap(),
        )
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), original.raw().as_bytes());
    assert_eq!(undone.document.state, DocumentState::Ready);
    assert_eq!(engine.refresh().unwrap().reused, 1);
    fs::write(&path, original.raw().replace("home", "work")).unwrap();
    assert_eq!(engine.refresh().unwrap().parsed, 1);
    let refreshed = engine.snapshot(query).unwrap();
    assert!(refreshed.documents[0].revision > undone.document.revision);
    assert!(
        refreshed
            .day
            .rows()
            .next()
            .unwrap()
            .tags
            .contains(&"work".into())
    );
    assert_eq!(refreshed.day.total_minutes, 0);
    fs::rename(&path, vault.path().join("Renamed.md")).unwrap();
    engine.refresh().unwrap();
    assert_eq!(
        engine.snapshot(query).unwrap().documents[0].logical_id,
        "Renamed.md"
    );
    assert!(engine.document("Task.md").is_err());
    fs::remove_file(vault.path().join("Renamed.md")).unwrap();
    engine.refresh().unwrap();
    assert!(engine.snapshot(query).unwrap().documents.is_empty());
}

#[test]
fn engine_native_capture_maintenance_and_restart_do_not_fork_or_backfill() {
    use daylight_core::creation::HabitDraft;
    use daylight_core::engine::{CaptureOutcome, Engine, ViewQuery};
    use daylight_core::habits::{HabitKind, RangePreset};
    use daylight_core::recurrence::Rule;

    let vault = TempVault::new();
    fs::write(vault.path().join("Task.md"), original().raw()).unwrap();
    let engine = Engine::new(FilesystemStorage::open(vault.path()).unwrap());
    let today = parse_day("2026-11-24").unwrap();
    let draft = TaskDraft {
        scheduled: Some(today),
        ..Default::default()
    };
    assert_eq!(
        engine
            .add_task("TASK", &draft, today, STAMP)
            .unwrap()
            .outcome,
        CaptureOutcome::Reused
    );
    assert!(!vault.path().join("TASK.md").exists());
    let recurring = TaskDraft {
        recurrence: Some(Rule::parse("DTSTART:20261101;FREQ=DAILY").unwrap()),
        body: "Keep 🐘 notes\n".into(),
        ..Default::default()
    };
    let created = engine
        .add_task("Plan 12", &recurring, today, STAMP)
        .unwrap();
    assert_eq!(created.document.unwrap().logical_id, "Plan 12.md");
    engine
        .add_habit(
            "Water",
            &HabitDraft {
                kind: HabitKind::Limit { goal: 5.0 },
                starts_on: today,
                unit: Some("cups".into()),
                target_days_per_week: None,
                body: String::new(),
            },
            today,
            STAMP,
        )
        .unwrap();
    drop(engine);
    let engine = Engine::new(FilesystemStorage::open(vault.path()).unwrap());
    let tomorrow = parse_day("2026-11-25").unwrap();
    let report = engine.maintain_today(tomorrow, STAMP).unwrap();
    assert!(report.load_issues.is_empty());
    assert_eq!(report.outcomes.len(), 2);
    assert!(
        report
            .outcomes
            .iter()
            .all(|outcome| outcome.result.as_ref().unwrap().receipt.outcome
                == CommitOutcome::Replaced)
    );
    let backups = fs::read_dir(vault.path().join(".daylight-recovery"))
        .unwrap()
        .count();
    let report = engine.maintain_today(tomorrow, STAMP).unwrap();
    assert!(report.outcomes.iter().all(
        |outcome| outcome.result.as_ref().unwrap().receipt.outcome == CommitOutcome::Unchanged
    ));
    assert_eq!(
        fs::read_dir(vault.path().join(".daylight-recovery"))
            .unwrap()
            .count(),
        backups
    );
    let snapshot = engine
        .snapshot(ViewQuery {
            day: tomorrow,
            today: tomorrow,
            habit_range: RangePreset::Week,
        })
        .unwrap();
    assert_eq!(snapshot.documents.len(), 3);
    assert!(
        snapshot
            .day
            .past
            .iter()
            .any(|row| row.id.document_id == "Plan 12.md" && row.id.instance_date == Some(today))
    );
    assert!(snapshot.day.now.iter().any(|row| row.id.document_id == "Plan 12.md" && row.id.instance_date == Some(tomorrow)));
    let document = engine.document("Plan 12.md").unwrap().1;
    assert_eq!(document.body(), "Keep 🐘 notes\n");
    assert!(!document.raw().contains("2026-11-23"));
    assert_eq!(
        engine
            .add_task("task", &draft, tomorrow, STAMP)
            .unwrap()
            .outcome,
        CaptureOutcome::Reused
    );
    assert_eq!(
        fs::read_dir(vault.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "md"))
            .count(),
        3
    );
}
