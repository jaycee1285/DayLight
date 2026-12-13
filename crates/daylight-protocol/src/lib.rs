//! One versioned JSON contract over `daylight-core` for every client: the Tauri
//! app (direct call), DayMob (JNI transport) and day-tui. Clients send requests
//! and render the snapshots that come back; no client computes grouping,
//! completion, statistics or patches itself. Extracted from daylight-android
//! 2026-11-28 without changing protocol 1.
use daylight_core::{
    commands::Command,
    creation::{HabitDraft, TaskDraft, parse_capture_labels},
    day::TaskRow,
    engine::*,
    habits::{HabitKind, RangePreset, parse_day},
    storage::*,
};
use serde_json::{Value, json};

pub const VERSION: u64 = 1;
/// Source fingerprint stamped by release builds (`DAYLIGHT_CORE_REVISION`).
pub const REVISION: &str = match option_env!("DAYLIGHT_CORE_REVISION") {
    Some(value) => value,
    None => "dev-unversioned",
};

pub fn stateless(request: &Value) -> Option<Value> {
    if request["op"] == "first_paint_load" {
        return Some(match first_paint_load(request) {
            Ok(result) => json!({"version":VERSION,"ok":true,"result":result}),
            Err(error) => json!({"version":VERSION,"ok":false,"error":error}),
        });
    }
    if request["op"] != "theme" {
        return None;
    }
    let result = if request["version"].as_u64() != Some(VERSION) {
        Err("Unsupported bridge protocol version".into())
    } else {
        resolve_theme(request)
    };
    Some(match result {
        Ok(t) => {
            json!({"version":VERSION,"ok":true,"result":{"name":t.name,"dark":t.dark,"background":t.background,"foreground":t.foreground,"surface":t.surface,"surface_variant":t.surface_variant,"accent":t.accent,"on_accent":t.on_accent,"muted":t.muted,"error":t.error,"success":t.success,"warning":t.warning,"on_success":t.on_success,"on_warning":t.on_warning,"on_error":t.on_error}})
        }
        Err(message) => {
            json!({"version":VERSION,"ok":false,"error":{"kind":"theme","message":message}})
        }
    })
}

fn resolve_theme(request: &Value) -> Result<daylight_core::themes::Theme, String> {
    use daylight_core::themes::{ThemeMode, resolve_active, resolve_yaml};
    let raw = string(request, "raw")?;
    match request.get("format") {
        None | Some(Value::Null) => resolve_active(raw),
        Some(Value::String(format)) if format == "active" => resolve_active(raw),
        Some(Value::String(format)) if format == "yaml" => {
            let mode = match request.get("mode") {
                None | Some(Value::Null) => None,
                Some(Value::String(mode)) if mode == "light" => Some(ThemeMode::Light),
                Some(Value::String(mode)) if mode == "dark" => Some(ThemeMode::Dark),
                _ => return Err("Theme import mode must be light or dark".into()),
            };
            let label = match request.get("label") {
                None | Some(Value::Null) => "Imported theme",
                Some(Value::String(label)) => label,
                _ => return Err("Theme import label must be text".into()),
            };
            resolve_yaml(raw, label, mode)
        }
        _ => Err("Theme format must be active or yaml".into()),
    }
}

pub fn dispatch<S: VaultStorage + Send>(engine: &Engine<S>, request: Value) -> Value {
    let result = run(engine, &request);
    match result {
        Ok(result) => json!({"version":VERSION,"ok":true,"result":result}),
        Err(error) => json!({"version":VERSION,"ok":false,"error":error}),
    }
}

