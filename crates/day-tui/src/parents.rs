//! Parent choice is local UI state; the relationship itself stays in Markdown.
use crate::app::App;
use crate::engine::Row;
use crate::{field, theme};
use chrono::{DateTime, NaiveDate};
use ratatui::text::Line;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

const DAY: f64 = 86_400.0;
fn decay(age_seconds: f64) -> f64 {
    0.5_f64.powf(age_seconds.max(0.0) / (30.0 * DAY))
}

#[derive(Clone, Debug)]
struct Candidate {
    id: String,
    title: String,
    score: f64,
}

#[derive(Clone, Debug)]
pub struct ParentPicker {
    pub query: String,
    caret: Option<usize>,
    pub cursor: usize,
    candidates: Vec<Candidate>,
}

fn history_path(app: &App) -> PathBuf {
    let mut hash = DefaultHasher::new();
    app.vault.hash(&mut hash);
    app.cache_dir
        .join(format!("parent-usage-{:x}.json", hash.finish()))
}

fn history(app: &App) -> Value {
    std::fs::read(history_path(app))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn now(app: &App) -> f64 {
    DateTime::parse_from_rfc3339(&app.clock.timestamp()).map_or(0.0, |date| date.timestamp() as f64)
}

/// Record only after a successful task save, never while choosing or cancelling.
pub fn remember(app: &App, parent: &str) {
    let mut usage = history(app);
    let current = now(app);
    let previous = choice_score(&usage[parent], current) / 10.0;
    usage[parent] = json!({"score": previous + 1.0, "lastUsed": current});
    if let Ok(raw) = serde_json::to_vec(&usage) {
        let _ = std::fs::create_dir_all(&app.cache_dir)
            .and_then(|()| std::fs::write(history_path(app), raw));
    }
}

fn choice_score(value: &Value, current: f64) -> f64 {
    match (value["score"].as_f64(), value["lastUsed"].as_f64()) {
        (Some(score), Some(last)) if score.is_finite() && score > 0.0 && last.is_finite() => {
            10.0 * score * decay(current - last)
        }
        _ => 0.0,
    }
}

fn activity_score(row: &Row, today: NaiveDate) -> f64 {
    // The snapshot already owns completion/minutes. Do not infer activity from a future schedule.
    if !row.completed && row.minutes == 0 {
        return 0.0;
    }
    NaiveDate::parse_from_str(&row.completion_date, "%Y-%m-%d")
        .map_or(0.0, |date| decay((today - date).num_days() as f64 * DAY))
}

impl ParentPicker {
    pub fn new(app: &App, own: Option<&str>) -> Self {
        let usage = history(app);
        let current = now(app);
        let rows = app.today.rows();
        let documents: BTreeMap<&str, &Row> =
            rows.iter().map(|row| (row.id.as_str(), row)).collect();
        let mut candidates: Vec<Candidate> = documents
            .values()
            .copied()
            .filter(|row| {
                if row.is_habit() || !row.tags.iter().any(|tag| tag == "task") {
                    return false;
                }
                let mut seen = HashSet::new();
                let mut current = Some(*row);
                while let Some(candidate) = current {
                    if own == Some(candidate.id.as_str()) || !seen.insert(candidate.id.as_str()) {
                        return false;
                    }
                    current = candidate
                        .parent_id
                        .as_deref()
                        .and_then(|parent| documents.get(parent).copied());
                }
                true
            })
            .map(|row| {
                let activity = rows
                    .iter()
                    .filter(|candidate| candidate.id == row.id)
                    .map(|candidate| activity_score(candidate, app.clock.today()))
                    .fold(0.0, f64::max);
                Candidate {
                    id: row.id.clone(),
                    title: row.title.clone(),
                    score: choice_score(&usage[&row.id], current) + activity,
                }
            })
            .collect();
        candidates.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then(a.id.cmp(&b.id))
        });
        let cursor = usize::from(!candidates.is_empty());
        ParentPicker {
            query: String::new(),
            caret: None,
            cursor,
            candidates,
        }
    }

    fn matches(&self) -> Vec<&Candidate> {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.candidates
            .iter()
            .filter(|candidate| {
                terms
                    .iter()
                    .all(|term| candidate.title.to_lowercase().contains(term))
            })
            .collect()
    }

    pub fn selected(&self) -> Option<String> {
        self.cursor
            .checked_sub(1)
            .and_then(|at| self.matches().get(at).map(|candidate| candidate.id.clone()))
    }

    pub fn step(&mut self, down: bool) {
        let last = self.matches().len();
        self.cursor = if down {
            (self.cursor + 1).min(last)
        } else {
            self.cursor.saturating_sub(1)
        };
    }

    pub fn type_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        let handled = field::edit(&mut self.query, &mut self.caret, key);
        if handled {
            self.cursor = usize::from(!self.matches().is_empty());
        }
        handled
    }

    pub fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![
            Line::from(field::spans(&self.query, self.caret, true, 52).0),
            Line::styled("↑/↓ choose · Enter select · Esc back", theme::muted()),
            Line::from(""),
        ];
        lines.push(Line::styled(
            "No parent (standalone task)",
            if self.cursor == 0 {
                theme::selected()
            } else {
                theme::muted()
            },
        ));
        let candidates = self.matches();
        let start = self.cursor.saturating_sub(crate::suggest::MAX_SHOWN);
        for (index, candidate) in candidates
            .iter()
            .enumerate()
            .skip(start)
            .take(crate::suggest::MAX_SHOWN)
        {
            lines.push(Line::styled(
                format!(
                    "{}{}",
                    if self.cursor == index + 1 {
                        "▸ "
                    } else {
                        "  "
                    },
                    crate::today::fit(&candidate.title, 72)
                ),
                if self.cursor == index + 1 {
                    theme::selected()
                } else {
                    theme::text()
                },
            ));
        }
        if candidates.is_empty() {
            lines.push(Line::styled("No matching task parents", theme::muted()));
        }
        lines.push(Line::from(""));
        lines.push(Line::styled(
            "Selection changes the form. Enter there saves the task.",
            theme::muted(),
        ));
        lines
    }
}
