use crate::task_index::{
    bucket, content_hash, day_number, extract_facts, index_path, read_index, row_from_facts,
    write_index, Facts, IndexRow, TaskIndex, INDEX_VERSION,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Serialize, Clone)]
pub struct TaskFile {
    pub filename: String,
    pub content: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct TaskFileError {
    pub filename: String,
    pub message: String,
}

/// What the index did on this load. Surfaced to the frontend for smoke-testing.
#[derive(Debug, Serialize, Default)]
pub struct IndexStats {
    pub path: String,
    pub total: usize,
    /// Rows re-read from YAML (new, changed, or recurring).
    pub reparsed: usize,
    /// Rows served from the index without parsing YAML.
    pub cached: usize,
    pub hot: usize,
    /// Count per recency bucket (1d / 7d / 30d / 90d / 180d / older / undated).
    pub buckets: BTreeMap<String, usize>,
    pub written: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct GroupedTaskFiles {
    pub now: Vec<TaskFile>,
    pub past: Vec<TaskFile>,
    pub upcoming: Vec<TaskFile>,
    /// Wrapped files that are hot (recency ≤ 30 days, recurring, or habit). This is
    /// where the reused one-off "repertoire" lives; it loads before the cold tail so
    /// re-adding a recently used title finds the existing file.
    pub wrapped: Vec<TaskFile>,
    /// Wrapped files with no in-file date within 30 days. Loaded last.
    pub wrapped_cold: Vec<TaskFile>,
    pub errors: Vec<TaskFileError>,
    pub index: IndexStats,
}

/// Port of `isActiveToday` from RecurringInstanceService.ts
fn is_active_today(fm: &Facts, today: &str) -> bool {
    for date in &fm.active_instances {
        if fm.complete_instances.contains(date) || fm.skipped_instances.contains(date) {
            continue;
        }
        let effective = fm.rescheduled_instances.get(date).unwrap_or(date);
        if effective == today {
            return true;
        }
    }
    false
}

/// Port of `hasPastUncompletedInstances` from RecurringInstanceService.ts
fn has_past_uncompleted_instances(fm: &Facts, today: &str) -> bool {
    // If task has been rescheduled to the future (series-level), ignore past instances
    if let Some(ref scheduled) = fm.scheduled {
        if scheduled.as_str() > today {
            return false;
        }
    }
    for date in &fm.active_instances {
        if fm.complete_instances.contains(date) || fm.skipped_instances.contains(date) {
            continue;
        }
        let effective = fm.rescheduled_instances.get(date).unwrap_or(date);
        if effective.as_str() < today {
            return true;
        }
    }
    false
}

/// Port of `getTaskDateGroup` from RecurringInstanceService.ts.
/// Returns "now", "past", "upcoming", "wrapped", or "skip" (for non-task/habit files).
fn categorize(fm: &Facts, today: &str) -> &'static str {
    let row = row_from_facts(String::new(), fm);
    if fm.recurrence.is_some() && row.visible && !matches!(row.status.as_deref(), Some("done") | Some("float")) {
        // 2. Completed today → wrapped
        if fm.complete_instances.iter().any(|d| d == today) {
            return "wrapped";
        }
        // 3. Recurring task logic
        if has_past_uncompleted_instances(fm, today) {
            return "past";
        }
        if is_active_today(fm, today) || fm.scheduled.as_deref() == Some(today) {
            return "now";
        }
        return "upcoming";
    }
    categorize_row(&row, today)
}

/// Grouping for a non-recurring file from its cached index row alone (no YAML parse).
/// Must agree with `categorize` — see `cached_grouping_matches_full_parse_on_real_vault`.
fn categorize_row(row: &IndexRow, today: &str) -> &'static str {
    // Gate: must have "task" or "habit" tag
    if !row.visible {
        return "skip";
    }
    // 1. status
    match row.status.as_deref() {
        Some("done") => return "wrapped",
        Some("float") => return "upcoming",
        _ => {}
    }
    let scheduled = row.scheduled.as_deref();
    let due = row.due.as_deref();

