//! The only module that talks to `daylight-protocol`. Everything here is a JSON
//! request out and a typed view of the JSON response back: day-tui never parses
//! YAML, computes groups, completion or minutes, or writes task files itself.
use chrono::{DateTime, Local, NaiveDate, SecondsFormat};
use daylight_core::engine::Engine;
use daylight_core::storage::filesystem::FilesystemStorage;
use serde_json::{Value, json};
use std::path::PathBuf;

/// Where "now" comes from. Tests pin it so groups and timestamps are stable.
#[derive(Clone, Debug)]
pub enum Clock {
    System,
    #[cfg_attr(not(test), allow(dead_code))]
    Fixed {
        today: NaiveDate,
        timestamp: String,
    },
}

impl Clock {
    pub fn today(&self) -> NaiveDate {
        match self {
            Clock::System => Local::now().date_naive(),
            Clock::Fixed { today, .. } => *today,
        }
    }
    /// RFC 3339 with the local offset, as the protocol requires.
    pub fn timestamp(&self) -> String {
        match self {
            Clock::System => {
                let now: DateTime<Local> = Local::now();
                now.to_rfc3339_opts(SecondsFormat::Millis, false)
            }
            Clock::Fixed { timestamp, .. } => timestamp.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Now,
    Past,
    Upcoming,
    Wrapped,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Now, Group::Past, Group::Upcoming, Group::Wrapped];
    pub fn label(self) -> &'static str {
        match self {
            Group::Now => "NOW",
            Group::Past => "PAST",
            Group::Upcoming => "UPCOMING",
            Group::Wrapped => "WRAPPED",
        }
    }
    fn parse(text: &str) -> Option<Group> {
        match text {
            "Now" => Some(Group::Now),
            "Past" => Some(Group::Past),
            "Upcoming" => Some(Group::Upcoming),
            "Wrapped" => Some(Group::Wrapped),
            _ => None,
        }
    }
}

/// One engine row, exactly as the protocol reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub parent_id: Option<String>,
    pub instance_date: Option<String>,
    pub title: String,
    pub group: Group,
    pub effective_date: Option<String>,
    /// Deadline (`YYYY-MM-DD`), shown as "by MM-DD".
    pub due: Option<String>,
    pub completion_date: String,
    pub recurring: bool,
    pub moved: bool,
    pub completed: bool,
    pub minutes: u64,
    pub tags: Vec<String>,
    pub projects: Vec<String>,
    pub contexts: Vec<String>,
    /// The RRULE string as stored, or `None` for a one-off.
    pub recurrence: Option<String>,
    /// Someday: no date, floating.
    pub floating: bool,
}

impl Row {
    pub fn is_habit(&self) -> bool {
        self.tags.iter().any(|tag| tag == "habit")
    }
    /// Stable identity across snapshots (document plus occurrence).
    pub fn key(&self) -> (String, Option<String>) {
        (self.id.clone(), self.instance_date.clone())
    }
}

/// Which window the engine computes habit rates over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Week,
    Month,
    All,
}

impl Range {
    pub fn wire(self) -> &'static str {
        match self {
            Range::Week => "week",
            Range::Month => "month",
            Range::All => "all",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Range::Week => "week",
            Range::Month => "month",
            Range::All => "all time",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitKind {
    Check,
    Target,
    Limit,
}

/// One engine habit row for the logging day. Nothing here is computed locally.
#[derive(Clone, Debug, PartialEq)]
pub struct HabitRow {
    pub id: String,
    pub title: String,
    pub kind: HabitKind,
    pub goal: Option<f64>,
    pub unit: Option<String>,
    /// The recorded value for the logging day; `None` is absent (not zero).
    pub value: Option<f64>,
    pub completed: bool,
    pub rate: f64,
    pub completed_days: u64,
    pub eligible_days: u64,
    /// Days per week the habit is expected on (7 = every day).
    pub target_days: u32,
}

#[derive(Clone, Debug, Default)]
pub struct DaySnapshot {
    pub rows: Vec<Row>,
    pub total_minutes: u64,
    pub issues: Vec<String>,
    pub habits: Vec<HabitRow>,
    pub habit_rate: f64,
}

fn parse_habit(value: &Value) -> Option<HabitRow> {
    let kind = match value["kind"].as_str()? {
        "check" => HabitKind::Check,
        "target" => HabitKind::Target,
        "limit" => HabitKind::Limit,
        _ => return None,
    };
    Some(HabitRow {
        id: text(&value["id"])?,
        title: text(&value["title"])?,
        kind,
        goal: value["goal"].as_f64(),
        unit: text(&value["unit"]),
        value: value["value"].as_f64(),
        completed: value["completed"].as_bool().unwrap_or(false),
        rate: value["rate"].as_f64().unwrap_or(0.0),
        completed_days: value["completed_days"].as_u64().unwrap_or(0),
        eligible_days: value["eligible_days"].as_u64().unwrap_or(0),
        target_days: value["target_days_per_week"]
            .as_u64()
            .and_then(|days| u32::try_from(days).ok())
            .filter(|days| (1..=7).contains(days))
            .unwrap_or(7),
    })
}

/// What the last successful write left behind: enough to undo it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteReceipt {
    pub id: String,
    pub revision: u64,
    pub undo_id: Option<u64>,
    /// The write created the file; undo deletes it instead of replaying `undo`.
    pub created: bool,
}

/// What `add_task` / `add_habit` did: a new file, or a one-off reused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub receipt: WriteReceipt,
    pub reused: bool,
}

