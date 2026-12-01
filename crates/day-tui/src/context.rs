//! Saving a day's entry in `<data dir>/context.md`, the same way the Tauri
//! `context_call` does: exact-byte fresh commit with a verified backup, and one
//! re-apply on the newer text if Syncthing changed the file meanwhile.
use chrono::NaiveDate;
use daylight_core::storage::{self, DocumentStorage, FailureKind, filesystem::FilesystemStorage};

const ID: &str = "context.md";

fn read(store: &mut FilesystemStorage) -> Result<Option<String>, String> {
    match store.read(ID).map_err(|error| error.to_string())? {
        None => Ok(None),
        Some(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "context.md is not UTF-8 text".to_owned()),
    }
}

/// Set (or, when `entry` is empty, remove) one day's section.
pub fn save(data_dir: &str, day: NaiveDate, today: NaiveDate, entry: &str) -> Result<(), String> {
    save_with(data_dir, day, today, entry, &mut |_| {})
}

/// `between_read_and_commit(attempt)` runs after each read and before its commit;
/// tests use it to change the file under us and exercise the stale path.
pub fn save_with(
    data_dir: &str,
    day: NaiveDate,
    today: NaiveDate,
    entry: &str,
    between_read_and_commit: &mut dyn FnMut(u32),
) -> Result<(), String> {
    let mut store = FilesystemStorage::open(data_dir).map_err(|error| error.to_string())?;
    let mut attempts = 0;
    let mut attempt = || -> Result<(), String> {
        let current = read(&mut store)?;
        let next =
            daylight_core::context::set_entry(current.as_deref().unwrap_or(""), day, entry, today);
        between_read_and_commit(attempts);
        attempts += 1;
        storage::commit_text(
            &mut store,
            ID,
            current.as_deref().map(str::as_bytes),
            next.as_bytes(),
        )
        .map_err(|error| {
            if error.kind == FailureKind::StaleSource {
                "STALE".to_owned()
            } else {
                error.to_string()
            }
        })
    };
    match attempt() {
        Err(message) if message == "STALE" => attempt().map_err(|m| {
            if m == "STALE" {
                "context.md changed while saving; try again".to_owned()
            } else {
                m
            }
        }),
        other => other,
    }
}