fn run<S: VaultStorage + Send>(engine: &Engine<S>, request: &Value) -> Result<Value, Value> {
    if request["version"].as_u64() != Some(VERSION) {
        return Err(input_error("Unsupported bridge protocol version"));
    }
    let op = string(request, "op").map_err(input_error)?;
    match op {
        "hello" => Ok(
            json!({"protocol":VERSION,"core_version":env!("CARGO_PKG_VERSION"),"core_revision":REVISION,"storage":"verified storage"}),
        ),
        "refresh" => engine
            .refresh()
            .map(|report| refresh(&report))
            .map_err(error),
        "snapshot" => {
            let query = ViewQuery {
                day: date(request, "day")?,
                today: date(request, "today")?,
                habit_range: match request["range"].as_str().unwrap_or("week") {
                    "week" => RangePreset::Week,
                    "month" => RangePreset::Month,
                    "all" => RangePreset::AllTime,
                    _ => return Err(input_error("Unknown habit range")),
                },
            };
            let snapshot = engine
                .snapshot_for(
                    query,
                    optional_date(request, "habit_day")?.unwrap_or(query.day),
                )
                .map_err(error)?;
            let rows: Vec<_> = snapshot.day.rows().map(row).collect();
            let habits: Vec<_> = snapshot.habits.rows.iter().map(|row| {
                let (kind, goal) = match row.kind { HabitKind::Check => ("check", None), HabitKind::Target { goal } => ("target",Some(goal)), HabitKind::Limit { goal } => ("limit",Some(goal)) };
                json!({"id":row.document_id,"filename":row.filename,"title":row.title,"kind":kind,"goal":goal,"unit":row.unit,"target_days_per_week":row.target_days_per_week,"value":row.projection.value,"completed":row.projection.completed,"rate":row.projection.stats.rate,"completed_days":row.projection.stats.completed_days,"eligible_days":row.projection.stats.eligible_days,"expected_days":row.projection.stats.expected_days})
            }).collect();
            let mut issues: Vec<Value> = snapshot.load_issues.iter().map(|issue| json!({"id":issue.entry.logical_id,"filename":issue.entry.filename,"kind":format!("{:?}",issue.kind),"message":issue.message})).collect();
            for issue in snapshot
                .day
                .issues
                .iter()
                .chain(snapshot.habits.issues.iter())
            {
                issues.push(json!({"id":issue.document_id,"filename":issue.filename,"kind":format!("{:?}",issue.kind),"message":issue.message}));
            }
            for issue in &snapshot.creation_issues {
                issues.push(commit_error(issue));
            }
            Ok(
                json!({"day":snapshot.day.day.to_string(),"habit_day":snapshot.habits.day.to_string(),"revision":snapshot.revision,"loaded":snapshot.loaded,"refresh_error":snapshot.refresh_error.map(|error|error.to_string()),"publication_warning":snapshot.publication_warning,"documents":snapshot.documents.iter().map(info).collect::<Vec<_>>(),"rows":rows,"habits":habits,"total_minutes":snapshot.day.total_minutes,"habit_rate":snapshot.habits.overall_rate,"issues":issues,"refresh":snapshot.refresh.as_ref().map(refresh)}),
            )
        }
        "document" => {
            let (info, document) = engine
                .document(string(request, "id").map_err(input_error)?)
                .map_err(error)?;
            Ok(json!({"document":self::info(&info),"raw":document.raw(),"body":document.body()}))
        }
        "detail" => {
            let detail = engine
                .details(
                    string(request, "id").map_err(input_error)?,
                    date(request, "log_day")?,
                )
                .map_err(error)?;
            Ok(
                json!({"document":info(&detail.document),"body":detail.body,"log_day":detail.log_day.to_string(),"logged_minutes":detail.logged_minutes}),
            )
        }
        "execute" => {
            let command = command(&request["command"])?;
            engine
                .execute(
                    string(request, "id").map_err(input_error)?,
                    number(request, "revision")?,
                    &command,
                    string(request, "timestamp").map_err(input_error)?,
                )
                .map(|result| operation(&result))
                .map_err(error)
        }
        "undo" => engine
            .undo(
                string(request, "id").map_err(input_error)?,
                number(request, "revision")?,
                number(request, "undo_id")?,
            )
            .map(|result| operation(&result))
            .map_err(error),
        "maintain_today" => {
            let report = engine
                .maintain_today(
                    date(request, "today")?,
                    string(request, "timestamp").map_err(input_error)?,
                )
                .map_err(error)?;
            Ok(
                json!({"day":report.day.to_string(),"refresh":refresh(&report.refresh),"skipped":report.skipped,"load_issues":report.load_issues.iter().map(|issue|json!({"id":issue.entry.logical_id,"message":issue.message})).collect::<Vec<_>>(),"outcomes":report.outcomes.iter().map(|outcome|match &outcome.result { Ok(result)=>json!({"id":outcome.logical_id,"ok":true,"result":operation(result)}),Err(e)=>json!({"id":outcome.logical_id,"ok":false,"error":error(e.clone())}) }).collect::<Vec<_>>()}),
            )
        }
        "add_task" | "add_habit" => {
            let title = string(request, "title").map_err(input_error)?;
            let today = date(request, "today")?;
            let stamp = string(request, "timestamp").map_err(input_error)?;
            let capture = if op == "add_task" {
                let draft = task_draft(request)?;
                engine.add_task(title, &draft, today, stamp)
            } else {
                engine.add_habit(
                    title,
                    &HabitDraft {
                        kind: habit_kind(request, "kind")?,
                        starts_on: today,
                        unit: optional_text(request, "unit")?.map(str::to_owned),
                        target_days_per_week: weekly_target(request)?,
                        body: String::new(),
                    },
                    today,
                    stamp,
                )
            }
            .map_err(error)?;
            Ok(
                json!({"outcome":format!("{:?}",capture.outcome),"revision":capture.revision,"document":capture.document.as_ref().map(info),"receipt":receipt(&capture.receipt),"publication_warning":capture.publication_warning}),
            )
        }
        // --- Ops added for the Tauri client (option B, 2026-11-28) -------------
        // `apply`/`delete`/`rename` take no client revision: commands are
        // semantic, so after an external edit they re-apply on the newest bytes
        // (one refresh + retry). A stale whole-text editor save never retries.
        "documents" => {
            let snapshot = engine
                .snapshot_for(
                    ViewQuery {
                        day: date(request, "today")?,
                        today: date(request, "today")?,
                        habit_range: RangePreset::Week,
                    },
                    date(request, "today")?,
                )
                .map_err(error)?;
            let mut documents = Vec::new();
            for doc in &snapshot.documents {
                let (info, document) = engine.document(&doc.logical_id).map_err(error)?;
                documents.push(json!({"document":self::info(&info),"raw":document.raw()}));
            }
            Ok(json!({"revision":snapshot.revision,"documents":documents}))
        }
        "first_paint_save" => first_paint_save(engine, request),
        "calendar" => {
            let days = engine
                .calendar(
                    date(request, "start")?,
                    date(request, "end")?,
                    date(request, "today")?,
                )
                .map_err(error)?;
            let days: Vec<Value> = days
                .iter()
                .map(|day| {
                    let entries: Vec<Value> = day.entries.iter().map(|e| json!({"id":e.document_id,"parent_id":e.parent_id,"filename":e.filename,"title":e.title,"instance_date":e.instance_date.map(|d| d.to_string()),"reason":format!("{:?}",e.reason),"completed":e.completed,"recurring":e.recurring,"habit":e.habit,"minutes":e.minutes})).collect();
                    json!({"day":day.day.to_string(),"entries":entries})
                })
                .collect();
            Ok(json!({"days":days}))
        }
        "apply" => {
            let id = string(request, "id").map_err(input_error)?;
            let command = command(&request["command"])?;
            let stamp = string(request, "timestamp").map_err(input_error)?;
            let result = retry_once(engine, || {
                engine.execute(id, current_revision(engine, id)?, &command, stamp)
            })
            .map_err(error)?;
            with_raw(engine, operation(&result), &result.document.logical_id)
        }
        "delete" => {
            let id = string(request, "id").map_err(input_error)?;
            let revision = retry_once(engine, || engine.delete(id, current_revision(engine, id)?))
                .map_err(error)?;
            Ok(json!({"revision":revision,"deleted":id}))
        }
        "rename" => {
            let id = string(request, "id").map_err(input_error)?;
            let title = string(request, "title").map_err(input_error)?;
            let renamed = retry_once(engine, || {
                engine.rename(id, current_revision(engine, id)?, title)
            })
            .map_err(error)?;
            let response = json!({"outcome":format!("{:?}",renamed.outcome),"revision":renamed.revision,"document":renamed.document.as_ref().map(info),"publication_warning":renamed.publication_warning});
            match &renamed.document {
                Some(document) => with_raw(engine, response, &document.logical_id),
                None => Ok(response),
            }
        }
        "replace_raw" => {
            let id = string(request, "id").map_err(input_error)?;
            let raw = string(request, "raw").map_err(input_error)?;
            let expected = string(request, "expected").map_err(input_error)?;
            engine.refresh().map_err(error)?;
            let (info, current) = engine.document(id).map_err(error)?;
            if current.raw() != expected {
                return Err(
                    json!({"kind":"stale_source","message":"File changed on disk since it was opened; reload it before saving"}),
                );
            }
            let result = engine.replace_raw(id, info.revision, raw).map_err(error)?;
            with_raw(engine, operation(&result), &result.document.logical_id)
        }
        _ => Err(input_error("Unknown engine operation")),
    }
}

// --- First paint (C8, 2026-11-28) -------------------------------------------
// The engine's own day snapshot plus the raw documents its working rows need,
// stored per device so a client paints instantly before the vault loads. The
// Markdown files always win; this is a disposable cache. Keyed by local date and
// vault so a new day or another folder never shows stale rows.

const FIRST_PAINT_VERSION: u64 = 1;
const FIRST_PAINT_FILE: &str = "first-paint.json";

