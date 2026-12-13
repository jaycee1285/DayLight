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

#[test]
fn subtasks_are_independent_files_and_parent_edits_refuse_missing_or_cyclic_links() {
    use daylight_core::commands::{Change, TaskEdit};
    use daylight_core::creation::TaskDraft;
    let vault = TempVault::new();
    vault.write("Parent.md", ONE_OFF);
    let engine = open(&vault);
    let draft = TaskDraft {
        parent_id: Some("Parent.md".into()),
        floating: true,
        body: "Child notes\n".into(),
        ..Default::default()
    };
    engine
        .add_task("Child", &draft, query().today, STAMP)
        .unwrap();
    let raw = vault.read("Child.md").unwrap();
    assert!(raw.contains("parentId: Parent.md"), "{raw}");
    assert!(raw.ends_with("Child notes\n"));
    let snapshot = engine.snapshot(query()).unwrap();
    let child = snapshot
        .day
        .rows()
        .find(|row| row.title == "Child")
        .unwrap();
    assert_eq!(child.parent_id.as_deref(), Some("Parent.md"));
    assert!(child.floating);
    assert_eq!(child.group, DateGroup::Upcoming);
    for (child, parent) in [
        ("Child.md", "Missing.md"),
        ("Child.md", "Child.md"),
        ("Parent.md", "Child.md"),
    ] {
        let result = engine.execute(
            child,
            revision(&engine, child),
            &Command::Edit(TaskEdit {
                parent_id: Change::Set(parent.into()),
                ..Default::default()
            }),
            STAMP,
        );
        assert!(result.is_err(), "{child} -> {parent}");
    }
    assert_eq!(vault.read("Child.md").unwrap(), raw);
    assert_eq!(vault.read("Parent.md").unwrap(), ONE_OFF);
    engine
        .execute(
            "Child.md",
            revision(&engine, "Child.md"),
            &Command::Edit(TaskEdit {
                parent_id: Change::Clear,
                ..Default::default()
            }),
            STAMP,
        )
        .unwrap();
    assert!(!vault.read("Child.md").unwrap().contains("parentId:"));
}

#[test]
fn capturing_an_existing_title_cannot_silently_reparent_it() {
    use daylight_core::creation::TaskDraft;
    let vault = TempVault::new();
    for name in ["Parent.md", "Other.md", "Existing.md"] {
        vault.write(name, ONE_OFF);
    }
    let engine = open(&vault);
    let draft = TaskDraft {
        parent_id: Some("Parent.md".into()),
        ..Default::default()
    };
    assert!(matches!(
        engine.add_task("Existing", &draft, query().today, STAMP),
        Err(EngineError::TitleConflict(_))
    ));
    engine
        .add_task("Child", &draft, query().today, STAMP)
        .unwrap();
    let raw = vault.read("Child.md").unwrap();
    assert!(
        engine
            .add_task("Child", &draft, query().today, STAMP)
            .is_ok()
    );
    let other = TaskDraft {
        parent_id: Some("Other.md".into()),
        ..Default::default()
    };
    assert!(matches!(
        engine.add_task("Child", &other, query().today, STAMP),
        Err(EngineError::TitleConflict(_))
    ));
    assert_eq!(vault.read("Child.md").unwrap(), raw);
}

#[test]
fn parent_rename_retargets_child_links_and_survives_restart() {
    let vault = TempVault::new();
    vault.write("Parent.md", ONE_OFF);
    vault.write(
        "Child.md",
        &ONE_OFF.replace("tags: [task]", "tags: [task]\nparentId: md-0d27e6c5"),
    );
    let engine = open(&vault);
    let before = vault.read("Child.md").unwrap();
    engine
        .rename(
            "Parent.md",
            revision(&engine, "Parent.md"),
            "Renamed parent",
        )
        .unwrap();
    assert!(vault.read("Parent.md").is_none());
    assert_eq!(
        vault.read("Child.md").unwrap(),
        before.replace("parentId: md-0d27e6c5", "parentId: Renamed parent.md")
    );
    let restarted = open(&vault);
    let snapshot = restarted.snapshot(query()).unwrap();
    assert_eq!(
        snapshot
            .day
            .rows()
            .find(|row| row.title == "Child")
            .unwrap()
            .parent_id
            .as_deref(),
        Some("Renamed parent.md")
    );
}

#[test]
fn parent_rename_refreshes_children_and_preserves_their_external_edits() {
    let vault = TempVault::new();
    vault.write("Parent.md", ONE_OFF);
    for name in ["A child.md", "Z child.md"] {
        vault.write(
            name,
            &ONE_OFF.replace("tags: [task]", "tags: [task]\nparentId: Parent.md"),
        );
    }
    let engine = open(&vault);
    let external = vault
        .read("Z child.md")
        .unwrap()
        .replace("Body stays", "Edited elsewhere");
    vault.write("Z child.md", &external);
    engine
        .rename("Parent.md", revision(&engine, "Parent.md"), "Renamed")
        .unwrap();
    assert!(vault.read("Parent.md").is_none());
    assert_eq!(vault.read("Renamed.md").unwrap(), ONE_OFF);
    assert!(
        vault
            .read("A child.md")
            .unwrap()
            .contains("parentId: Renamed.md")
    );
    assert_eq!(
        vault.read("Z child.md").unwrap(),
        external.replace("parentId: Parent.md", "parentId: Renamed.md")
    );
}

#[test]
fn float_keeps_dates_as_metadata_until_explicitly_moved_even_to_the_past() {
    let vault = TempVault::new();
    vault.write(
        "Float.md",
        &ONE_OFF.replace("status: open", "status: float"),
    );
    let engine = open(&vault);
    let days = engine
        .calendar(query().day, query().day, query().today)
        .unwrap();
    assert!(days.iter().all(|day| day.entries.is_empty()));
    let past = parse_day("2026-11-27").unwrap();
    engine
        .execute(
            "Float.md",
            revision(&engine, "Float.md"),
            &Command::Move {
                instance_date: None,
                target: past,
            },
            STAMP,
        )
        .unwrap();
    let snapshot = engine.snapshot(query()).unwrap();
    let row = snapshot
        .day
        .rows()
        .find(|row| row.title == "Float")
        .unwrap();
    assert!(!row.floating);
    assert_eq!(row.group, DateGroup::Past);
    assert_eq!(row.effective_date, Some(past));
}
