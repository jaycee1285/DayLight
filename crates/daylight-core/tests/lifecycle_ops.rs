#![cfg(feature = "filesystem")]
//! Delete, rename, raw editor saves, durable uncomplete and cancelled grouping
//! (option B, 2026-11-28) on real temporary files.
use daylight_core::commands::Command;
use daylight_core::day::DateGroup;
use daylight_core::engine::{Engine, EngineError, ViewQuery};
use daylight_core::habits::{RangePreset, parse_day};
use daylight_core::storage::filesystem::FilesystemStorage;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const STAMP: &str = "2026-11-28T09:00:00-05:00";
const DAY: &str = "2026-11-28";

struct TempVault(PathBuf);
impl TempVault {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "daylight-lifecycle-{}-{}",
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
    fn write(&self, name: &str, raw: &str) {
        fs::write(self.0.join(name), raw).unwrap();
    }
    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.0.join(name)).ok()
    }
}
impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn query() -> ViewQuery {
    let day = parse_day(DAY).unwrap();
    ViewQuery {
        day,
        today: day,
        habit_range: RangePreset::Week,
    }
}

fn open(vault: &TempVault) -> Engine<FilesystemStorage> {
    let engine = Engine::new(FilesystemStorage::open(vault.path()).unwrap());
    engine.refresh().unwrap();
    engine
}

fn revision(engine: &Engine<FilesystemStorage>, id: &str) -> u64 {
    engine.document(id).unwrap().0.revision
}

const ONE_OFF: &str = "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-28\nplugin_field: keep me # comment\n---\nBody stays\n";

#[test]
fn delete_removes_file_and_refuses_stale_source() {
    let vault = TempVault::new();
    vault.write("Gone.md", ONE_OFF);
    vault.write("Edited.md", ONE_OFF);
    let engine = open(&vault);

    engine
        .delete("Gone.md", revision(&engine, "Gone.md"))
        .unwrap();
    assert_eq!(vault.read("Gone.md"), None);
    assert!(engine.document("Gone.md").is_err());

    // Another device edits the file after load: delete must refuse.
    let stale = revision(&engine, "Edited.md");
    vault.write("Edited.md", &ONE_OFF.replace("Body stays", "Newer body"));
    assert!(matches!(
        engine.delete("Edited.md", stale),
        Err(EngineError::Commit(_))
    ));
    assert!(vault.read("Edited.md").unwrap().contains("Newer body"));
}

#[test]
fn rename_keeps_exact_bytes_and_rejects_taken_titles() {
    let vault = TempVault::new();
    vault.write("Old name.md", ONE_OFF);
    vault.write("Taken.md", ONE_OFF);
    let engine = open(&vault);

    let renamed = engine
        .rename("Old name.md", revision(&engine, "Old name.md"), "New name")
        .unwrap();
    assert_eq!(renamed.document.unwrap().filename, "New name.md");
    assert_eq!(vault.read("Old name.md"), None);
    assert_eq!(vault.read("New name.md").unwrap(), ONE_OFF);

    assert!(matches!(
        engine.rename("New name.md", revision(&engine, "New name.md"), "taken"),
        Err(EngineError::TitleConflict(_))
    ));
    assert_eq!(vault.read("New name.md").unwrap(), ONE_OFF);

    // Case-only rename is allowed and still leaves exactly one file.
    engine
        .rename("New name.md", revision(&engine, "New name.md"), "new Name")
        .unwrap();
    assert_eq!(vault.read("new Name.md").unwrap(), ONE_OFF);
    assert_eq!(vault.read("New name.md"), None);
}

#[test]
fn replace_raw_writes_user_bytes_and_refuses_unparseable_edits() {
    let vault = TempVault::new();
    vault.write("Note.md", ONE_OFF);
    let engine = open(&vault);
    let edited = ONE_OFF.replace("Body stays", "Typed in the editor\n\n- list");
    engine
        .replace_raw("Note.md", revision(&engine, "Note.md"), &edited)
        .unwrap();
    assert_eq!(vault.read("Note.md").unwrap(), edited);

    let broken = "---\ntags: [task\n---\n";
    assert!(
        engine
            .replace_raw("Note.md", revision(&engine, "Note.md"), broken)
            .is_err()
    );
    assert_eq!(vault.read("Note.md").unwrap(), edited);
}

#[test]
fn uncomplete_survives_restart_and_reopens_only_that_occurrence() {
    let vault = TempVault::new();
    vault.write("Once.md", ONE_OFF);
    vault.write(
        "Daily.md",
        "---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261101;FREQ=DAILY\ncomplete_instances: [2026-11-27, 2026-11-28]\nactive_instances: []\n---\n",
    );
    let day = parse_day(DAY).unwrap();
    {
        let engine = open(&vault);
        engine
            .execute(
                "Once.md",
                revision(&engine, "Once.md"),
                &Command::Complete { date: day },
                STAMP,
            )
            .unwrap();
    }
    // New engine = app restart: no session undo exists, uncomplete still works.
    let engine = open(&vault);
    engine
        .execute(
            "Once.md",
            revision(&engine, "Once.md"),
            &Command::Uncomplete { date: day },
            STAMP,
        )
        .unwrap();
    engine
        .execute(
            "Daily.md",
            revision(&engine, "Daily.md"),
            &Command::Uncomplete { date: day },
            STAMP,
        )
        .unwrap();

    let once = vault.read("Once.md").unwrap();
    assert!(once.contains("scheduled: 2026-11-28"), "{once}");
    assert!(once.contains("plugin_field: keep me # comment"), "{once}");
    assert!(once.ends_with("Body stays\n"));
    let daily = vault.read("Daily.md").unwrap();
    assert!(daily.contains("2026-11-27"), "other history kept: {daily}");
    let snapshot = engine.snapshot(query()).unwrap();
    let open_titles: Vec<_> = snapshot
        .day
        .now
        .iter()
        .map(|row| row.title.as_str())
        .collect();
    assert!(
        open_titles.contains(&"Once") && open_titles.contains(&"Daily"),
        "{open_titles:?}"
    );
}

#[test]
fn cancelled_is_wrapped_and_not_materialized() {
    let vault = TempVault::new();
    let raw =
        "---\ntags: [task]\nstatus: cancelled\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n";
    vault.write("Dropped.md", raw);
    let engine = open(&vault);
    let snapshot = engine.snapshot(query()).unwrap();
    let row = snapshot
        .day
        .rows()
        .find(|row| row.title == "Dropped")
        .unwrap();
    assert_eq!(row.group, DateGroup::Wrapped);
    engine
        .maintain_today(parse_day(DAY).unwrap(), STAMP)
        .unwrap();
    assert_eq!(vault.read("Dropped.md").unwrap(), raw);
}