fn first_paint_path(request: &Value) -> Result<std::path::PathBuf, Value> {
    let dir = string(request, "cache_dir").map_err(input_error)?;
    Ok(std::path::Path::new(dir).join(FIRST_PAINT_FILE))
}

/// Stateless: no engine needed, so it answers before the vault has loaded.
/// Returns the stored first paint, or null when absent/stale/unreadable.
fn first_paint_load(request: &Value) -> Result<Value, Value> {
    if request["version"].as_u64() != Some(VERSION) {
        return Err(input_error("Unsupported bridge protocol version"));
    }
    let path = first_paint_path(request)?;
    let today = string(request, "today").map_err(input_error)?;
    let vault = string(request, "vault").map_err(input_error)?;
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(Value::Null);
    };
    let Ok(stored) = serde_json::from_str::<Value>(&text) else {
        return Ok(Value::Null); // malformed cache: ignore, the next save replaces it
    };
    let fresh = stored["format"].as_u64() == Some(FIRST_PAINT_VERSION)
        && stored["date"] == today
        && stored["vault"] == vault;
    Ok(if fresh { stored } else { Value::Null })
}

/// Snapshot the requested day, keep the documents behind its working rows (not
/// the cold Wrapped repertoire), and replace the cache atomically.
fn first_paint_save<S: VaultStorage + Send>(
    engine: &Engine<S>,
    request: &Value,
) -> Result<Value, Value> {
    let path = first_paint_path(request)?;
    let mut query = request.clone();
    query["op"] = json!("snapshot");
    let mut snapshot = run(engine, &query)?;
    let mut wanted: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut working_rows = Vec::new();
    for row in snapshot["rows"].as_array().cloned().unwrap_or_default() {
        let wrapped = row["group"] == "Wrapped";
        let today_activity = row["completed"] == true || row["minutes"].as_u64().unwrap_or(0) > 0;
        if !wrapped || today_activity {
            wanted.insert(row["id"].as_str().unwrap_or_default().to_owned());
            working_rows.push(row);
        }
    }
    for habit in snapshot["habits"].as_array().cloned().unwrap_or_default() {
        wanted.insert(habit["id"].as_str().unwrap_or_default().to_owned());
    }
    let mut documents = Vec::new();
    for id in &wanted {
        if let Ok((info, document)) = engine.document(id) {
            documents.push(json!({"id":id,"filename":info.filename,"raw":document.raw()}));
        }
    }
    snapshot["rows"] = Value::Array(working_rows);
    snapshot["documents"] = json!([]); // per-document infos are not needed to paint
    let stored = json!({"format":FIRST_PAINT_VERSION,"date":string(request, "today").map_err(input_error)?,"vault":string(request, "vault").map_err(input_error)?,"snapshot":snapshot,"documents":documents});
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, stored.to_string())?;
        std::fs::rename(&tmp, &path)
    };
    write().map_err(|error| json!({"kind":"cache","message":error.to_string()}))?;
    Ok(json!({"documents":documents.len()}))
}

fn current_revision<S: VaultStorage + Send>(
    engine: &Engine<S>,
    id: &str,
) -> Result<u64, EngineError> {
    Ok(engine.document(id)?.0.revision)
}

/// Run once; if the engine's copy turned out stale (external edit, Syncthing),
/// refresh and run again against the newest bytes. Never more than one retry.
fn retry_once<S: VaultStorage + Send, T>(
    engine: &Engine<S>,
    mut run: impl FnMut() -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    match run() {
        Err(EngineError::Commit(e)) if e.kind == FailureKind::StaleSource => {}
        Err(EngineError::ReloadRequired(_) | EngineError::StaleRevision { .. }) => {}
        other => return other,
    }
    engine.refresh()?;
    run()
}

fn with_raw<S: VaultStorage + Send>(
    engine: &Engine<S>,
    mut response: Value,
    id: &str,
) -> Result<Value, Value> {
    let (_, document) = engine.document(id).map_err(error)?;
    response["raw"] = json!(document.raw());
    Ok(response)
}

fn command(value: &Value) -> Result<Command, Value> {
    let kind = string(value, "kind").map_err(input_error)?;
    Ok(match kind {
        "edit_habit" => Command::EditHabit {
            kind: habit_kind(value, "habit_kind")?,
            unit: optional_text(value, "unit")?.map(str::to_owned),
            target_days_per_week: weekly_target(value)?,
        },
        "complete" => Command::Complete {
            date: date(value, "date")?,
        },
        "append_time" => Command::AppendTime {
            date: date(value, "date")?,
            minutes: minutes(value)?,
            note: optional_text(value, "note")?.map(str::to_owned),
        },
        "log_and_finish" => Command::LogAndFinish {
            log_date: date(value, "log_date")?,
            completion_date: date(value, "completion_date")?,
            minutes: minutes(value)?,
            note: optional_text(value, "note")?.map(str::to_owned),
        },
        "uncomplete" => Command::Uncomplete {
            date: date(value, "date")?,
        },
        "set_recurrence" => Command::SetRecurrence {
            rule: match optional_text(value, "rule")? {
                None => None,
                Some(raw) => Some(
                    daylight_core::recurrence::Rule::parse(raw)
                        .map_err(|error| input_error(error.0))?,
                ),
            },
            day: date(value, "day")?,
        },
        "edit" => Command::Edit(task_edit(value)?),
        "habit_check" => Command::SetHabitCheck {
            date: date(value, "date")?,
            completed: value["completed"]
                .as_bool()
                .ok_or_else(|| input_error("Habit check requires a boolean"))?,
        },
        "habit_clear" => Command::ClearHabitValue {
            date: date(value, "date")?,
        },
        "edit_body" => Command::Edit(daylight_core::commands::TaskEdit {
            body: Some(string(value, "body").map_err(input_error)?.into()),
            ..Default::default()
        }),
        "habit_value" => Command::SetHabitValue {
            date: date(value, "date")?,
            value: value["value"]
                .as_f64()
                .ok_or_else(|| input_error("Habit value must be finite numeric data"))?,
        },
        "move" => Command::Move {
            instance_date: optional_date(value, "instance_date")?,
            target: date(value, "target")?,
        },
        "restore" => Command::RestoreInstance {
            instance_date: date(value, "instance_date")?,
        },
        _ => return Err(input_error("Unknown semantic command")),
    })
}

