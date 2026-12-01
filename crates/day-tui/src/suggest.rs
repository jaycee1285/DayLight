//! What the app already knows, for suggestions while typing and the `#` label
//! popup. Built from the current snapshot only (rows plus habit rows): no
//! protocol op, nothing written. Wrapped rows hold the one-off repertoire.
use crate::engine::{HabitRow, Row};
use std::collections::BTreeMap;

/// At most this many suggestions are shown under a field.
pub const MAX_SHOWN: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleKind {
    /// A one-off: adding the same title reuses it and keeps its history.
    OneOff,
    /// A repeating task or a habit: the title is taken.
    Taken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleEntry {
    pub id: String,
    pub title: String,
    pub kind: TitleKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LabelKind {
    Tag,
    Project,
    Context,
}

impl LabelKind {
    pub fn prefix(self) -> &'static str {
        match self {
            LabelKind::Tag => "",
            LabelKind::Project => "+",
            LabelKind::Context => "@",
        }
    }
}

/// One known label with how many rows carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelEntry {
    pub kind: LabelKind,
    pub name: String,
    pub count: usize,
}

impl LabelEntry {
    /// `house`, `+House`, `@desk`.
    pub fn word(&self) -> String {
        format!("{}{}", self.kind.prefix(), self.name)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    titles: Vec<TitleEntry>,
    labels: Vec<LabelEntry>,
}

/// Role tags are not labels: the engine keeps them itself.
pub fn is_role_tag(tag: &str) -> bool {
    matches!(tag, "task" | "habit")
}

impl Catalog {
    pub fn build(rows: &[Row], habits: &[HabitRow]) -> Catalog {
        let mut titles: Vec<TitleEntry> = rows
            .iter()
            .map(|row| TitleEntry {
                id: row.id.clone(),
                title: row.title.clone(),
                kind: if row.recurring || row.recurrence.is_some() {
                    TitleKind::Taken
                } else {
                    TitleKind::OneOff
                },
            })
            .collect();
        titles.extend(habits.iter().map(|habit| TitleEntry {
            id: habit.id.clone(),
            title: habit.title.clone(),
            kind: TitleKind::Taken,
        }));
        // A recurring task shows once per occurrence; keep one entry per file.
        titles.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        titles.dedup_by(|a, b| a.id == b.id);

        let mut counts: BTreeMap<(LabelKind, String), usize> = BTreeMap::new();
        let mut seen: Vec<&str> = Vec::new();
        for row in rows {
            if seen.contains(&row.id.as_str()) {
                continue;
            }
            seen.push(&row.id);
            let tags = row
                .tags
                .iter()
                .filter(|tag| !is_role_tag(tag))
                .map(|tag| (LabelKind::Tag, tag));
            let projects = row.projects.iter().map(|name| (LabelKind::Project, name));
            let contexts = row.contexts.iter().map(|name| (LabelKind::Context, name));
            for (kind, name) in tags.chain(projects).chain(contexts) {
                *counts.entry((kind, name.clone())).or_default() += 1;
            }
        }
        let mut labels: Vec<LabelEntry> = counts
            .into_iter()
            .map(|((kind, name), count)| LabelEntry { kind, name, count })
            .collect();
        labels.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then(b.count.cmp(&a.count))
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Catalog { titles, labels }
    }

    /// Up to six titles containing `typed` (case-insensitive), alphabetical.
    /// `own` is the file being edited: it never suggests itself.
    pub fn title_matches(&self, typed: &str, own: Option<&str>) -> Vec<&TitleEntry> {
        let needle = typed.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        self.titles
            .iter()
            .filter(|entry| Some(entry.id.as_str()) != own)
            .filter(|entry| entry.title.to_lowercase().contains(&needle))
            .take(MAX_SHOWN)
            .collect()
    }

    /// The entry whose title equals `typed` (case-insensitive), not `own`.
    pub fn exact_title(&self, typed: &str, own: Option<&str>) -> Option<&TitleEntry> {
        let wanted = typed.trim().to_lowercase();
        if wanted.is_empty() {
            return None;
        }
        self.titles
            .iter()
            .filter(|entry| Some(entry.id.as_str()) != own)
            .find(|entry| entry.title.to_lowercase() == wanted)
    }

    /// Labels for the word being typed in the Labels field. `+x` lists
    /// projects, `@x` contexts, a bare word tags, an empty word everything.
    pub fn label_matches(&self, word: &str) -> Vec<&LabelEntry> {
        let (only, partial) = if let Some(rest) = word.strip_prefix('+') {
            (Some(LabelKind::Project), rest)
        } else if let Some(rest) = word.strip_prefix('@') {
            (Some(LabelKind::Context), rest)
        } else if word.is_empty() {
            (None, "")
        } else {
            (Some(LabelKind::Tag), word)
        };
        let partial = partial.to_lowercase();
        self.labels
            .iter()
            .filter(|label| only.is_none_or(|kind| label.kind == kind))
            .filter(|label| label.name.to_lowercase().contains(&partial))
            .take(MAX_SHOWN)
            .collect()
    }

    /// Everything matching the `#` popup filter (same rules, no cap).
    pub fn filter_labels(&self, typed: &str) -> Vec<&LabelEntry> {
        let typed = typed.trim();
        let (only, partial) = if let Some(rest) = typed.strip_prefix('+') {
            (Some(LabelKind::Project), rest)
        } else if let Some(rest) = typed.strip_prefix('@') {
            (Some(LabelKind::Context), rest)
        } else {
            (None, typed)
        };
        let partial = partial.to_lowercase();
        self.labels
            .iter()
            .filter(|label| only.is_none_or(|kind| label.kind == kind))
            .filter(|label| label.name.to_lowercase().contains(&partial))
            .collect()
    }
}

/// The word being typed: everything after the last space or comma.
pub fn current_word(text: &str) -> &str {
    text.rsplit(|ch: char| ch == ',' || ch.is_whitespace())
        .next()
        .unwrap_or("")
}

/// Replace the word being typed with `word` plus a trailing space.
pub fn insert_word(text: &mut String, word: &str) {
    let keep = text.len() - current_word(text).len();
    text.truncate(keep);
    text.push_str(word);
    text.push(' ');
}

/// A label the Today list can be filtered by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelFilter {
    pub kind: LabelKind,
    pub name: String,
}

impl LabelFilter {
    pub fn word(&self) -> String {
        format!("{}{}", self.kind.prefix(), self.name)
    }

    pub fn matches(&self, row: &Row) -> bool {
        let list = match self.kind {
            LabelKind::Tag => &row.tags,
            LabelKind::Project => &row.projects,
            LabelKind::Context => &row.contexts,
        };
        list.contains(&self.name)
    }
}
