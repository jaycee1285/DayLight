//! Fork-family merge per the `daylight` skill, Procedure A, using the crate's
//! targeted patcher (only merged keys change; everything else keeps its bytes).
//!
//!   cargo run --features filesystem --example merge_forks -- \
//!     <tasks-dir> <now-rfc3339> [--write] <canonical.md>=<fork.md> ... \
//!     [del:<redundant.md>] [restore:<copy.md>=<Missing.md>] [drift:<file.md>]
//!
//! Used for the 2026-11-28 cleanup (12 `(1)` forks, 27 conflict copies, 7 drift
//! files). Time entries from the fork are spliced in as its own text so the
//! canonical's existing lines keep their bytes. The canonical's task/habit role
//! wins. It refuses to write if completions or time entries would go down.
//! Conflict-copy names are read and removed directly (the storage adapter refuses
//! them by design), after an exact-byte check.
//!
//! Without --write: prints the report only. With --write: rewrites the canonical
//! through a verified commit (recovery copy), then deletes the fork verified.
use chrono::DateTime;
use daylight_core::document::{Document, Edit, Value};
use daylight_core::storage::filesystem::FilesystemStorage;
use daylight_core::storage::{DocumentStorage, commit_delete, commit_update};
use std::collections::{BTreeMap, BTreeSet};
use yaml_rust2::yaml::Hash;

const DATE_LISTS: [&str; 3] = [
    "active_instances",
    "complete_instances",
    "skipped_instances",
];
const LABEL_LISTS: [&str; 3] = ["tags", "contexts", "projects"];
const MAPS: [&str; 2] = ["rescheduled_instances", "habit_entries"];
const SCALARS: [&str; 5] = ["status", "scheduled", "due", "startTime", "plannedDuration"];
const RULE: [&str; 3] = ["recurrence", "recurrence_anchor", "isSeriesTemplate"];
const HABIT: [&str; 4] = [
    "habit_type",
    "habit_goal",
    "habit_unit",
    "habit_target_days",
];

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) | Value::Real(s) => Some(s.clone()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}
fn present(doc: &Document, key: &str) -> Option<Value> {
    doc.value(key)
        .filter(|v| !matches!(v, Value::Null | Value::BadValue))
        .cloned()
}
fn strings(doc: &Document, key: &str) -> Vec<String> {
    match doc.value(key) {
        Some(Value::Array(items)) => items.iter().filter_map(text).collect(),
        _ => Vec::new(),
    }
}
fn instant(doc: &Document, key: &str) -> Option<i64> {
    let raw = text(doc.value(key)?)?;
    DateTime::parse_from_rfc3339(raw.trim_matches('"'))
        .ok()
        .map(|d| d.timestamp_millis())
}
fn entry_key(v: &Value) -> (String, String, String) {
    let get = |k: &str| match v {
        Value::Hash(h) => h
            .get(&Value::String(k.into()))
            .and_then(text)
            .unwrap_or_default(),
        _ => String::new(),
    };
    (get("date"), get("minutes"), get("createdAt"))
}

struct Merge {
    edits: Vec<(String, Edit)>,
    body: String,
    report: Vec<String>,
    /// Fork timeEntries indices to splice in as raw text.
    splice: Option<Vec<usize>>,
    counts: [(usize, usize, usize); 3], // (complete, time, active) canonical, fork, merged
}

