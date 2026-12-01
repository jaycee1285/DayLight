//! `context.md`: one short entry per day under a `## YYYY-MM-DD` heading
//! (CRATE-TASKBOARD C12, John 2026-11-27).
//!
//! Edits are targeted: setting a day's entry replaces only that day's section,
//! and every other byte (text before the first heading, other headings, other
//! days, line endings) is kept. Legacy year-less `## MM-DD` headings are still
//! read, using the migration year rule, until `migrate_legacy` rewrites them.
use chrono::{Datelike, NaiveDate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Full(NaiveDate),
    /// Legacy `MM-DD`; month and day.
    Legacy(u32, u32),
}

struct Section {
    key: Option<Key>,
    /// Byte range of the heading line through the line before the next `## `.
    start: usize,
    end: usize,
    body_start: usize,
}

fn parse_key(text: &str) -> Option<Key> {
    let text = text.trim();
    if let Ok(day) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some(Key::Full(day));
    }
    let (month, day) = text.split_once('-')?;
    if month.len() != 2 || day.len() != 2 {
        return None;
    }
    let (month, day) = (month.parse().ok()?, day.parse().ok()?);
    // Validate against a leap year so 02-29 stays representable.
    NaiveDate::from_ymd_opt(2024, month, day)?;
    Some(Key::Legacy(month, day))
}

fn sections(raw: &str) -> Vec<Section> {
    let mut found: Vec<Section> = Vec::new();
    let mut offset = 0;
    for line in raw.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some(last) = found.last_mut() {
                last.end = offset;
            }
            found.push(Section {
                key: parse_key(rest.trim_end_matches(['\r', '\n'])),
                start: offset,
                end: raw.len(),
                body_start: offset + line.len(),
            });
        }
        offset += line.len();
    }
    found
}

/// The migration year rule: on or before today's month-day is this year,
/// otherwise last year.
fn resolve(key: Key, today: NaiveDate) -> Option<NaiveDate> {
    match key {
        Key::Full(day) => Some(day),
        Key::Legacy(month, day) => {
            let year = if (month, day) <= (today.month(), today.day()) {
                today.year()
            } else {
                today.year() - 1
            };
            NaiveDate::from_ymd_opt(year, month, day)
        }
    }
}

fn find(raw: &str, date: NaiveDate, today: NaiveDate) -> Option<Section> {
    let all = sections(raw);
    let exact = all.iter().position(|s| s.key == Some(Key::Full(date)));
    let index = exact.or_else(|| {
        all.iter().position(
            |s| matches!(s.key, Some(key @ Key::Legacy(..)) if resolve(key, today) == Some(date)),
        )
    })?;
    all.into_iter().nth(index)
}

/// The entry for `date`, trimmed; empty when absent.
pub fn read_entry(raw: &str, date: NaiveDate, today: NaiveDate) -> String {
    find(raw, date, today)
        .map(|s| raw[s.body_start..s.end].trim().to_owned())
        .unwrap_or_default()
}

fn newline(raw: &str) -> &'static str {
    if raw.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Return the file with only `date`'s section changed. An empty entry removes
/// the section. A new section goes before the first older dated section, so
/// newest-first order is kept; with none older it is appended.
pub fn set_entry(raw: &str, date: NaiveDate, entry: &str, today: NaiveDate) -> String {
    let nl = newline(raw);
    let entry = entry.trim().replace("\r\n", "\n").replace('\n', nl);
    let block = |trailing_gap: bool| {
        let mut text = format!("## {date}{nl}{entry}{nl}");
        if trailing_gap {
            text.push_str(nl);
        }
        text
    };
    if let Some(section) = find(raw, date, today) {
        let more_follows = section.end < raw.len();
        let replacement = if entry.is_empty() {
            String::new()
        } else {
            block(more_follows)
        };
        return format!(
            "{}{}{}",
            &raw[..section.start],
            replacement,
            &raw[section.end..]
        );
    }
    if entry.is_empty() {
        return raw.to_owned();
    }
    let older = sections(raw).into_iter().find(|s| {
        s.key
            .and_then(|key| resolve(key, today))
            .is_some_and(|day| day < date)
    });
    match older {
        Some(section) => format!(
            "{}{}{}",
            &raw[..section.start],
            block(true),
            &raw[section.start..]
        ),
        None => {
            let mut text = raw.to_owned();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push_str(nl);
            }
            if !text.is_empty() && !text.ends_with(&format!("{nl}{nl}")) {
                text.push_str(nl);
            }
            text.push_str(&block(false));
            text
        }
    }
}