/// Render a protocol error object as one line for the status bar.
pub fn describe_error(error: &Value) -> String {
    let kind = error["kind"].as_str().unwrap_or("error");
    match error["message"].as_str() {
        Some(message) => format!("{kind}: {message}"),
        None => format!("{kind}: {error}"),
    }
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(text).collect())
        .unwrap_or_default()
}

fn parse_row(value: &Value) -> Option<Row> {
    Some(Row {
        id: text(&value["id"])?,
        parent_id: text(&value["parent_id"]),
        instance_date: text(&value["instance_date"]),
        title: text(&value["title"])?,
        group: Group::parse(value["group"].as_str()?)?,
        effective_date: text(&value["effective_date"]),
        due: text(&value["due"]),
        completion_date: text(&value["completion_date"])?,
        recurring: value["recurring"].as_bool().unwrap_or(false),
        moved: value["moved"].as_bool().unwrap_or(false),
        completed: value["completed"].as_bool().unwrap_or(false),
        minutes: value["minutes"].as_u64().unwrap_or(0),
        tags: strings(&value["tags"]),
        projects: strings(&value["projects"]),
        contexts: strings(&value["contexts"]),
        recurrence: text(&value["recurrence"]),
        floating: value["floating"].as_bool().unwrap_or(false),
    })
}

