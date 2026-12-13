//! New documents and typed metadata edits. Identity allocation/rename and actual
//! file creation belong to storage/the engine; these builders have no I/O.
use crate::commands::{CommandError, TaskEdit};
use crate::document::{Document, Edit, Value};
use crate::habits::{HabitKind, parse_day};
use crate::recurrence::Rule;
use chrono::{DateTime, NaiveDate};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Priority {
    #[default]
    None,
    Low,
    Normal,
    High,
}

impl Priority {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskDraft {
    /// Parent task logical document ID (filename on the filesystem).
    pub parent_id: Option<String>,
    pub scheduled: Option<NaiveDate>,
    pub due: Option<NaiveDate>,
    pub floating: bool,
    pub priority: Priority,
    pub tags: Vec<String>,
    pub contexts: Vec<String>,
    pub projects: Vec<String>,
    pub start_time: Option<String>,
    pub planned_duration: Option<u32>,
    pub recurrence: Option<Rule>,
    pub body: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureLabels {
    pub tags: Vec<String>,
    pub contexts: Vec<String>,
    pub projects: Vec<String>,
}

/// Capture accepts comma/whitespace-separated labels. Only the leading role
/// marker is removed; digits, Unicode and the rest of each label remain data.
pub fn parse_capture_labels(raw: &str) -> CaptureLabels {
    let mut labels = CaptureLabels::default();
    for token in raw.split(|ch: char| ch == ',' || ch.is_whitespace()) {
        let (target, label) = if let Some(label) = token.strip_prefix('+') {
            (&mut labels.projects, label)
        } else if let Some(label) = token.strip_prefix('@') {
            (&mut labels.contexts, label)
        } else {
            (&mut labels.tags, token)
        };
        if !label.is_empty() && !target.iter().any(|existing| existing == label) {
            target.push(label.to_owned());
        }
    }
    labels
}

#[derive(Clone, Debug, PartialEq)]
pub struct HabitDraft {
    pub kind: HabitKind,
    pub starts_on: NaiveDate,
    pub unit: Option<String>,
    pub target_days_per_week: Option<u8>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedCreation {
    pub filename: String,
    pub document: Document,
}

pub fn task(
    title: &str,
    draft: &TaskDraft,
    today: NaiveDate,
    timestamp: &str,
) -> Result<PreparedCreation, CommandError> {
    let mut document = initial(timestamp)?;
    let scheduled = draft.scheduled.or_else(|| {
        draft
            .recurrence
            .as_ref()
            .map(|rule| rule.next_on_or_after(today).unwrap_or(rule.start()))
    });
    let metadata = TaskEdit {
        parent_id: draft
            .parent_id
            .clone()
            .map_or(Default::default(), crate::commands::Change::Set),
        scheduled: scheduled.map_or(Default::default(), crate::commands::Change::Set),
        due: draft
            .due
            .map_or(Default::default(), crate::commands::Change::Set),
        floating: Some(draft.floating),
        priority: Some(draft.priority),
        tags: crate::commands::Change::Set(role_tags("task", &draft.tags)),
        contexts: crate::commands::Change::Set(draft.contexts.clone()),
        projects: crate::commands::Change::Set(draft.projects.clone()),
        start_time: draft
            .start_time
            .clone()
            .map_or(Default::default(), crate::commands::Change::Set),
        planned_duration: draft
            .planned_duration
            .map_or(Default::default(), crate::commands::Change::Set),
        body: Some(draft.body.clone()),
    };
    document = crate::commands::prepare(
        &document,
        &crate::commands::Command::Edit(metadata),
        timestamp,
    )?
    .document;
    if let Some(rule) = &draft.recurrence {
        let mut edits = vec![
            ("recurrence", Edit::Set(Value::String(rule.to_rrule()))),
            (
                "recurrence_anchor",
                Edit::Set(Value::String("scheduled".into())),
            ),
            ("isSeriesTemplate", Edit::Set(Value::Boolean(true))),
        ];
        if !draft.floating && scheduled == Some(today) && rule.occurs_on(today) {
            edits.push((
                "active_instances",
                Edit::Set(Value::Array(vec![day_value(today)?])),
            ));
        }
        document = document.patch(&edits, None)?;
    }
    Ok(PreparedCreation {
        filename: task_filename(title),
        document,
    })
}

pub fn habit(
    title: &str,
    draft: &HabitDraft,
    today: NaiveDate,
    timestamp: &str,
) -> Result<PreparedCreation, CommandError> {
    let document = initial(timestamp)?;
    let rule = Rule::parse(&format!(
        "DTSTART:{};FREQ=DAILY",
        draft.starts_on.format("%Y%m%d")
    ))
    .map_err(|_| CommandError::InvalidField("recurrence"))?;
    let mut edits = vec![
        ("scheduled", Edit::Set(day_value(draft.starts_on)?)),
        (
            "tags",
            Edit::Set(Value::Array(vec![Value::String("habit".into())])),
        ),
        ("recurrence", Edit::Set(Value::String(rule.to_rrule()))),
        (
            "recurrence_anchor",
            Edit::Set(Value::String("scheduled".into())),
        ),
        ("isSeriesTemplate", Edit::Set(Value::Boolean(true))),
    ];
    edits.extend(crate::commands::habit_settings(
        draft.kind,
        draft.unit.as_deref(),
        draft.target_days_per_week,
    )?);
    if rule.occurs_on(today) {
        edits.push((
            "active_instances",
            Edit::Set(Value::Array(vec![day_value(today)?])),
        ));
    }
    Ok(PreparedCreation {
        filename: task_filename(title),
        document: document.patch(&edits, Some(&draft.body))?,
    })
}

fn initial(timestamp: &str) -> Result<Document, CommandError> {
    DateTime::parse_from_rfc3339(timestamp).map_err(|_| CommandError::InvalidTimestamp)?;
    Ok(Document::parse("---\n---\n")?.patch(
        &[
            ("status", Edit::Set(Value::String("open".into()))),
            ("priority", Edit::Set(Value::String("none".into()))),
            ("dateCreated", Edit::Set(Value::String(timestamp.into()))),
            ("dateModified", Edit::Set(Value::String(timestamp.into()))),
        ],
        None,
    )?)
}

/// Same sanitation shape as DayLight/day-kot. Truncate at a Unicode boundary,
/// within 200 UTF-16 units and the native 255-byte filename component limit.
pub fn task_filename(title: &str) -> String {
    let title = title.trim();
    let title = if title
        .get(title.len().saturating_sub(3)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".md"))
    {
        &title[..title.len() - 3]
    } else {
        title
    };
    let filtered: String = title
        .chars()
        .filter(|ch| {
            (!ch.is_control() || ch.is_whitespace())
                && !matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut stem = String::new();
    let mut units = 0;
    for ch in collapsed.chars() {
        if units + ch.len_utf16() > 200 || stem.len() + ch.len_utf8() > 240 {
            break;
        }
        units += ch.len_utf16();
        stem.push(ch);
    }
    if stem.is_empty() {
        stem.push_str("Untitled");
    }
    format!("{stem}.md")
}

/// Naming helper only. An add/reuse engine must search existing canonical
/// documents first; an unused suffix is not evidence that a new task is needed.
pub fn unique_filename(
    title: &str,
    taken: &std::collections::BTreeSet<String>,
) -> Result<String, CommandError> {
    let base = task_filename(title);
    if !taken.contains(&base) {
        return Ok(base);
    }
    let stem = base.strip_suffix(".md").unwrap_or(&base);
    for suffix in 1..1000 {
        let candidate = format!("{stem} ({suffix}).md");
        if !taken.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Err(CommandError::InvalidField("filename"))
}

pub(crate) fn role_tags(role: &str, tags: &[String]) -> Vec<String> {
    let mut result = vec![role.to_owned()];
    for tag in tags {
        if !tag.is_empty() && !result.contains(tag) {
            result.push(tag.clone());
        }
    }
    result
}

pub(crate) fn day_value(date: NaiveDate) -> Result<Value, CommandError> {
    let text = date.format("%Y-%m-%d").to_string();
    parse_day(&text).map_err(|_| CommandError::InvalidField("date"))?;
    Ok(Value::String(text))
}
