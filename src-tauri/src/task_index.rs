//! Time-bucketed task index.
//!
//! The Markdown files are the database; this index is a disposable cache beside it
//! (`<data>/.daylight/tasks-index.json`, a sibling of `Tasks/`). It may sync between
//! devices, so it never relies on anything that belongs to a copy rather than to the data:
//!
//! - Change detection is a content hash (FNV-1a 64), identical on every device. File
//!   mtime is deliberately unused — a laptop migration or copy resets mtimes and would
//!   make every file look freshly touched.
//! - Recency comes from dates *inside* the file: open dates (`scheduled`, `due`,
//!   `active_instances`, `rescheduled_instances` targets) and activity dates (last
//!   completion, last time entry, last habit entry). `dateModified`/`dateCreated` are
//!   ignored: no view in the DayLight family reads them.
//!
//! Delete the index and the next load rebuilds it (full parse). A row whose hash no
//! longer matches its file is re-parsed. The file always wins.

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const INDEX_VERSION: u32 = 1;
pub const INDEX_DIR: &str = ".daylight";
pub const INDEX_FILE: &str = "tasks-index.json";
/// Files whose recency is within this many days are "hot" and load first.
pub const HOT_DAYS: i64 = 30;

/// Frontmatter facts the loader needs. Built from a loose YAML value so bare keys
/// (`active_instances:` → null) and unexpected types never reject a file.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    pub status: Option<String>,
    pub scheduled: Option<String>,
    pub due: Option<String>,
    pub tags: Vec<String>,
    pub recurrence: Option<String>,
    pub active_instances: Vec<String>,
    pub complete_instances: Vec<String>,
    pub skipped_instances: Vec<String>,
    pub rescheduled_instances: HashMap<String, String>,
    pub last_time_entry: Option<String>,
    pub last_habit_entry: Option<String>,
}

fn get<'a>(m: &'a Mapping, key: &str) -> Option<&'a Value> {
    m.get(Value::String(key.to_string()))
}

fn scalar(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Sequence(items)) => items.iter().filter_map(|x| scalar(Some(x))).collect(),
        _ => Vec::new(),
    }
}

fn string_map(v: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(Value::Mapping(m)) = v {
        for (k, val) in m {
            if let (Some(k), Some(val)) = (scalar(Some(k)), scalar(Some(val))) {
                out.insert(k, val);
            }
        }
    }
    out
}

fn max_date<I: IntoIterator<Item = String>>(dates: I) -> Option<String> {
    dates.into_iter().filter(|d| day_number(d).is_some()).max()
}