/// Keep/Set/Clear per field: key absent = keep, `null` = clear (removes the key),
/// a value = set. A numeric zero is data, not a clear.
fn task_edit(value: &Value) -> Result<daylight_core::commands::TaskEdit, Value> {
    use daylight_core::commands::Change;
    fn change<T>(
        value: &Value,
        key: &str,
        parse: impl Fn(&Value) -> Result<T, Value>,
    ) -> Result<Change<T>, Value> {
        match value.get(key) {
            None => Ok(Change::Keep),
            Some(Value::Null) => Ok(Change::Clear),
            Some(item) => parse(item).map(Change::Set),
        }
    }
    let day = |item: &Value| -> Result<chrono::NaiveDate, Value> {
        parse_day(
            item.as_str()
                .ok_or_else(|| input_error("Date must be text"))?,
        )
        .map_err(|error| input_error(error.to_string()))
    };
    let list = |item: &Value| -> Result<Vec<String>, Value> {
        item.as_array()
            .ok_or_else(|| input_error("Labels must be a list of text"))?
            .iter()
            .map(|label| {
                label
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| input_error("Labels must be a list of text"))
            })
            .collect()
    };
    Ok(daylight_core::commands::TaskEdit {
        parent_id: change(value, "parent_id", |item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| input_error("parent_id must be text"))
        })?,
        scheduled: change(value, "scheduled", day)?,
        due: change(value, "due", day)?,
        floating: match value.get("floating") {
            None | Some(Value::Null) => None,
            Some(item) => Some(
                item.as_bool()
                    .ok_or_else(|| input_error("floating must be a boolean"))?,
            ),
        },
        priority: priority(value)?,
        tags: change(value, "tags", list)?,
        contexts: change(value, "contexts", list)?,
        projects: change(value, "projects", list)?,
        start_time: change(value, "start_time", |item| {
            item.as_str()
                .map(str::to_owned)
                .ok_or_else(|| input_error("start_time must be text"))
        })?,
        planned_duration: change(value, "planned_duration", |item| {
            item.as_u64()
                .and_then(|minutes| u32::try_from(minutes).ok())
                .ok_or_else(|| input_error("planned_duration must be whole minutes"))
        })?,
        body: optional_text(value, "body")?.map(str::to_owned),
    })
}

fn priority(value: &Value) -> Result<Option<daylight_core::creation::Priority>, Value> {
    use daylight_core::creation::Priority;
    Ok(match optional_text(value, "priority")? {
        None => None,
        Some("none") => Some(Priority::None),
        Some("low") => Some(Priority::Low),
        Some("normal") => Some(Priority::Normal),
        Some("high") => Some(Priority::High),
        Some(_) => return Err(input_error("Unknown priority")),
    })
}

fn task_draft(request: &Value) -> Result<TaskDraft, Value> {
    let labels = parse_capture_labels(optional_text(request, "labels")?.unwrap_or(""));
    Ok(TaskDraft {
        parent_id: optional_text(request, "parent_id")?.map(str::to_owned),
        scheduled: optional_date(request, "scheduled")?,
        due: optional_date(request, "due")?,
        floating: request["floating"].as_bool().unwrap_or(false),
        tags: capture_list(request, "tags", labels.tags)?,
        contexts: capture_list(request, "contexts", labels.contexts)?,
        projects: capture_list(request, "projects", labels.projects)?,
        body: request["body"].as_str().unwrap_or("").into(),
        recurrence: match optional_text(request, "recurrence")? {
            None => None,
            Some(raw) => Some(
                daylight_core::recurrence::Rule::parse(raw)
                    .map_err(|error| input_error(error.0))?,
            ),
        },
        start_time: optional_text(request, "start_time")?.map(str::to_owned),
        planned_duration: match request.get("planned_duration") {
            None | Some(Value::Null) => None,
            Some(item) => Some(
                item.as_u64()
                    .and_then(|minutes| u32::try_from(minutes).ok())
                    .ok_or_else(|| input_error("planned_duration must be whole minutes"))?,
            ),
        },
        priority: priority(request)?.unwrap_or_default(),
    })
}

fn capture_list(request: &Value, key: &str, parsed: Vec<String>) -> Result<Vec<String>, Value> {
    let mut result = Vec::new();
    if !request[key].is_null() {
        let values = request[key]
            .as_array()
            .ok_or_else(|| input_error(format!("{key} must be a list of text")))?;
        for value in values {
            let label = value
                .as_str()
                .ok_or_else(|| input_error(format!("{key} must be a list of text")))?;
            if !label.is_empty() && !result.iter().any(|existing| existing == label) {
                result.push(label.to_owned());
            }
        }
    }
    for label in parsed {
        if !result.contains(&label) {
            result.push(label);
        }
    }
    Ok(result)
}

fn habit_kind(value: &Value, key: &str) -> Result<HabitKind, Value> {
    let goal = || {
        value["goal"]
            .as_f64()
            .filter(|goal| goal.is_finite() && *goal > 0.0)
            .ok_or_else(|| input_error("Habit goal must be finite positive numeric data"))
    };
    match string(value, key).map_err(input_error)? {
        "check" => Ok(HabitKind::Check),
        "target" => Ok(HabitKind::Target { goal: goal()? }),
        "limit" => Ok(HabitKind::Limit { goal: goal()? }),
        _ => Err(input_error("Unknown habit kind")),
    }
}

fn weekly_target(value: &Value) -> Result<Option<u8>, Value> {
    if value["target_days_per_week"].is_null() {
        return Ok(None);
    }
    value["target_days_per_week"]
        .as_u64()
        .filter(|days| (1..=7).contains(days))
        .map(|days| Some(days as u8))
        .ok_or_else(|| input_error("Weekly target must be an integer from 1 to 7"))
}

fn optional_text<'a>(value: &'a Value, key: &str) -> Result<Option<&'a str>, Value> {
    if value[key].is_null() {
        Ok(None)
    } else {
        string(value, key).map(Some).map_err(input_error)
    }
}

fn minutes(value: &Value) -> Result<u32, Value> {
    number(value, "minutes")
        .and_then(|value| u32::try_from(value).map_err(|_| input_error("Minutes out of range")))
}
fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("Missing string {key}"))
}
fn number(value: &Value, key: &str) -> Result<u64, Value> {
    value[key]
        .as_u64()
        .ok_or_else(|| input_error(format!("Missing unsigned number {key}")))
}
fn date(value: &Value, key: &str) -> Result<chrono::NaiveDate, Value> {
    parse_day(string(value, key).map_err(input_error)?)
        .map_err(|error| input_error(error.to_string()))
}
fn optional_date(value: &Value, key: &str) -> Result<Option<chrono::NaiveDate>, Value> {
    if value[key].is_null() {
        Ok(None)
    } else {
        date(value, key).map(Some)
    }
}
fn input_error(message: impl Into<String>) -> Value {
    json!({"kind":"input","message":message.into()})
}

