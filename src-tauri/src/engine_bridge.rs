//! Tauri transport for the shared engine (option B, 2026-11-28).
//!
//! The frontend sends protocol-1 JSON requests (`crates/daylight-protocol`); this
//! module only owns the engine's lifetime. Every task/habit write goes through
//! here: targeted patches, freshness checks, verified readback. No domain rules
//! live in this file or in TypeScript.
use daylight_core::engine::Engine;
use daylight_core::storage::filesystem::FilesystemStorage;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

type SharedEngine = Arc<Engine<FilesystemStorage>>;

#[derive(Clone, Default)]
pub struct CoreState(Arc<Mutex<Option<(PathBuf, SharedEngine)>>>);

/// One engine per tasks folder. Switching folders (Settings) opens a new one and
/// drops the old one with its session undo.
fn engine_for(state: &CoreState, tasks_dir: &str) -> Result<SharedEngine, String> {
    let dir = PathBuf::from(tasks_dir);
    let mut slot = state.0.lock().map_err(|_| "Engine registry poisoned")?;
    if let Some((open_dir, engine)) = slot.as_ref() {
        if *open_dir == dir {
            return Ok(engine.clone());
        }
    }
    let storage = FilesystemStorage::open(&dir).map_err(|error| error.to_string())?;
    // Recovery copies sync with the vault; keep a week, like Syncthing's versions.
    if let Err(error) = storage.prune_recovery(std::time::Duration::from_secs(7 * 24 * 3600)) {
        eprintln!("[engine] recovery pruning failed: {error}");
    }
    let engine = Arc::new(Engine::new(storage));
    engine.refresh().map_err(|error| error.to_string())?;
    *slot = Some((dir, engine.clone()));
    Ok(engine)
}

/// `context.md` at the data root (CRATE-TASKBOARD C12). `op`: `get` returns the
/// day's entry, `set` changes only that day's section (empty removes it),
/// `dates` lists days with entries. Writes are exact-byte fresh with a verified
/// backup; if Syncthing changed the file meanwhile, the one-section edit is
/// re-applied once on the newer text.
#[tauri::command]
pub async fn context_call(
    data_dir: String,
    op: String,
    date: String,
    today: String,
    entry: Option<String>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        context_call_sync(data_dir, op, date, today, entry)
    })
    .await
    .map_err(|error| format!("Context worker failed: {error}"))?
}

fn context_call_sync(
    data_dir: String,
    op: String,
    date: String,
    today: String,
    entry: Option<String>,
) -> Result<serde_json::Value, String> {
    use daylight_core::{context, habits::parse_day, storage};
    use daylight_core::storage::DocumentStorage;
    const ID: &str = "context.md";
    let day = parse_day(&date).map_err(|error| error.to_string())?;
    let today = parse_day(&today).map_err(|error| error.to_string())?;
    let mut store = FilesystemStorage::open(&data_dir).map_err(|error| error.to_string())?;
    let read = |store: &mut FilesystemStorage| -> Result<Option<String>, String> {
        match store.read(ID).map_err(|error| error.to_string())? {
            None => Ok(None),
            Some(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "context.md is not UTF-8 text".to_string()),
        }
    };
    match op.as_str() {
        "get" => {
            let raw = read(&mut store)?.unwrap_or_default();
            Ok(serde_json::json!({ "entry": context::read_entry(&raw, day, today) }))
        }
        "dates" => {
            let raw = read(&mut store)?.unwrap_or_default();
            let dates: Vec<String> = context::dates_with_entries(&raw, today)
                .into_iter()
                .map(|day| day.to_string())
                .collect();
            Ok(serde_json::json!({ "dates": dates }))
        }
        "set" => {
            let entry = entry.unwrap_or_default();
            let mut attempt = || -> Result<(), storage::CommitError> {
                let current = read(&mut store).ok().flatten();
                let next = context::set_entry(current.as_deref().unwrap_or(""), day, &entry, today);
                storage::commit_text(&mut store, ID, current.as_deref().map(str::as_bytes), next.as_bytes())
            };
            match attempt() {
                Err(error) if error.kind == storage::FailureKind::StaleSource => attempt(),
                other => other,
            }
            .map_err(|error| error.to_string())?;
            Ok(serde_json::json!({ "ok": true }))
        }
        _ => Err(format!("Unknown context operation {op}")),
    }
}

/// `request` and the return value are protocol-1 JSON text. The engine and its
/// filesystem adapter are synchronous and may wait for a std::Mutex. Marking a
/// synchronous command `async` only moves that blocking work onto Tokio's async
/// workers; enough concurrent calls can then starve unrelated IPC. Keep the
/// whole request on the blocking pool, including first-open refresh/recovery.
#[tauri::command]
pub async fn core_call(
    state: tauri::State<'_, CoreState>,
    tasks_dir: String,
    request: String,
) -> Result<String, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || core_call_sync(state, tasks_dir, request))
        .await
        .map_err(|error| format!("Engine worker failed: {error}"))?
}

fn core_call_sync(
    state: CoreState,
    tasks_dir: String,
    request: String,
) -> Result<String, String> {
    let request: serde_json::Value =
        serde_json::from_str(&request).map_err(|error| error.to_string())?;
    if let Some(response) = daylight_protocol::stateless(&request) {
        return Ok(response.to_string());
    }
    let engine = engine_for(&state, &tasks_dir)?;
    Ok(daylight_protocol::dispatch(&engine, request).to_string())
}