/// Parse a `snapshot` result (or the `snapshot` inside a first-paint cache).
pub fn parse_snapshot(value: &Value) -> DaySnapshot {
    let rows = value["rows"]
        .as_array()
        .map(|rows| rows.iter().filter_map(parse_row).collect())
        .unwrap_or_default();
    let mut issues: Vec<String> = value["issues"]
        .as_array()
        .map(|issues| {
            issues
                .iter()
                .map(|issue| {
                    format!(
                        "{}: {}",
                        issue["filename"].as_str().unwrap_or("?"),
                        issue["message"].as_str().unwrap_or("problem")
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(error) = value["refresh_error"].as_str() {
        issues.push(format!("refresh: {error}"));
    }
    if let Some(warning) = value["publication_warning"].as_str() {
        issues.push(format!("publication: {warning}"));
    }
    DaySnapshot {
        rows,
        total_minutes: value["total_minutes"].as_u64().unwrap_or(0),
        issues,
        habits: value["habits"]
            .as_array()
            .map(|habits| habits.iter().filter_map(parse_habit).collect())
            .unwrap_or_default(),
        habit_rate: value["habit_rate"].as_f64().unwrap_or(0.0),
    }
}

fn unwrap_response(response: Value) -> Result<Value, String> {
    if response["ok"] == true {
        Ok(response["result"].clone())
    } else {
        Err(describe_error(&response["error"]))
    }
}

/// Stateless first paint: no engine, no vault read. `None` when there is no
/// fresh cache for this vault and local date (new day, other folder, bad file).
pub fn first_paint_load(
    vault: &str,
    cache_dir: &std::path::Path,
    clock: &Clock,
) -> Option<DaySnapshot> {
    let request = json!({
        "version": daylight_protocol::VERSION,
        "op": "first_paint_load",
        "today": clock.today().to_string(),
        "cache_dir": cache_dir.to_string_lossy(),
        "vault": vault,
    });
    let response = daylight_protocol::stateless(&request)?;
    let stored = unwrap_response(response).ok()?;
    if stored.is_null() {
        return None;
    }
    Some(parse_snapshot(&stored["snapshot"]))
}

pub struct Client {
    engine: Engine<FilesystemStorage>,
    vault: String,
    cache_dir: PathBuf,
    clock: Clock,
}

impl Client {
    pub fn open(vault: &str, cache_dir: PathBuf, clock: Clock) -> Result<Client, String> {
        let storage = FilesystemStorage::open(vault)
            .map_err(|error| format!("cannot open vault {vault}: {error}"))?;
        Ok(Client {
            engine: Engine::new(storage),
            vault: vault.to_owned(),
            cache_dir,
            clock,
        })
    }

    /// One protocol call. Adds version, today and timestamp to every request.
    fn call(&self, op: &str, mut fields: Value) -> Result<Value, String> {
        fields["version"] = json!(daylight_protocol::VERSION);
        fields["op"] = json!(op);
        fields["today"] = json!(self.clock.today().to_string());
        fields["timestamp"] = json!(self.clock.timestamp());
        unwrap_response(daylight_protocol::dispatch(&self.engine, fields))
    }

    /// Read the vault. Never writes (no `maintain_today`, by PRD rule 3).
    pub fn refresh(&self) -> Result<(), String> {
        self.call("refresh", json!({})).map(|_| ())
    }

    /// `day` drives the task rows; `habit_day` and `range` drive the habits.
    pub fn snapshot(
        &self,
        day: NaiveDate,
        habit_day: NaiveDate,
        range: Range,
    ) -> Result<DaySnapshot, String> {
        let result = self.call(
            "snapshot",
            json!({
                "day": day.to_string(),
                "habit_day": habit_day.to_string(),
                "range": range.wire(),
            }),
        )?;
        Ok(parse_snapshot(&result))
    }

    /// Apply one semantic command (`complete`, `move`, ...). The engine
    /// re-applies once on newer bytes after an external edit.
    pub fn apply(&self, id: &str, command: Value) -> Result<WriteReceipt, String> {
        let result = self.call("apply", json!({"id": id, "command": command}))?;
        receipt(&result)
    }

    /// Protocol `rename`: the engine writes a new file under the new title and
    /// removes the old one, so the document id changes. Returns the new id. A
    /// title held by another file is a `TitleConflict` error.
    pub fn rename(&self, id: &str, title: &str) -> Result<String, String> {
        let result = self.call("rename", json!({"id": id, "title": title}))?;
        text(&result["document"]["id"])
            .ok_or_else(|| "rename was not published: the old name is kept".to_owned())
    }

    /// Protocol `delete`: outright removal (Syncthing keeps file versions).
    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.call("delete", json!({"id": id})).map(|_| ())
    }

    /// `add_task` / `add_habit`. The engine decides Created vs Reused; a title
    /// held by a recurring task or a habit comes back as an error.
    pub fn add(&self, op: &str, fields: Value) -> Result<Capture, String> {
        let result = self.call(op, fields)?;
        let mut receipt = receipt(&result)?;
        let reused = result["outcome"].as_str() == Some("Reused");
        receipt.created = !reused;
        Ok(Capture { receipt, reused })
    }

    /// Undo of a created file: the protocol `delete`. The engine checks the file
    /// against the bytes it wrote; on top of that, a refreshed revision that no
    /// longer matches the creation receipt means someone edited it since, so the
    /// file is kept and the error says so.
    fn delete_created(&self, last: &WriteReceipt) -> Result<WriteReceipt, String> {
        self.refresh()?;
        let document = self.call("document", json!({"id": last.id}))?;
        if document["document"]["revision"].as_u64() != Some(last.revision) {
            return Err(format!(
                "{} changed since it was created: kept, not deleted",
                last.id
            ));
        }
        self.call("delete", json!({"id": last.id}))?;
        Ok(last.clone())
    }

    pub fn undo(&self, last: &WriteReceipt) -> Result<WriteReceipt, String> {
        if last.created {
            return self.delete_created(last);
        }
        let undo_id = last.undo_id.ok_or("nothing to undo for that document")?;
        let result = self.call(
            "undo",
            json!({"id": last.id, "revision": last.revision, "undo_id": undo_id}),
        )?;
        receipt(&result)
    }

    /// Persist today's snapshot for the next instant start. Disposable cache.
    pub fn first_paint_save(&self) -> Result<(), String> {
        self.call(
            "first_paint_save",
            json!({
                "day": self.clock.today().to_string(),
                "range": "week",
                "cache_dir": self.cache_dir.to_string_lossy(),
                "vault": self.vault,
            }),
        )
        .map(|_| ())
    }
}

fn receipt(result: &Value) -> Result<WriteReceipt, String> {
    let document = &result["document"];
    Ok(WriteReceipt {
        id: text(&document["id"]).ok_or("write result had no document id")?,
        revision: document["revision"]
            .as_u64()
            .ok_or("write result had no revision")?,
        undo_id: document["undo_id"].as_u64(),
        created: false,
    })
}