    // 2. Completed today → wrapped, unless re-scheduled for today. Completions are never
    // future-dated, so "contains today" is "latest completion is today".
    if row.last_complete.as_deref() == Some(today) && scheduled != Some(today) {
        return "wrapped";
    }
    // 4. Due or scheduled today → now
    if scheduled == Some(today) || due == Some(today) {
        return "now";
    }
    // 5. Past scheduled date
    if let Some(s) = scheduled {
        if s < today {
            return if row.scheduled_completed { "wrapped" } else { "past" };
        }
    }
    // 6. Past due date
    if let Some(d) = due {
        if d < today {
            return if row.due_completed { "wrapped" } else { "past" };
        }
    }
    // 7. Future scheduled or due → upcoming
    if scheduled.is_some_and(|s| s > today) || due.is_some_and(|d| d > today) {
        return "upcoming";
    }
    // 8. Everything else → wrapped (quiet backlog / repertoire)
    "wrapped"
}

/// Syncthing conflict pattern: contains `.sync-conflict-`
fn is_syncthing_conflict(filename: &str) -> bool {
    filename.contains(".sync-conflict-")
}

#[tauri::command]
pub fn load_grouped_tasks(tasks_dir: String, today: String) -> Result<GroupedTaskFiles, String> {
    load_grouped(Path::new(&tasks_dir), &today, true)
}