/// Byte ranges of each item of a block-style top-level YAML list `key:` in the
/// frontmatter. None if absent or not block style.
fn item_block(raw: &str, key: &str) -> Option<Vec<(usize, usize)>> {
    let header = format!("\n{key}:\n");
    let start = raw.find(&header)? + header.len();
    let mut items: Vec<(usize, usize)> = Vec::new();
    let mut offset = start;
    let mut indent = None;
    for line in raw[start..].split_inclusive('\n') {
        let trimmed = line.trim_start_matches(' ');
        let lead = line.len() - trimmed.len();
        if line.starts_with("---") || (!line.starts_with(' ') && !line.starts_with("- ")) {
            break; // closing --- or next top-level key
        }
        if trimmed.starts_with("- ") && indent.is_none_or(|i| i == lead) {
            indent = Some(lead);
            if let Some(last) = items.last_mut() {
                last.1 = offset;
            }
            items.push((offset, offset + line.len()));
        } else if let Some(last) = items.last_mut() {
            last.1 = offset + line.len();
        } else {
            return None;
        }
        offset += line.len();
    }
    if let Some(last) = items.last_mut() {
        last.1 = offset;
    }
    (!items.is_empty()).then_some(items)
}

/// Insert the fork's own entry text at each entry's sorted (date, createdAt)
/// position among the canonical's entries; canonical bytes are untouched.
fn splice_entries(merged_raw: &str, fork: &Document, unique: &[usize]) -> String {
    let parsed = Document::parse(merged_raw.to_owned()).unwrap();
    let keys = |d: &Document| -> Vec<(String, String)> {
        match d.value("timeEntries") {
            Some(Value::Array(items)) => items
                .iter()
                .map(|e| {
                    let (d, _, c) = entry_key(e);
                    (d, c)
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    let (mine, theirs) = (keys(&parsed), keys(fork));
    let my_items = item_block(merged_raw, "timeEntries").unwrap();
    let their_items = item_block(fork.raw(), "timeEntries").unwrap();
    let mut insertions: Vec<(usize, String)> = unique
        .iter()
        .map(|&i| {
            let position = mine
                .iter()
                .position(|k| *k > theirs[i])
                .map_or(my_items.last().unwrap().1, |p| my_items[p].0);
            let (s, e) = their_items[i];
            (position, fork.raw()[s..e].to_owned())
        })
        .collect();
    insertions.sort_by_key(|(p, _)| *p);
    let mut out = String::with_capacity(merged_raw.len() + 256);
    let mut cursor = 0;
    for (position, text) in insertions {
        out.push_str(&merged_raw[cursor..position]);
        out.push_str(&text);
        cursor = position;
    }
    out.push_str(&merged_raw[cursor..]);
    out
}

fn merge(c: &Document, f: &Document, now: &str) -> Merge {
    let mut edits: Vec<(String, Edit)> = Vec::new();
    let mut report = Vec::new();
    let (cm, fm) = (instant(c, "dateModified"), instant(f, "dateModified"));
    let fork_newer = match (cm, fm) {
        (Some(a), Some(b)) if (a - b).abs() > 5_000 => b > a,
        _ => false,
    };
    let newer_name = if fork_newer { "fork" } else { "canonical" };

    // dateCreated: earliest instant, winner's original string.
    if let (Some(a), Some(b)) = (instant(c, "dateCreated"), instant(f, "dateCreated")) {
        if b < a {
            edits.push(("dateCreated".into(), Edit::Set(c_or(f, "dateCreated"))));
        }
    } else if present(c, "dateCreated").is_none() && present(f, "dateCreated").is_some() {
        edits.push(("dateCreated".into(), Edit::Set(c_or(f, "dateCreated"))));
    }

    let mut pick = |key: &str, rule_text: &str| match (present(c, key), present(f, key)) {
        (None, Some(v)) => edits.push((key.into(), Edit::Set(v))),
        (Some(a), Some(b)) if a != b => {
            if fork_newer {
                edits.push((key.into(), Edit::Set(b.clone())));
            }
            report.push(format!(
                "  {key}: canonical {:?} vs fork {:?} → kept {newer_name}'s ({rule_text})",
                text(&a).unwrap_or_default(),
                text(&b).unwrap_or_default()
            ));
        }
        _ => {}
    };
    for key in SCALARS {
        pick(key, "newer file");
    }
    // Recurrence block travels together: from whichever has a rule.
    let (c_rule, f_rule) = (present(c, "recurrence"), present(f, "recurrence"));
    let rule_from_fork = match (&c_rule, &f_rule) {
        (None, Some(_)) => true,
        (Some(a), Some(b)) if a != b => {
            report.push(format!("  recurrence differs; kept {newer_name}'s rule"));
            fork_newer
        }
        _ => false,
    };
    if rule_from_fork {
        for key in RULE {
            if let Some(v) = present(f, key) {
                edits.push((key.into(), Edit::Set(v)));
            }
        }
        report.push(format!(
            "  recurrence ← fork: {}",
            text(f_rule.as_ref().unwrap()).unwrap_or_default()
        ));
    }
    for key in HABIT {
        if present(c, key).is_none()
            && let Some(v) = present(f, key)
        {
            edits.push((key.into(), Edit::Set(v)));
        }
    }
    // priority: specific over none.
    let pri = |d: &Document| {
        present(d, "priority")
            .and_then(|v| text(&v))
            .unwrap_or("none".into())
    };
    if pri(c) == "none" && pri(f) != "none" {
        edits.push(("priority".into(), Edit::Set(Value::String(pri(f)))));
    }

    // Labels: exact-string union, canonical order first.
    for key in LABEL_LISTS {
        let mut out = strings(c, key);
        let before = out.len();
        let has_role = key == "tags" && out.iter().any(|t| t == "task" || t == "habit");
        for s in strings(f, key) {
            // The canonical's role wins: a habit never gains `task` (or vice versa).
            if has_role && (s == "task" || s == "habit") {
                continue;
            }
            // Case-insensitive: `house` must not join an existing `House`
            // (2026-11-29). The canonical's capitalization is kept.
            if !out.iter().any(|existing| existing.eq_ignore_ascii_case(&s)) {
                out.push(s);
            }
        }
        if out.len() != before {
            edits.push((
                key.into(),
                Edit::Set(Value::Array(out.into_iter().map(Value::String).collect())),
            ));
        }
    }

    // Instance lists: union, sort; completion wins over active.
    let mut lists: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for key in DATE_LISTS {
        let set: BTreeSet<String> = strings(c, key).into_iter().chain(strings(f, key)).collect();
        lists.insert(key, set);
    }
    let complete = lists["complete_instances"].clone();
    let active_before = lists["active_instances"].len();
    lists
        .get_mut("active_instances")
        .unwrap()
        .retain(|d| !complete.contains(d));
    let dropped = active_before - lists["active_instances"].len();
    if dropped > 0 {
        report.push(format!(
            "  {dropped} date(s) dropped from active_instances (already complete)"
        ));
    }
    for key in DATE_LISTS {
        let merged: Vec<String> = lists[key].iter().cloned().collect();
        if merged != strings(c, key) && !(merged.is_empty() && c.value(key).is_none()) {
            edits.push((
                key.into(),
                Edit::Set(Value::Array(
                    merged.into_iter().map(Value::String).collect(),
                )),
            ));
        }
    }

    // Maps: merge; collisions prefer the newer file.
    for key in MAPS {
        let get = |d: &Document| match d.value(key) {
            Some(Value::Hash(h)) => h.clone(),
            _ => Hash::new(),
        };
        let (mut out, theirs) = (get(c), get(f));
        let mut changed = false;
        for (k, v) in theirs {
            match out.get(&k) {
                None => {
                    out.insert(k, v);
                    changed = true;
                }
                Some(mine) if *mine != v => {
                    report.push(format!(
                        "  {key} collision on {:?}; kept {newer_name}'s",
                        text(&k)
                    ));
                    if fork_newer {
                        out.insert(k, v);
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        if changed {
            edits.push((key.into(), Edit::Set(Value::Hash(out))));
        }
    }

    // timeEntries: dedupe on the exact (date, minutes, createdAt) triple only.
    let entries = |d: &Document| match d.value("timeEntries") {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    let (ce, fe) = (entries(c), entries(f));
    let mut merged = ce.clone();
    let seen: BTreeSet<_> = ce.iter().map(entry_key).collect();
    let unique: Vec<usize> = (0..fe.len())
        .filter(|&i| !seen.contains(&entry_key(&fe[i])))
        .collect();
    for &i in &unique {
        merged.push(fe[i].clone());
    }
    // Spliced as text after the patch (see `splice_entries`), so existing
    // entries keep their exact bytes. Set only when the canonical has no block.
    let mut splice = None;
    if !unique.is_empty() {
        if item_block(c.raw(), "timeEntries").is_some()
            && item_block(f.raw(), "timeEntries").is_some()
        {
            splice = Some(unique);
        } else {
            merged.sort_by_key(|e| {
                let (d, _, c) = entry_key(e);
                (d, c)
            });
            edits.push((
                "timeEntries".into(),
                Edit::Set(Value::Array(merged.clone())),
            ));
        }
    }

    // Unknown keys only the fork has: carry them over (ontology on the fly).
    let known: BTreeSet<&str> = DATE_LISTS
        .iter()
        .chain(&LABEL_LISTS)
        .chain(&MAPS)
        .chain(&SCALARS)
        .chain(&RULE)
        .chain(&HABIT)
        .chain(&["priority", "dateCreated", "dateModified", "timeEntries"])
        .copied()
        .collect();
    for (key, value) in f.fields() {
        if !known.contains(key.as_str()) && c.value(key).is_none() {
            edits.push((key.clone(), Edit::Set(value.clone())));
            report.push(format!("  carried unknown key from fork: {key}"));
        }
    }

    // Body: newest verbatim, never concatenated.
    let body = if fork_newer { f.body() } else { c.body() }.to_owned();
    let other = if fork_newer { c.body() } else { f.body() };
    if !other.trim().is_empty() && other.trim() != body.trim() {
        report.push(format!(
            "  older body discarded (quoted for you): {:?}",
            other.trim()
        ));
    }
    edits.push(("dateModified".into(), Edit::Set(Value::String(now.into()))));

    let active_merged = lists["active_instances"].len();
    Merge {
        edits,
        body,
        report,
        splice,
        counts: [
            (
                strings(c, "complete_instances").len(),
                ce.len(),
                strings(c, "active_instances").len(),
            ),
            (
                strings(f, "complete_instances").len(),
                fe.len(),
                strings(f, "active_instances").len(),
            ),
            (complete.len(), merged.len(), active_merged),
        ],
    }
}

fn is_conflict(name: &str) -> bool {
    name.contains(".sync-conflict-")
}

/// The crate refuses conflict-copy names (by design), so those are read
/// directly; everything else goes through the storage adapter.
fn read_any(dir: &str, storage: &mut FilesystemStorage, name: &str) -> Vec<u8> {
    if is_conflict(name) {
        std::fs::read(std::path::Path::new(dir).join(name)).expect(name)
    } else {
        storage.read(name).unwrap().expect(name)
    }
}

fn load_any(dir: &str, storage: &mut FilesystemStorage, name: &str) -> Document {
    Document::parse(String::from_utf8(read_any(dir, storage, name)).unwrap()).unwrap()
}

/// Verified removal: the file must still hold exactly the bytes we classified
/// and merged from, and must be gone afterwards.
fn delete_any(dir: &str, storage: &mut FilesystemStorage, name: &str, doc: &Document) {
    if is_conflict(name) {
        let path = std::path::Path::new(dir).join(name);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            doc.raw().as_bytes(),
            "{name} changed; not deleting"
        );
        std::fs::remove_file(&path).unwrap();
        assert!(!path.exists(), "{name} still present");
    } else {
        commit_delete(storage, name, doc).expect("verified delete");
    }
}

fn c_or(d: &Document, key: &str) -> Value {
    d.value(key).cloned().unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = &args[0];
    let now = &args[1];
    let write = args.iter().any(|a| a == "--write");
    let mut storage = FilesystemStorage::open(dir).unwrap();
    // Single-file modes, all through the crate's verified commits.
    for arg in args.iter().skip(2) {
        if let Some(name) = arg.strip_prefix("del:") {
            let doc = load_any(dir, &mut storage, name);
            if write {
                delete_any(dir, &mut storage, name, &doc);
            }
            println!("deleted {name}{}", if write { "" } else { " (dry run)" });
        } else if let Some(pair) = arg.strip_prefix("restore:") {
            // Exact bytes of a conflict copy become the missing canonical file.
            let (src, dst) = pair.split_once('=').unwrap();
            let doc = load_any(dir, &mut storage, src);
            assert!(storage.read(dst).unwrap().is_none(), "{dst} already exists");
            if write {
                daylight_core::storage::commit_text(&mut storage, dst, None, doc.raw().as_bytes())
                    .expect("create");
                delete_any(dir, &mut storage, src, &doc);
            }
            println!("restored {dst} from {src}");
        } else if let Some(name) = arg.strip_prefix("drift:") {
            // Completion wins: drop dates already complete from active only.
            let doc = load_any(dir, &mut storage, name);
            let complete: BTreeSet<String> =
                strings(&doc, "complete_instances").into_iter().collect();
            let active = strings(&doc, "active_instances");
            let kept: Vec<Value> = active
                .iter()
                .filter(|d| !complete.contains(*d))
                .cloned()
                .map(Value::String)
                .collect();
            let dropped = active.len() - kept.len();
            if dropped > 0 {
                let fixed = doc
                    .patch(
                        &[
                            ("active_instances", Edit::Set(Value::Array(kept))),
                            ("dateModified", Edit::Set(Value::String(now.clone()))),
                        ],
                        None,
                    )
                    .expect("patch");
                if write {
                    commit_update(&mut storage, name, &doc, &fixed).expect("verified update");
                }
            }
            println!(
                "drift {name}: dropped {dropped} of {} active (complete stays {})",
                active.len(),
                complete.len()
            );
        }
    }
    for pair in args
        .iter()
        .skip(2)
        .filter(|a| a.contains('=') && !a.starts_with("restore:"))
    {
        let (cn, fname) = pair.split_once('=').unwrap();
        let (c, f) = (
            load_any(dir, &mut storage, cn),
            load_any(dir, &mut storage, fname),
        );
        let m = merge(&c, &f, now);
        let [a, b, z] = m.counts;
        println!("== {cn}  ⟵  {fname}");
        println!(
            "  complete {} + {} → {}   time entries {} + {} → {}   active {} + {} → {}",
            a.0, b.0, z.0, a.1, b.1, z.1, a.2, b.2, z.2
        );
        for line in &m.report {
            println!("{line}");
        }
        assert!(
            z.0 >= a.0.max(b.0) && z.1 >= a.1.max(b.1),
            "history would shrink"
        );
        let edits: Vec<(&str, Edit)> = m
            .edits
            .iter()
            .map(|(k, e)| (k.as_str(), e.clone()))
            .collect();
        let mut merged = c.patch(&edits, Some(&m.body)).expect("patch");
        if let Some(unique) = &m.splice {
            let raw = splice_entries(merged.raw(), &f, unique);
            merged = Document::parse(raw).expect("spliced file parses");
            let count = match merged.value("timeEntries") {
                Some(Value::Array(items)) => items.len(),
                _ => 0,
            };
            assert_eq!(count, z.1, "splice produced the expected entry count");
        }
        if write {
            commit_update(&mut storage, cn, &c, &merged).expect("verified update");
            delete_any(dir, &mut storage, fname, &f);
            println!("  written; fork deleted");
        }
    }
}