/// Parse the `---` frontmatter block. `None` means the file has no readable frontmatter.
pub fn extract_facts(content: &str) -> Option<Facts> {
    let trimmed = content.trim_start();
    if !trimmed.starts_with("---") {
        return None;
    }
    let after_open = &trimmed[3..];
    let close_pos = after_open.find("\n---")?;
    let yaml_block = &after_open[..close_pos];

    let map = match serde_yaml::from_str::<Value>(yaml_block).ok()? {
        Value::Mapping(m) => m,
        Value::Null => Mapping::new(),
        _ => return None,
    };

    let time_dates = match get(&map, "timeEntries") {
        Some(Value::Sequence(entries)) => entries
            .iter()
            .filter_map(|e| match e {
                Value::Mapping(m) => scalar(get(m, "date")),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let habit_keys: Vec<String> = match get(&map, "habit_entries") {
        Some(Value::Mapping(m)) => m.keys().filter_map(|k| scalar(Some(k))).collect(),
        _ => Vec::new(),
    };

    Some(Facts {
        status: scalar(get(&map, "status")),
        scheduled: scalar(get(&map, "scheduled")),
        due: scalar(get(&map, "due")),
        tags: strings(get(&map, "tags")),
        recurrence: scalar(get(&map, "recurrence")),
        active_instances: strings(get(&map, "active_instances")),
        complete_instances: strings(get(&map, "complete_instances")),
        skipped_instances: strings(get(&map, "skipped_instances")),
        rescheduled_instances: string_map(get(&map, "rescheduled_instances")),
        last_time_entry: max_date(time_dates),
        last_habit_entry: max_date(habit_keys),
    })
}

/// FNV-1a 64-bit, hex. Stable across platforms and Rust versions (unlike `DefaultHasher`).
pub fn content_hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Day number for a `YYYY-MM-DD` (prefix) date, or `None` if it isn't one.
pub fn day_number(s: &str) -> Option<i64> {
    let b = s.get(0..10)?;
    let mut parts = b.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if b.as_bytes().get(4) != Some(&b'-') || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One cached row per file. Holds everything needed to group a non-recurring file
/// without re-parsing it. Recurring files are always re-parsed (their grouping
/// depends on instance lists), so their rows carry only identity and flags.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct IndexRow {
    pub hash: String,
    #[serde(skip_serializing_if = "is_false")]
    pub visible: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub habit: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub recurring: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub scheduled_completed: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub due_completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_complete: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open_dates: Vec<String>,
}

pub fn row_from_facts(hash: String, f: &Facts) -> IndexRow {
    let visible = f.tags.iter().any(|t| t == "task" || t == "habit");
    let habit = f.tags.iter().any(|t| t == "habit");
    let recurring = f.recurrence.is_some();
    let completed = |d: &Option<String>| d.as_ref().is_some_and(|d| f.complete_instances.contains(d));
    let last_complete = max_date(f.complete_instances.iter().cloned());

    let mut open_dates: Vec<String> = Vec::new();
    if !recurring {
        open_dates.extend(f.scheduled.iter().cloned());
        open_dates.extend(f.due.iter().cloned());
        open_dates.extend(f.active_instances.iter().cloned());
        open_dates.extend(f.rescheduled_instances.values().cloned());
        open_dates.retain(|d| day_number(d).is_some());
        open_dates.sort();
        open_dates.dedup();
    }

    let last_activity = max_date(
        last_complete
            .iter()
            .chain(f.last_time_entry.iter())
            .chain(f.last_habit_entry.iter())
            .cloned(),
    );

    IndexRow {
        hash,
        visible,
        habit,
        recurring,
        status: f.status.clone(),
        scheduled: f.scheduled.clone(),
        due: f.due.clone(),
        scheduled_completed: completed(&f.scheduled),
        due_completed: completed(&f.due),
        last_complete,
        last_activity,
        open_dates,
    }
}

impl IndexRow {
    /// Days between today and the in-file date closest to it. `None` = no usable dates.
    pub fn recency_days(&self, today: i64) -> Option<i64> {
        self.open_dates
            .iter()
            .chain(self.last_activity.iter())
            .filter_map(|d| day_number(d))
            .map(|d| (d - today).abs())
            .min()
    }

    /// Recurring files and habits are always hot; everything else by recency.
    pub fn is_hot(&self, today: i64) -> bool {
        self.recurring || self.habit || self.recency_days(today).is_some_and(|d| d <= HOT_DAYS)
    }
}

/// 1 / 7 / 30 / 90 / 180 / older register, or `undated`.
pub fn bucket(recency: Option<i64>) -> &'static str {
    match recency {
        None => "undated",
        Some(d) if d <= 1 => "1d",
        Some(d) if d <= 7 => "7d",
        Some(d) if d <= 30 => "30d",
        Some(d) if d <= 90 => "90d",
        Some(d) if d <= 180 => "180d",
        Some(_) => "older",
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TaskIndex {
    pub version: u32,
    pub rows: BTreeMap<String, IndexRow>,
}

/// `<tasks_dir>/../.daylight/tasks-index.json` — beside `Tasks/`, never inside it.
pub fn index_path(tasks_dir: &Path) -> PathBuf {
    tasks_dir.parent().unwrap_or(tasks_dir).join(INDEX_DIR).join(INDEX_FILE)
}

/// Missing, unreadable, or wrong-version index → empty (the next load rebuilds it).
/// Syncthing conflict copies of the index are never read: only the exact name is.
pub fn read_index(path: &Path) -> TaskIndex {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<TaskIndex>(&raw).ok())
        .filter(|ix| ix.version == INDEX_VERSION)
        .unwrap_or_default()
}

/// Write via temp file + rename so a reader never sees a half-written index.
pub fn write_index(path: &Path, index: &TaskIndex) -> Result<(), String> {
    let dir = path.parent().ok_or("index path has no parent")?;
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let json = serde_json::to_string_pretty(index).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{INDEX_FILE}.tmp"));
    fs::write(&tmp, json + "\n").map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("rename to {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "---\nstatus: open\npriority: none\nscheduled: 2026-11-13\ntags:\n  - task\nactive_instances:\ncomplete_instances:\n  - 2026-10-28\nhabit_entries:\n  2026-11-01: 3\ntimeEntries:\n  - date: 2026-11-12\n    minutes: 10\n    note:\n    createdAt: 2026-11-13T01:00:00.000Z\n---\nbody\n";

    #[test]
    fn bare_keys_do_not_reject_a_file() {
        let f = extract_facts(FILE).expect("bare `active_instances:` must parse");
        assert!(f.active_instances.is_empty());
        assert_eq!(f.complete_instances, vec!["2026-10-28"]);
        assert_eq!(f.last_time_entry.as_deref(), Some("2026-11-12"));
        assert_eq!(f.last_habit_entry.as_deref(), Some("2026-11-01"));
    }

    #[test]
    fn hash_is_stable_and_content_sensitive() {
        assert_eq!(content_hash(b""), "cbf29ce484222325");
        assert_eq!(content_hash(FILE.as_bytes()), content_hash(FILE.as_bytes()));
        assert_ne!(content_hash(FILE.as_bytes()), content_hash(FILE.replace("10", "15").as_bytes()));
    }

    #[test]
    fn day_numbers_and_buckets() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2026-03-01").unwrap() - day_number("2026-02-28").unwrap(), 1);
        assert_eq!(day_number("2024-03-01").unwrap() - day_number("2024-02-28").unwrap(), 2);
        assert_eq!(day_number("2026-11-13T19:04:05.199Z"), day_number("2026-11-13"));
        assert_eq!(day_number("11-13"), None);
        assert_eq!(day_number("2026-13-01"), None);
        assert_eq!(bucket(Some(0)), "1d");
        assert_eq!(bucket(Some(7)), "7d");
        assert_eq!(bucket(Some(31)), "90d");
        assert_eq!(bucket(Some(181)), "older");
        assert_eq!(bucket(None), "undated");
    }

    #[test]
    fn recency_uses_closest_in_file_date_not_date_modified() {
        let content = FILE.replace("scheduled: 2026-11-13\n", "dateModified: 2026-11-13T00:00:00Z\n");
        let row = row_from_facts("x".into(), &extract_facts(&content).unwrap());
        let today = day_number("2026-11-13").unwrap();
        // Closest is the 2026-11-12 time entry, not dateModified.
        assert_eq!(row.recency_days(today), Some(1));
        assert!(row.is_hot(today));
        assert!(!row.is_hot(day_number("2027-06-01").unwrap()));
    }

    #[test]
    fn index_round_trips_and_ignores_wrong_version() {
        let dir = std::env::temp_dir().join(format!("dl-index-test-{}", std::process::id()));
        let tasks = dir.join("Tasks");
        let path = index_path(&tasks);
        assert_eq!(path, dir.join(".daylight").join("tasks-index.json"));

        let mut ix = TaskIndex { version: INDEX_VERSION, rows: BTreeMap::new() };
        ix.rows.insert("A.md".into(), row_from_facts("h".into(), &extract_facts(FILE).unwrap()));
        write_index(&path, &ix).unwrap();
        assert_eq!(read_index(&path).rows, ix.rows);

        fs::write(&path, "{\"version\":999,\"rows\":{}}").unwrap();
        assert!(read_index(&path).rows.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