/// Core loader. `persist` = write the index back when any row changed.
pub fn load_grouped(dir_path: &Path, today: &str, persist: bool) -> Result<GroupedTaskFiles, String> {
    if !dir_path.exists() {
        return Ok(GroupedTaskFiles::default());
    }

    let path = index_path(dir_path);
    let prior = read_index(&path);
    let today_n = day_number(today).unwrap_or(i64::MIN / 4);

    let entries = fs::read_dir(dir_path).map_err(|e| format!("Failed to read directory: {}", e))?;

    let mut out = GroupedTaskFiles::default();
    let mut rows: BTreeMap<String, IndexRow> = BTreeMap::new();
    // (group, hot, recency, file)
    let mut placed: Vec<(&'static str, bool, Option<i64>, TaskFile)> = Vec::new();

    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                out.errors.push(TaskFileError {
                    filename: String::new(),
                    message: format!("Failed to read directory entry: {}", e),
                });
                continue;
            }
        };

        let filename = entry.file_name().to_string_lossy().to_string();
        if !filename.ends_with(".md") || is_syncthing_conflict(&filename) {
            continue;
        }
        match entry.file_type() {
            Ok(ft) if ft.is_file() => {}
            _ => continue,
        }

        let content = match fs::read_to_string(entry.path()) {
            Ok(c) => c,
            Err(e) => {
                out.errors.push(TaskFileError {
                    filename: filename.clone(),
                    message: format!("Failed to read file: {}", e),
                });
                continue;
            }
        };

        let hash = content_hash(content.as_bytes());
        let cached = prior.rows.get(&filename).filter(|r| r.hash == hash && !r.recurring);

        let (row, group) = match cached {
            Some(row) => {
                out.index.cached += 1;
                (row.clone(), categorize_row(row, today))
            }
            None => match extract_facts(&content) {
                Some(facts) => {
                    out.index.reparsed += 1;
                    (row_from_facts(hash, &facts), categorize(&facts, today))
                }
                None => {
                    out.errors.push(TaskFileError {
                        filename: filename.clone(),
                        message: "Invalid markdown frontmatter".to_string(),
                    });
                    continue;
                }
            },
        };

        let recency = row.recency_days(today_n);
        let hot = row.is_hot(today_n);
        *out.index.buckets.entry(bucket(recency).to_string()).or_default() += 1;
        if hot {
            out.index.hot += 1;
        }
        placed.push((group, hot, recency, TaskFile { filename: filename.clone(), content }));
        rows.insert(filename, row);
    }

    // Closest-to-today first within each group; files with no dates last.
    placed.sort_by(|a, b| {
        let key = |r: Option<i64>| r.unwrap_or(i64::MAX);
        key(a.2).cmp(&key(b.2)).then_with(|| a.3.filename.cmp(&b.3.filename))
    });
    for (group, hot, _, file) in placed {
        match group {
            "now" => out.now.push(file),
            "past" => out.past.push(file),
            "upcoming" => out.upcoming.push(file),
            // "skip" (no task/habit tag) still loads so other surfaces can see it.
            _ if hot => out.wrapped.push(file),
            _ => out.wrapped_cold.push(file),
        }
    }

    out.index.total = rows.len();
    out.index.path = path.display().to_string();
    let changed = prior.version != INDEX_VERSION || prior.rows != rows;
    if persist && changed {
        let index = TaskIndex { version: INDEX_VERSION, rows };
        match write_index(&path, &index) {
            Ok(()) => out.index.written = true,
            Err(e) => out.index.error = Some(e),
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pre-index rules for a non-recurring file, verbatim from the old `categorize`,
    /// reading the full instance list. The cached path must agree with this.
    fn reference_non_recurring(fm: &Facts, today: &str) -> &'static str {
        if !fm.tags.iter().any(|t| t == "task" || t == "habit") {
            return "skip";
        }
        if fm.status.as_deref() == Some("done") {
            return "wrapped";
        }
        if fm.status.as_deref() == Some("float") {
            return "upcoming";
        }
        if fm.complete_instances.iter().any(|d| d == today) && fm.scheduled.as_deref() != Some(today) {
            return "wrapped";
        }
        if fm.scheduled.as_deref() == Some(today) || fm.due.as_deref() == Some(today) {
            return "now";
        }
        if let Some(ref s) = fm.scheduled {
            if s.as_str() < today {
                return if fm.complete_instances.contains(s) { "wrapped" } else { "past" };
            }
        }
        if let Some(ref d) = fm.due {
            if d.as_str() < today {
                return if fm.complete_instances.contains(d) { "wrapped" } else { "past" };
            }
        }
        if fm.scheduled.as_deref().is_some_and(|s| s > today) || fm.due.as_deref().is_some_and(|d| d > today) {
            return "upcoming";
        }
        "wrapped"
    }

    fn facts(yaml: &str) -> Facts {
        extract_facts(&format!("---\n{yaml}---\n")).unwrap()
    }

    #[test]
    fn grouping_rules() {
        let t = "2026-11-13";
        assert_eq!(categorize(&facts("tags: [note]\n"), t), "skip");
        assert_eq!(categorize(&facts("tags: [task]\nstatus: float\n"), t), "upcoming");
        assert_eq!(categorize(&facts("tags: [task]\nscheduled: 2026-11-13\n"), t), "now");
        assert_eq!(categorize(&facts("tags: [task]\nscheduled: 2026-11-10\n"), t), "past");
        assert_eq!(
            categorize(&facts("tags: [task]\nscheduled: 2026-11-10\ncomplete_instances: [2026-11-10]\n"), t),
            "wrapped"
        );
        assert_eq!(categorize(&facts("tags: [task]\n"), t), "wrapped");
        // Reused one-off: completed earlier today, then re-scheduled for today → still now.
        assert_eq!(
            categorize(&facts("tags: [task]\nscheduled: 2026-11-13\ncomplete_instances: [2026-11-13]\n"), t),
            "now"
        );
        let daily = "tags: [task]\nrecurrence: DTSTART:20260101;FREQ=DAILY\n";
        assert_eq!(categorize(&facts(&format!("{daily}active_instances: [2026-11-12]\n")), t), "past");
        assert_eq!(categorize(&facts(&format!("{daily}active_instances: [2026-11-13]\n")), t), "now");
        assert_eq!(categorize(&facts(&format!("{daily}active_instances:\n")), t), "upcoming");
    }

    #[test]
    fn second_load_serves_unchanged_rows_from_index() {
        let root = std::env::temp_dir().join(format!("dl-load-test-{}", std::process::id()));
        let tasks = root.join("Tasks");
        fs::create_dir_all(&tasks).unwrap();
        fs::write(tasks.join("Walmart.md"), "---\nstatus: open\ntags:\n  - task\ncomplete_instances:\n  - 2026-11-10\n---\n").unwrap();
        fs::write(tasks.join("Old.md"), "---\nstatus: open\ntags:\n  - task\ncomplete_instances:\n  - 2025-01-02\n---\n").unwrap();
        fs::write(tasks.join("Old.sync-conflict-20260518-1-X.md"), "---\ntags: [task]\n---\n").unwrap();

        let first = load_grouped(&tasks, "2026-11-13", true).unwrap();
        assert_eq!((first.index.total, first.index.reparsed, first.index.cached), (2, 2, 0));
        assert!(first.index.written);
        assert_eq!(first.wrapped.iter().map(|f| f.filename.as_str()).collect::<Vec<_>>(), ["Walmart.md"]);
        assert_eq!(first.wrapped_cold.iter().map(|f| f.filename.as_str()).collect::<Vec<_>>(), ["Old.md"]);

        let second = load_grouped(&tasks, "2026-11-13", true).unwrap();
        assert_eq!((second.index.reparsed, second.index.cached), (0, 2));
        assert!(!second.index.written, "unchanged vault must not rewrite the index");

        fs::write(tasks.join("Old.md"), "---\nstatus: open\nscheduled: 2026-11-13\ntags:\n  - task\n---\n").unwrap();
        let third = load_grouped(&tasks, "2026-11-13", true).unwrap();
        assert_eq!((third.index.reparsed, third.index.cached), (1, 1));
        assert!(third.index.written);
        assert_eq!(third.now.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    /// Cached grouping must equal full-parse grouping on John's real vault.
    /// Run: DAYLIGHT_TASKS_DIR=~/syncthing/DayLight/Tasks nix develop -c cargo test -- --ignored
    #[test]
    #[ignore]
    fn cached_grouping_matches_full_parse_on_real_vault() {
        let dir = std::env::var("DAYLIGHT_TASKS_DIR").expect("set DAYLIGHT_TASKS_DIR");
        let today = std::env::var("DAYLIGHT_TODAY").unwrap_or_else(|_| "2026-11-13".into());
        let mut checked = 0;
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".md") || is_syncthing_conflict(&name) {
                continue;
            }
            let Some(f) = fs::read_to_string(entry.path()).ok().and_then(|c| extract_facts(&c)) else {
                continue;
            };
            if f.recurrence.is_some() {
                continue;
            }
            let row = row_from_facts(String::new(), &f);
            assert_eq!(reference_non_recurring(&f, &today), categorize_row(&row, &today), "{name}");
            checked += 1;
        }
        assert!(checked > 0);
        eprintln!("checked {checked} non-recurring files");
    }

    /// Read-only profile of the real vault: bucket counts plus sample titles per bucket,
    /// for picking smoke-test tasks. Never writes the index (persist = false).
    #[test]
    #[ignore]
    fn profile_real_vault_buckets() {
        let dir = std::env::var("DAYLIGHT_TASKS_DIR").expect("set DAYLIGHT_TASKS_DIR");
        let today = std::env::var("DAYLIGHT_TODAY").unwrap_or_else(|_| "2026-11-13".into());
        let t0 = std::time::Instant::now();
        let g = load_grouped(Path::new(&dir), &today, false).unwrap();
        eprintln!("load: {:?}  stats: {:?}", t0.elapsed(), g.index);
        eprintln!(
            "now {} past {} upcoming {} wrapped(hot) {} wrapped_cold {} errors {}",
            g.now.len(), g.past.len(), g.upcoming.len(), g.wrapped.len(), g.wrapped_cold.len(), g.errors.len()
        );
        let today_n = day_number(&today).unwrap();
        let mut samples: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for f in g.now.iter().chain(&g.past).chain(&g.upcoming).chain(&g.wrapped).chain(&g.wrapped_cold) {
            let row = row_from_facts(String::new(), &extract_facts(&f.content).unwrap());
            let b = bucket(row.recency_days(today_n));
            let list = samples.entry(b).or_default();
            if list.len() < 4 {
                list.push(f.filename.clone());
            }
        }
        for (b, names) in samples {
            eprintln!("{b:>8}: {}", names.join(" | "));
        }
    }
}