/// One-time migration: rewrite each legacy `## MM-DD` heading as `## YYYY-MM-DD`
/// by the year rule. Only heading lines change. Returns the new text and how
/// many headings were rewritten. Two legacy headings resolving to one date are
/// both kept (already-merged data cannot be split; nothing is dropped).
pub fn migrate_legacy(raw: &str, today: NaiveDate) -> (String, usize) {
    let mut out = String::with_capacity(raw.len() + 64);
    let mut changed = 0;
    for line in raw.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("## ") {
            let ending = &rest[rest.trim_end_matches(['\r', '\n']).len()..];
            if let Some(key @ Key::Legacy(..)) = parse_key(rest.trim_end_matches(['\r', '\n']))
                && let Some(day) = resolve(key, today)
            {
                out.push_str(&format!("## {day}{ending}"));
                changed += 1;
                continue;
            }
        }
        out.push_str(line);
    }
    (out, changed)
}

/// Dates that have a non-empty entry (for calendar/Today markers).
pub fn dates_with_entries(raw: &str, today: NaiveDate) -> Vec<NaiveDate> {
    sections(raw)
        .into_iter()
        .filter(|s| !raw[s.body_start..s.end].trim().is_empty())
        .filter_map(|s| s.key.and_then(|key| resolve(key, today)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }
    const TODAY: &str = "2026-11-28";

    #[test]
    fn targeted_set_keeps_every_other_byte() {
        let raw = "Notes I wrote by hand\n\n## 2026-11-27\nyesterday\n\n## Ideas\nnot a date\n\n## 2026-11-20\nolder\n";
        let today = day(TODAY);
        let added = set_entry(raw, day("2026-11-28"), "today\n", today);
        assert_eq!(
            added,
            "Notes I wrote by hand\n\n## 2026-11-28\ntoday\n\n## 2026-11-27\nyesterday\n\n## Ideas\nnot a date\n\n## 2026-11-20\nolder\n"
        );
        let edited = set_entry(&added, day("2026-11-27"), "changed", today);
        assert!(edited.contains("## 2026-11-27\nchanged\n\n## Ideas\nnot a date\n"));
        assert!(edited.starts_with("Notes I wrote by hand\n\n## 2026-11-28\ntoday\n"));
        let removed = set_entry(&edited, day("2026-11-20"), "  ", today);
        assert!(!removed.contains("2026-11-20") && removed.contains("## Ideas\nnot a date\n"));
        assert_eq!(read_entry(&edited, day("2026-11-27"), today), "changed");
        assert_eq!(read_entry(&edited, day("2026-01-01"), today), "");
    }

    #[test]
    fn legacy_headings_read_by_year_rule_and_migrate() {
        let raw = "## 11-28\ntoday\r\n\r\n## 12-31\nlast new year's eve\r\n";
        let today = day(TODAY);
        assert_eq!(read_entry(raw, day("2026-11-28"), today), "today");
        assert_eq!(
            read_entry(raw, day("2025-12-31"), today),
            "last new year's eve"
        );
        let (migrated, changed) = migrate_legacy(raw, today);
        assert_eq!(changed, 2);
        assert_eq!(
            migrated,
            "## 2026-11-28\ntoday\r\n\r\n## 2025-12-31\nlast new year's eve\r\n"
        );
        assert_eq!(migrate_legacy(&migrated, today).1, 0, "idempotent");
        // Setting a legacy day upgrades just that heading; CRLF is kept.
        let set = set_entry(raw, day("2026-11-28"), "new", today);
        assert!(
            set.starts_with("## 2026-11-28\r\nnew\r\n\r\n## 12-31\n"),
            "{set:?}"
        );
    }

    #[test]
    fn first_entry_in_empty_file() {
        let today = day(TODAY);
        assert_eq!(
            set_entry("", today, "hello", today),
            "## 2026-11-28\nhello\n"
        );
        assert_eq!(
            dates_with_entries("## 2026-11-28\nhello\n## 2026-11-27\n\n", today),
            vec![today]
        );
    }
}