fn row(row: &TaskRow) -> Value {
    json!({"id":row.id.document_id,"parent_id":row.parent_id,"instance_date":row.id.instance_date.map(|day|day.to_string()),"filename":row.filename,"title":row.title,"group":format!("{:?}",row.group),"effective_date":row.effective_date.map(|day|day.to_string()),"due":row.due.map(|day|day.to_string()),"recurrence":row.recurrence,"floating":row.floating,"completion_date":row.completion_date.to_string(),"recurring":row.is_recurring,"moved":row.is_moved,"completed":row.completed_on_day,"minutes":row.minutes_on_day,"tags":row.tags,"contexts":row.contexts,"projects":row.projects})
}
fn info(info: &DocumentInfo) -> Value {
    json!({"id":info.logical_id,"filename":info.filename,"revision":info.revision,"state":format!("{:?}",info.state),"fingerprint":info.fingerprint.to_string(),"undo_id":info.undo_id,"commit_error":info.commit_error.as_ref().map(commit_error)})
}
fn refresh(report: &RefreshReport) -> Value {
    json!({"listed":report.listed,"read":report.read,"reused":report.reused,"parsed":report.parsed,"recovery_reads":report.recovery_reads,"list_us":report.list_micros,"total_us":report.total_micros})
}
fn operation(result: &OperationResult) -> Value {
    json!({"revision":result.revision,"document":info(&result.document),"receipt":receipt(&result.receipt)})
}
fn receipt(receipt: &CommitReceipt) -> Value {
    json!({"outcome":format!("{:?}",receipt.outcome),"storage_id":receipt.document_id,"fingerprint":receipt.fingerprint.to_string(),"recovery":receipt.recovery.as_ref().map(|copy|&copy.location),"replacement_mode":format!("{:?}",receipt.replacement_mode),"timings":receipt.timings.iter().map(|timing|json!({"phase":format!("{:?}",timing.phase),"micros":timing.micros})).collect::<Vec<_>>()})
}
fn commit_error(error: &CommitError) -> Value {
    let c = &error.context;
    json!({"kind":format!("{:?}",error.kind),"message":error.to_string(),"phase":format!("{:?}",error.phase),"storage_id":c.document_id,"expected":c.expected_source.map(|hash|hash.to_string()),"intended":c.intended.to_string(),"observed":c.observed.map(|hash|hash.to_string()),"recovery":c.recovery.as_ref().map(|copy|&copy.location),"recovery_verified":c.recovery_verified,"write_may_have_occurred":c.write_may_have_occurred,"created":c.created.as_ref().map(|created|json!({"logical_id":created.logical_id,"id":created.id,"filename":created.filename})),"timings":c.timings.iter().map(|timing|json!({"phase":format!("{:?}",timing.phase),"micros":timing.micros})).collect::<Vec<_>>()})
}
fn error(error: EngineError) -> Value {
    match &error {
        EngineError::Commit(error) | EngineError::UnresolvedCreation(error) => commit_error(error),
        EngineError::StaleRevision { expected, actual } => {
            json!({"kind":"stale_revision","message":error.to_string(),"expected":expected,"actual":actual})
        }
        _ => json!({"kind":"engine","message":error.to_string()}),
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use std::collections::BTreeMap;

    const TODAY: &str = "2026-11-26";
    const STAMP: &str = "2026-11-26T12:00:00-05:00";

    #[derive(Default)]
    struct MemoryStorage {
        files: BTreeMap<String, Vec<u8>>,
        backups: BTreeMap<String, Vec<u8>>,
    }

    impl DocumentStorage for MemoryStorage {
        fn replacement_mode(&self) -> ReplacementMode {
            ReplacementMode::RecoverableOverwrite
        }
        fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
            Ok(self.files.get(id).cloned())
        }
        fn backup(&mut self, id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError> {
            self.backups.insert(id.into(), original.to_vec());
            Ok(RecoveryCopy {
                location: id.into(),
            })
        }
        fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError> {
            Ok(self.backups[&copy.location].clone())
        }
        fn replace(
            &mut self,
            id: &str,
            expected: &[u8],
            replacement: &[u8],
        ) -> Result<(), BackendError> {
            if self.files.get(id).map(Vec::as_slice) != Some(expected) {
                return Err(BackendError::SourceChanged {
                    actual: self.files.get(id).map(|bytes| Fingerprint::of(bytes)),
                });
            }
            self.files.insert(id.into(), replacement.to_vec());
            Ok(())
        }
        fn create_new(
            &mut self,
            filename: &str,
            bytes: &[u8],
        ) -> Result<CreatedDocument, BackendError> {
            if self.files.contains_key(filename) {
                return Err(BackendError::AlreadyExists);
            }
            self.files.insert(filename.into(), bytes.to_vec());
            Ok(CreatedDocument {
                logical_id: filename.into(),
                id: filename.into(),
                filename: filename.into(),
            })
        }
        fn delete(&mut self, id: &str, expected: &[u8]) -> Result<(), BackendError> {
            if self.files.get(id).map(Vec::as_slice) != Some(expected) {
                return Err(BackendError::SourceChanged {
                    actual: self.files.get(id).map(|bytes| Fingerprint::of(bytes)),
                });
            }
            self.files.remove(id);
            Ok(())
        }
    }
    impl VaultStorage for MemoryStorage {
        fn list(&mut self) -> Result<Vec<ListedDocument>, BackendError> {
            Ok(self
                .files
                .keys()
                .map(|name| ListedDocument {
                    logical_id: name.clone(),
                    storage_id: name.clone(),
                    filename: name.clone(),
                })
                .collect())
        }
    }

    fn request(engine: &Engine<MemoryStorage>, mut value: Value) -> Value {
        value["version"] = json!(VERSION);
        value["today"] = json!(TODAY);
        value["timestamp"] = json!(STAMP);
        let response = dispatch(engine, value);
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    }

    #[test]
    fn subtask_capture_and_edits_round_trip_parent_identity() {
        let engine = Engine::new(MemoryStorage::default());
        request(
            &engine,
            json!({"op":"add_task","title":"Parent","scheduled":TODAY}),
        );
        request(
            &engine,
            json!({"op":"add_task","title":"Child","parent_id":"Parent.md","floating":true}),
        );
        let snapshot = request(&engine, json!({"op":"snapshot","day":TODAY}));
        let child = snapshot["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "Child.md")
            .unwrap();
        assert_eq!(child["parent_id"], "Parent.md");
        assert_eq!(child["floating"], true);
        request(
            &engine,
            json!({"op":"apply","id":"Child.md","command":{"kind":"edit","parent_id":null}}),
        );
        assert!(
            engine
                .document("Child.md")
                .unwrap()
                .1
                .value("parentId")
                .is_none()
        );
    }

    #[test]
    fn rich_task_capture_merges_labels_and_reuses_without_losing_retained_data() {
        let engine = Engine::new(MemoryStorage::default());
        let created = request(
            &engine,
            json!({"op":"add_task","title":"Read 12 日本語","scheduled":null,"due":"2026-11-28","floating":true,"labels":"book12 +工程24 @café42 book12 + @","tags":["explicit","book12"],"projects":["工程24","First"],"contexts":["desk"],"body":"Keep notes\n"}),
        );
        assert_eq!(created["outcome"], "Created");
        let id = created["document"]["id"].as_str().unwrap();
        let (_, original) = engine.document(id).unwrap();
        assert_eq!(original.value("scheduled"), None);
        assert_eq!(original.value("due").unwrap().as_str(), Some("2026-11-28"));
        assert_eq!(original.value("status").unwrap().as_str(), Some("float"));
        let snapshot = request(&engine, json!({"op":"snapshot","day":TODAY}));
        assert_eq!(
            snapshot["rows"][0]["tags"],
            json!(["task", "explicit", "book12"])
        );
        assert_eq!(snapshot["rows"][0]["projects"], json!(["工程24", "First"]));
        assert_eq!(snapshot["rows"][0]["contexts"], json!(["desk", "café42"]));
        let reused = request(
            &engine,
            json!({"op":"add_task","title":"Read 12 日本語","floating":true,"labels":"next +Next @new","body":"Do not replace"}),
        );
        assert_eq!(reused["outcome"], "Reused");
        assert_eq!(reused["document"]["id"], id);
        let (_, retained) = engine.document(id).unwrap();
        assert_eq!(retained.body(), original.body());
        assert_eq!(retained.value("due"), original.value("due"));
        assert_eq!(retained.value("contexts"), original.value("contexts"));
        let snapshot = request(&engine, json!({"op":"snapshot","day":TODAY}));
        assert_eq!(snapshot["documents"].as_array().unwrap().len(), 1);
        assert_eq!(
            snapshot["rows"][0]["tags"],
            json!(["task", "explicit", "book12", "next"])
        );
        assert_eq!(
            snapshot["rows"][0]["projects"],
            json!(["工程24", "First", "Next"])
        );
        let old = task_draft(&json!({"scheduled":TODAY})).unwrap();
        assert_eq!(old.scheduled, Some(parse_day(TODAY).unwrap()));
        assert!(old.due.is_none() && old.tags.is_empty() && !old.floating);
    }

    #[test]
    fn habit_creation_and_settings_edit_round_trip_preserve_history_and_extensions() {
        let raw = "---\ntags: [habit]\nstatus: open\nhabit_type: target\nhabit_goal: 12\nhabit_unit: pages\nhabit_target_days: 3\nhabit_entries: {2026-11-25: 0, 2026-11-26: 12}\ncomplete_instances: [2026-11-24]\nactive_instances: [2026-11-26]\nskipped_instances: [2026-11-23]\ntimeEntries: [{date: 2026-11-25, minutes: 12}]\nrecurrence: DTSTART:20261101;FREQ=DAILY\nplugin_extra: {unicode: 日本語12}\n---\nKeep body\n";
        let engine = Engine::new(MemoryStorage {
            files: BTreeMap::from([("Read.md".into(), raw.as_bytes().to_vec())]),
            ..Default::default()
        });
        request(&engine, json!({"op":"refresh"}));
        let (info, before) = engine.document("Read.md").unwrap();
        request(
            &engine,
            json!({"op":"execute","id":"Read.md","revision":info.revision,"command":{"kind":"edit_habit","habit_kind":"limit","goal":24,"unit":"chapters","target_days_per_week":5}}),
        );
        let (_, after) = engine.document("Read.md").unwrap();
        for key in [
            "habit_entries",
            "complete_instances",
            "active_instances",
            "skipped_instances",
            "timeEntries",
            "recurrence",
            "plugin_extra",
        ] {
            assert_eq!(after.value(key), before.value(key), "{key}");
        }
        assert_eq!(after.body(), before.body());
        let snapshot = request(&engine, json!({"op":"snapshot","day":TODAY}));
        assert_eq!(snapshot["habits"][0]["kind"], "limit");
        assert_eq!(snapshot["habits"][0]["goal"], 24.0);
        assert_eq!(snapshot["habits"][0]["unit"], "chapters");
        assert_eq!(snapshot["habits"][0]["target_days_per_week"], 5);
        assert_eq!(snapshot["habits"][0]["value"], 12.0);
        let created = request(
            &engine,
            json!({"op":"add_habit","title":"Walk","kind":"target","goal":12,"unit":"km","target_days_per_week":3}),
        );
        let id = created["document"]["id"].as_str().unwrap();
        let (info, document) = engine.document(id).unwrap();
        assert_eq!(document.value("habit_unit").unwrap().as_str(), Some("km"));
        assert_eq!(
            document.value("habit_target_days").unwrap().as_i64(),
            Some(3)
        );
        request(
            &engine,
            json!({"op":"execute","id":id,"revision":info.revision,"command":{"kind":"edit_habit","habit_kind":"check","goal":null,"unit":null,"target_days_per_week":7}}),
        );
        let (_, document) = engine.document(id).unwrap();
        assert_eq!(document.value("habit_unit"), None);
        assert_eq!(document.value("habit_goal"), None);
        assert_eq!(document.value("habit_target_days"), None);
    }

    #[test]
    fn habit_command_and_weekly_target_validate_without_truncation() {
        for days in 1..=7 {
            let edit = command(&json!({"kind":"edit_habit","habit_kind":"target","goal":12,"unit":"pages","target_days_per_week":days})).unwrap();
            assert_eq!(
                edit,
                Command::EditHabit {
                    kind: HabitKind::Target { goal: 12.0 },
                    unit: Some("pages".into()),
                    target_days_per_week: Some(days)
                }
            );
        }
        for empty in [json!({}), json!({"target_days_per_week":null})] {
            assert_eq!(weekly_target(&empty).unwrap(), None);
        }
        for invalid in [
            json!(0),
            json!(8),
            json!(-1),
            json!(1.5),
            json!(7.0),
            json!(256),
            json!(u64::MAX),
            json!("3"),
            json!(true),
        ] {
            let value =
                json!({"kind":"edit_habit","habit_kind":"check","target_days_per_week":invalid});
            assert!(weekly_target(&value).is_err(), "{value}");
            assert!(command(&value).is_err(), "{value}");
        }
        for goal in [json!(null), json!(0), json!(-12), json!("12")] {
            assert!(
                command(&json!({"kind":"edit_habit","habit_kind":"target","goal":goal})).is_err()
            );
        }
        for invalid in [json!(12), json!(true), json!([])] {
            assert!(
                command(&json!({"kind":"edit_habit","habit_kind":"check","unit":invalid})).is_err()
            );
            assert!(task_draft(&json!({"labels":invalid})).is_err());
        }
        assert!(task_draft(&json!({"tags":["valid",12]})).is_err());
        assert!(task_draft(&json!({"due":"2026-02-30"})).is_err());
    }

    /// Storage another "device" can edit underneath the engine.
    #[derive(Clone, Default)]
    struct Shared(std::sync::Arc<std::sync::Mutex<MemoryStorage>>);
    impl Shared {
        fn put(&self, name: &str, raw: &str) {
            self.0
                .lock()
                .unwrap()
                .files
                .insert(name.into(), raw.as_bytes().to_vec());
        }
        fn get(&self, name: &str) -> Option<String> {
            let files = &self.0.lock().unwrap().files;
            files
                .get(name)
                .map(|bytes| String::from_utf8(bytes.clone()).unwrap())
        }
    }
    impl DocumentStorage for Shared {
        fn replacement_mode(&self) -> ReplacementMode {
            ReplacementMode::RecoverableOverwrite
        }
        fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
            self.0.lock().unwrap().read(id)
        }
        fn backup(&mut self, id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError> {
            self.0.lock().unwrap().backup(id, original)
        }
        fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError> {
            self.0.lock().unwrap().read_backup(copy)
        }
        fn replace(&mut self, id: &str, expected: &[u8], new: &[u8]) -> Result<(), BackendError> {
            self.0.lock().unwrap().replace(id, expected, new)
        }
        fn create_new(
            &mut self,
            name: &str,
            bytes: &[u8],
        ) -> Result<CreatedDocument, BackendError> {
            self.0.lock().unwrap().create_new(name, bytes)
        }
        fn delete(&mut self, id: &str, expected: &[u8]) -> Result<(), BackendError> {
            self.0.lock().unwrap().delete(id, expected)
        }
    }
    impl VaultStorage for Shared {
        fn list(&mut self) -> Result<Vec<ListedDocument>, BackendError> {
            self.0.lock().unwrap().list()
        }
    }

    fn call(engine: &Engine<Shared>, mut value: Value) -> Value {
        value["version"] = json!(VERSION);
        value["today"] = json!(TODAY);
        value["timestamp"] = json!(STAMP);
        dispatch(engine, value)
    }

    const TASK: &str = "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\nstartTime: '09:00'\nontology_field: [mine, 12] # keep\n---\nBody\n";

    #[test]
    fn apply_edit_keeps_unknown_fields_and_reapplies_after_external_edit() {
        let storage = Shared::default();
        storage.put("Plan.md", TASK);
        let engine = Engine::new(storage.clone());
        engine.refresh().unwrap();

        // Clear start time (null), set tags, keep everything else.
        let response = call(
            &engine,
            json!({"op":"apply","id":"Plan.md","command":{"kind":"edit","start_time":null,"tags":["deep"]}}),
        );
        assert_eq!(response["ok"], true, "{response}");
        let raw = storage.get("Plan.md").unwrap();
        assert!(!raw.contains("startTime"), "{raw}");
        assert!(raw.contains("ontology_field: [mine, 12] # keep"), "{raw}");
        assert_eq!(response["result"]["raw"], raw);

        // Syncthing delivers a newer body; the semantic command lands on top of it.
        storage.put("Plan.md", &raw.replace("Body", "Newer body from desktop"));
        let response = call(
            &engine,
            json!({"op":"apply","id":"Plan.md","command":{"kind":"complete","date":TODAY}}),
        );
        assert_eq!(response["ok"], true, "{response}");
        let raw = storage.get("Plan.md").unwrap();
        assert!(
            raw.contains("Newer body from desktop") && raw.contains("complete_instances"),
            "{raw}"
        );
    }

    #[test]
    fn editor_save_never_overwrites_a_newer_file() {
        let storage = Shared::default();
        storage.put("Note.md", TASK);
        let engine = Engine::new(storage.clone());
        engine.refresh().unwrap();
        storage.put("Note.md", &TASK.replace("Body", "Edited elsewhere"));
        let response = call(
            &engine,
            json!({"op":"replace_raw","id":"Note.md","expected":TASK,"raw":TASK.replace("Body","Mine")}),
        );
        assert_eq!(response["error"]["kind"], "stale_source", "{response}");
        assert!(storage.get("Note.md").unwrap().contains("Edited elsewhere"));

        let current = storage.get("Note.md").unwrap();
        let mine = current.replace("Edited elsewhere", "Mine");
        let response = call(
            &engine,
            json!({"op":"replace_raw","id":"Note.md","expected":current,"raw":mine}),
        );
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(storage.get("Note.md").unwrap(), mine);
    }

    #[test]
    fn first_paint_round_trip_is_keyed_by_date_and_vault() {
        let storage = Shared::default();
        storage.put("Today.md", &TASK.replace("2026-11-26", TODAY));
        storage.put(
            "Old.md",
            "---\ntags: [task]\nstatus: done\ncomplete_instances: [2026-01-01]\n---\n",
        );
        storage.put(
            "Water.md",
            "---\ntags: [habit]\nstatus: open\nhabit_type: check\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n",
        );
        let engine = Engine::new(storage);
        engine.refresh().unwrap();
        let dir = std::env::temp_dir().join(format!("daylight-first-paint-{}", std::process::id()));
        let cache = dir.to_string_lossy().to_string();
        let saved = call(
            &engine,
            json!({"op":"first_paint_save","cache_dir":cache,"vault":"/v","day":TODAY}),
        );
        assert_eq!(saved["ok"], true, "{saved}");
        let load = |today: &str, vault: &str| {
            stateless(&json!({"version":VERSION,"op":"first_paint_load","cache_dir":cache,"today":today,"vault":vault})).unwrap()
        };
        let hit = load(TODAY, "/v");
        let files: Vec<_> = hit["result"]["documents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["filename"].as_str().unwrap().to_owned())
            .collect();
        assert!(files.contains(&"Today.md".into()) && files.contains(&"Water.md".into()));
        assert!(
            !files.contains(&"Old.md".into()),
            "cold repertoire stays out: {files:?}"
        );
        assert!(
            !hit["result"]["snapshot"]["rows"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(load("2026-11-27", "/v")["result"], Value::Null, "new day");
        assert_eq!(load(TODAY, "/other")["result"], Value::Null, "other vault");
        std::fs::write(dir.join(FIRST_PAINT_FILE), "{not json").unwrap();
        assert_eq!(
            load(TODAY, "/v")["result"],
            Value::Null,
            "malformed cache ignored"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The exact request shapes `src/lib/stores/markdown-store.svelte.ts` sends.
    #[test]
    fn tauri_store_request_shapes_round_trip() {
        let storage = Shared::default();
        let engine = Engine::new(storage.clone());
        engine.refresh().unwrap();
        let ok = |response: Value| {
            assert_eq!(response["ok"], true, "{response}");
            response["result"].clone()
        };
        ok(call(
            &engine,
            json!({"op":"add_task","title":"Plain","scheduled":null,"due":null,"floating":false,"tags":[],"contexts":[],"projects":[],"start_time":null,"planned_duration":null,"priority":null}),
        ));
        ok(call(
            &engine,
            json!({"op":"add_task","title":"Gym","recurrence":"DTSTART:20261101;FREQ=WEEKLY;BYDAY=MO,WE,FR","tags":["health"],"contexts":[],"projects":[],"priority":"high"}),
        ));
        ok(call(
            &engine,
            json!({"op":"add_habit","title":"Water","kind":"target","goal":8,"unit":"glasses","target_days_per_week":7}),
        ));
        ok(call(
            &engine,
            json!({"op":"add_habit","title":"Stretch","kind":"check","goal":null,"unit":null,"target_days_per_week":3}),
        ));
        assert!(
            storage
                .get("Gym.md")
                .unwrap()
                .contains("FREQ=WEEKLY;BYDAY=MO,WE,FR")
        );
        assert!(
            storage
                .get("Water.md")
                .unwrap()
                .contains("habit_unit: glasses")
        );

        for command in [
            json!({"kind":"edit","floating":false,"scheduled":TODAY,"start_time":null,"planned_duration":null}),
            json!({"kind":"edit","scheduled":TODAY,"start_time":"09:30","planned_duration":45}),
            json!({"kind":"append_time","date":TODAY,"minutes":25,"note":null}),
            json!({"kind":"edit","tags":["deep"],"projects":["P"],"body":"notes"}),
            json!({"kind":"move","instance_date":null,"target":"2026-11-27"}),
        ] {
            ok(call(
                &engine,
                json!({"op":"apply","id":"Plain.md","command":command}),
            ));
        }
        ok(call(
            &engine,
            json!({"op":"apply","id":"Gym.md","command":{"kind":"set_recurrence","rule":null,"day":TODAY}}),
        ));
        ok(call(
            &engine,
            json!({"op":"apply","id":"Water.md","command":{"kind":"habit_value","date":TODAY,"value":0}}),
        ));
        ok(call(
            &engine,
            json!({"op":"apply","id":"Water.md","command":{"kind":"edit_habit","habit_kind":"limit","goal":3,"unit":null,"target_days_per_week":5}}),
        ));
        let maintained = ok(call(&engine, json!({"op":"maintain_today"})));
        assert!(maintained["outcomes"].is_array());
        let plain = storage.get("Plain.md").unwrap();
        assert!(
            plain.contains("plannedDuration: 45") || plain.contains("planned"),
            "{plain}"
        );
        assert!(
            storage
                .get("Water.md")
                .unwrap()
                .contains(&format!("{TODAY}: 0"))
        );
    }

    #[test]
    fn delete_rename_uncomplete_and_documents_round_trip() {
        let storage = Shared::default();
        storage.put("A.md", TASK);
        storage.put("B.md", TASK);
        let engine = Engine::new(storage.clone());
        engine.refresh().unwrap();

        let documents = call(&engine, json!({"op":"documents"}));
        assert_eq!(
            documents["result"]["documents"].as_array().unwrap().len(),
            2
        );

        let renamed = call(&engine, json!({"op":"rename","id":"A.md","title":"Alpha"}));
        assert_eq!(
            renamed["result"]["document"]["filename"], "Alpha.md",
            "{renamed}"
        );
        assert_eq!(storage.get("Alpha.md").unwrap(), TASK);
        assert_eq!(storage.get("A.md"), None);

        let deleted = call(&engine, json!({"op":"delete","id":"B.md"}));
        assert_eq!(deleted["ok"], true, "{deleted}");
        assert_eq!(storage.get("B.md"), None);

        for kind in ["complete", "uncomplete"] {
            let response = call(
                &engine,
                json!({"op":"apply","id":"Alpha.md","command":{"kind":kind,"date":TODAY}}),
            );
            assert_eq!(response["ok"], true, "{response}");
        }
        let raw = storage.get("Alpha.md").unwrap();
        assert!(raw.contains(&format!("scheduled: {TODAY}")), "{raw}");
        assert!(raw.contains("ontology_field"), "{raw}");
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    const YAML: &str = include_str!("../../daylight-core/tests/fixtures/themes/gogh.yaml");

    #[test]
    fn stateless_yaml_import_exposes_shared_roles_without_a_vault() {
        let response =
            stateless(&json!({"version":VERSION,"op":"theme","format":"yaml","raw":YAML})).unwrap();
        assert_eq!(response["ok"], true);
        let resolved = &response["result"];
        assert_eq!(resolved["name"], "Synthetic Terminal");
        assert_eq!(resolved["dark"], true);
        assert_eq!(resolved["accent"], 0xff010101_u32);
        assert_eq!(resolved["warning"], 0xffffa100_u32);
        for (ink, on) in [
            ("accent", "on_accent"),
            ("success", "on_success"),
            ("warning", "on_warning"),
            ("error", "on_error"),
        ] {
            assert!(
                daylight_core::themes::contrast(
                    resolved[ink].as_u64().unwrap() as u32,
                    resolved[on].as_u64().unwrap() as u32
                ) >= 4.5
            );
        }
    }
    #[test]
    fn missing_yaml_metadata_requires_an_explicit_mode_and_uses_the_label() {
        let raw = YAML
            .replace("variant: dark\n", "")
            .replace("name: Synthetic Terminal\n", "");
        let request =
            json!({"version":VERSION,"op":"theme","format":"yaml","raw":raw,"label":"Chosen file"});
        assert_eq!(stateless(&request).unwrap()["ok"], false);
        let mut request = request;
        request["mode"] = json!("light");
        let response = stateless(&request).unwrap();
        assert_eq!(response["result"]["name"], "Chosen file");
        assert_eq!(response["result"]["dark"], false);
        for invalid in [json!("sepia"), json!(true), json!(17)] {
            request["mode"] = invalid;
            assert_eq!(stateless(&request).unwrap()["ok"], false);
        }
    }
    #[test]
    fn old_active_requests_keep_the_existing_fields_and_validate_new_options() {
        let raw = r##"{"version":1,"name":"old","mode":"dark","colors":{"background":"#111111","foreground":"#ffffff","color4":"#9988ff","color1":"#ff8888"}}"##;
        let mut request = json!({"version":VERSION,"op":"theme","raw":raw});
        let response = stateless(&request).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["result"]["accent"], 0xff9988ff_u32);
        assert_eq!(response["result"]["surface"], 0xff111111_u32);
        for invalid in [json!("base24"), json!(true), json!(17)] {
            request["format"] = invalid;
            assert_eq!(stateless(&request).unwrap()["error"]["kind"], "theme");
        }
        request["format"] = json!("yaml");
        request["version"] = json!(999);
        assert_eq!(stateless(&request).unwrap()["ok"], false);
    }
}
