//! Semantic edits prepared in memory, with no claim that a file has been saved.
//!
//! The caller supplies the timestamp. A later storage boundary must verify the
//! actual source before committing the prepared document and publishing success.

use crate::creation::{Priority, day_value};
use crate::document::{Document, DocumentError, Edit, Value};
use crate::fields::{self, dates, sequence, text};
use crate::habits::HabitKind;
use crate::recurrence::Rule;
use chrono::{DateTime, NaiveDate};
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reuse {
    pub scheduled: Option<NaiveDate>,
    pub due: Option<NaiveDate>,
    pub floating: bool,
    pub tags: Vec<String>,
    pub projects: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Change<T> {
    #[default]
    Keep,
    Set(T),
    Clear,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskEdit {
    pub parent_id: Change<String>,
    pub scheduled: Change<NaiveDate>,
    pub due: Change<NaiveDate>,
    pub floating: Option<bool>,
    pub priority: Option<Priority>,
    pub tags: Change<Vec<String>>,
    pub contexts: Change<Vec<String>>,
    pub projects: Change<Vec<String>>,
    pub start_time: Change<String>,
    pub planned_duration: Change<u32>,
    pub body: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Edit(TaskEdit),
    EditHabit {
        kind: HabitKind,
        unit: Option<String>,
        target_days_per_week: Option<u8>,
    },
    SetRecurrence {
        rule: Option<Rule>,
        day: NaiveDate,
    },
    /// Date is the original occurrence identity for a recurring row.
    Complete {
        date: NaiveDate,
    },
    /// Durable inverse of Complete (survives restart, unlike session undo).
    /// Recurring: reopens only that occurrence; other history stays. One-off:
    /// reopens on that date and clears a done/cancelled status.
    Uncomplete {
        date: NaiveDate,
    },
    Reuse(Reuse),
    AppendTime {
        date: NaiveDate,
        minutes: u32,
        note: Option<String>,
    },
    SetHabitValue {
        date: NaiveDate,
        value: f64,
    },
    SetHabitCheck {
        date: NaiveDate,
        completed: bool,
    },
    ClearHabitValue {
        date: NaiveDate,
    },
    Move {
        instance_date: Option<NaiveDate>,
        target: NaiveDate,
    },
    RestoreInstance {
        instance_date: NaiveDate,
    },
    LogAndFinish {
        log_date: NaiveDate,
        /// Original occurrence date for recurring rows; selected resolution day
        /// for one-offs. This is independent of a backdated time-entry date.
        completion_date: NaiveDate,
        minutes: u32,
        note: Option<String>,
    },
    /// Explicit maintenance, separate from every read-only snapshot operation.
    /// Retains existing instances; only this rule date may be added.
    MaterializeDay {
        day: NaiveDate,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedMutation {
    pub document: Document,
    pub undo: Option<UndoToken>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoToken {
    before: Document,
    expected: String,
}

impl UndoToken {
    /// Strict document precondition: an unrelated edit blocks this token too.
    /// Nothing is restored over newer source bytes. Storage must independently
    /// check the on-disk source at commit time; this is not a filesystem CAS.
    pub fn apply(&self, current: &Document) -> Result<Document, CommandError> {
        if current.raw() != self.expected {
            return Err(CommandError::StaleUndo);
        }
        Ok(self.before.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    Document(DocumentError),
    InvalidField(&'static str),
    InvalidTimestamp,
    InvalidMinutes,
    InvalidHabitValue,
    NumericHabitRequiresValue,
    RecurringReuse,
    StaleUndo,
}

impl From<DocumentError> for CommandError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<fields::FieldError> for CommandError {
    fn from(error: fields::FieldError) -> Self {
        Self::InvalidField(error.0)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(error) => write!(f, "{error}"),
            Self::InvalidField(field) => write!(f, "Invalid document field: {field}"),
            Self::InvalidTimestamp => f.write_str("Write timestamp must be an RFC 3339 timestamp"),
            Self::InvalidMinutes => f.write_str("Logged time must be greater than zero minutes"),
            Self::InvalidHabitValue => f.write_str("Habit value must be finite and non-negative"),
            Self::NumericHabitRequiresValue => {
                f.write_str("Numeric habits are completed through their recorded value")
            }
            Self::RecurringReuse => f.write_str("Repertoire reuse requires a non-recurring task"),
            Self::StaleUndo => {
                f.write_str("Document changed after this action; undo was not applied")
            }
        }
    }
}

impl std::error::Error for CommandError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Document(error) = self {
            Some(error)
        } else {
            None
        }
    }
}

pub fn prepare(
    original: &Document,
    command: &Command,
    timestamp: &str,
) -> Result<PreparedMutation, CommandError> {
    DateTime::parse_from_rfc3339(timestamp).map_err(|_| CommandError::InvalidTimestamp)?;
    let edits = match command {
        Command::Edit(edit) => metadata(original, edit)?,
        Command::EditHabit {
            kind,
            unit,
            target_days_per_week,
        } => {
            if !fields::strings(original, "tags")?
                .iter()
                .any(|tag| tag == "habit")
            {
                return Err(CommandError::InvalidField("tags"));
            }
            habit_settings(*kind, unit.as_deref(), *target_days_per_week)?
        }
        Command::SetRecurrence { rule, day } => {
            let mut edits = Vec::new();
            match rule {
                Some(rule) => {
                    let completed = dates(original, "complete_instances")?;
                    let skipped = dates(original, "skipped_instances")?;
                    let mut active = dates(original, "active_instances")?
                        .into_iter()
                        .filter(|date| {
                            !completed.contains(date)
                                && !skipped.contains(date)
                                && rule.occurs_on(*date)
                        })
                        .collect::<Vec<_>>();
                    if rule.occurs_on(*day)
                        && !completed.contains(day)
                        && !skipped.contains(day)
                        && !active.contains(day)
                    {
                        active.push(*day);
                    }
                    active.sort_unstable();
                    active.dedup();
                    edits.extend([
                        ("recurrence", Edit::Set(Value::String(rule.to_rrule()))),
                        (
                            "recurrence_anchor",
                            Edit::Set(Value::String("scheduled".into())),
                        ),
                        ("active_instances", date_edit(active)),
                    ]);
                    if fields::date(original, "scheduled")?.is_none() {
                        edits.push(("scheduled", Edit::Set(day_value(rule.start())?)));
                    }
                }
                None => edits.extend([
                    ("recurrence", Edit::Remove),
                    ("recurrence_anchor", Edit::Remove),
                    ("active_instances", Edit::Remove),
                ]),
            }
            edits
        }
        Command::Complete { date } => complete(original, *date)?,
        Command::Uncomplete { date } => uncomplete(original, *date)?,
        Command::Reuse(options) => reuse(original, options)?,
        Command::AppendTime {
            date,
            minutes,
            note,
        } => append_time(original, *date, *minutes, note.as_deref(), timestamp)?,
        Command::SetHabitValue { date, value } => {
            if !value.is_finite() || *value < 0.0 {
                return Err(CommandError::InvalidHabitValue);
            }
            if !matches!(text(original, "habit_type")?, Some("target" | "limit")) {
                return Err(CommandError::InvalidField("habit_type"));
            }
            let goal = fields::number(
                original
                    .value("habit_goal")
                    .ok_or(CommandError::InvalidField("habit_goal"))?,
                "habit_goal",
            )?;
            if !goal.is_finite() || goal <= 0.0 {
                return Err(CommandError::InvalidField("habit_goal"));
            }
            let mut entries = match original.value("habit_entries") {
                None | Some(Value::Null) => yaml_rust2::yaml::Hash::new(),
                Some(Value::Hash(entries)) => entries.clone(),
                _ => return Err(CommandError::InvalidField("habit_entries")),
            };
            entries.insert(string(*date), Value::from_str(&value.to_string()));
            // Numeric entries are authoritative. Compatibility completion/active
            // ledgers are retained, not rewritten as a side effect of backfill.
            vec![("habit_entries", Edit::Set(Value::Hash(entries)))]
        }
        Command::SetHabitCheck { date, completed } => {
            if !fields::strings(original, "tags")?
                .iter()
                .any(|tag| tag == "habit")
                || !matches!(text(original, "habit_type")?, None | Some("" | "check"))
            {
                return Err(CommandError::InvalidField("habit_type"));
            }
            day_value(*date)?;
            if *completed {
                complete(original, *date)?
            } else {
                let mut edits = vec![(
                    "complete_instances",
                    date_edit(
                        dates(original, "complete_instances")?
                            .into_iter()
                            .filter(|day| day != date)
                            .collect(),
                    ),
                )];
                if recurring(original)? {
                    let mut active = dates(original, "active_instances")?;
                    if !active.contains(date) {
                        active.push(*date);
                        active.sort_unstable();
                    }
                    edits.push(("active_instances", date_edit(active)));
                    let skipped = dates(original, "skipped_instances")?;
                    if skipped.contains(date) {
                        edits.push((
                            "skipped_instances",
                            date_edit(skipped.into_iter().filter(|day| day != date).collect()),
                        ));
                    }
                }
                edits
            }
        }
        Command::ClearHabitValue { date } => {
            if !fields::strings(original, "tags")?
                .iter()
                .any(|tag| tag == "habit")
                || !matches!(text(original, "habit_type")?, Some("target" | "limit"))
            {
                return Err(CommandError::InvalidField("habit_type"));
            }
            day_value(*date)?;
            let mut entries = mapping(original, "habit_entries")?;
            entries.remove(&string(*date));
            vec![("habit_entries", Edit::Set(Value::Hash(entries)))]
        }
        Command::Move {
            instance_date,
            target,
        } => move_to(original, *instance_date, *target)?,
        Command::RestoreInstance { instance_date } => {
            require_rule(original)?;
            fields::date_map(original, "rescheduled_instances")?;
            let mut moves = mapping(original, "rescheduled_instances")?;
            moves.remove(&string(*instance_date));
            vec![("rescheduled_instances", Edit::Set(Value::Hash(moves)))]
        }
        Command::LogAndFinish {
            log_date,
            completion_date,
            minutes,
            note,
        } => {
            let mut edits = append_time(original, *log_date, *minutes, note.as_deref(), timestamp)?;
            edits.extend(complete(original, *completion_date)?);
            edits
        }
        Command::MaterializeDay { day } => {
            let rule = require_rule(original)?;
            let completed = dates(original, "complete_instances")?;
            let skipped = dates(original, "skipped_instances")?;
            let moves = fields::date_map(original, "rescheduled_instances")?;
            let moved_onto = moves
                .iter()
                .any(|(original, target)| original != day && target == day);
            if !rule.occurs_on(*day)
                || completed.contains(day)
                || skipped.contains(day)
                || moved_onto
                || matches!(text(original, "status")?, Some("done" | "float"))
            {
                Vec::new()
            } else {
                let mut active = dates(original, "active_instances")?;
                if !active.contains(day) {
                    active.push(*day);
                    active.sort_unstable();
                }
                vec![("active_instances", date_edit(active))]
            }
        }
    };
    let body = match command {
        Command::Edit(edit) => edit.body.as_deref(),
        _ => None,
    };
    let candidate = original.patch(&edits, body)?;
    if candidate.raw() == original.raw() {
        return Ok(PreparedMutation {
            document: original.clone(),
            undo: None,
        });
    }
    let updated = candidate.patch(
        &[("dateModified", Edit::Set(Value::String(timestamp.into())))],
        None,
    )?;
    let undo = UndoToken {
        before: original.clone(),
        expected: updated.raw().to_owned(),
    };
    Ok(PreparedMutation {
        document: updated,
        undo: Some(undo),
    })
}

fn metadata(
    document: &Document,
    edit: &TaskEdit,
) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    let mut edits = Vec::new();
    match &edit.parent_id {
        Change::Keep => {}
        Change::Clear => edits.push(("parentId", Edit::Remove)),
        Change::Set(parent) if parent.trim().is_empty() => {
            return Err(CommandError::InvalidField("parentId"));
        }
        Change::Set(parent) => edits.push(("parentId", Edit::Set(Value::String(parent.clone())))),
    }
    for (key, change) in [("scheduled", &edit.scheduled), ("due", &edit.due)] {
        match change {
            Change::Keep => {}
            Change::Clear => edits.push((key, Edit::Remove)),
            Change::Set(date) => edits.push((key, Edit::Set(day_value(*date)?))),
        }
    }
    if let Some(floating) = edit.floating {
        edits.push((
            "status",
            Edit::Set(Value::String(
                if floating { "float" } else { "open" }.into(),
            )),
        ));
    }
    if let Some(priority) = edit.priority {
        edits.push(("priority", Edit::Set(Value::String(priority.text().into()))));
    }
    for (key, change) in [
        ("tags", &edit.tags),
        ("contexts", &edit.contexts),
        ("projects", &edit.projects),
    ] {
        let additions = match change {
            Change::Keep => continue,
            Change::Clear => Vec::new(),
            Change::Set(values) => values.clone(),
        };
        let mut values = if key == "tags" {
            fields::strings(document, "tags")?
                .into_iter()
                .filter(|tag| matches!(tag.as_str(), "task" | "habit"))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        for value in additions {
            if !value.is_empty() && !values.contains(&value) {
                values.push(value);
            }
        }
        edits.push((
            key,
            Edit::Set(Value::Array(
                values.into_iter().map(Value::String).collect(),
            )),
        ));
    }
    match &edit.start_time {
        Change::Keep => {}
        Change::Clear => edits.push(("startTime", Edit::Remove)),
        Change::Set(value) => {
            let valid = value.len() == 5
                && value.as_bytes()[2] == b':'
                && value[..2].bytes().all(|byte| byte.is_ascii_digit())
                && value[3..].bytes().all(|byte| byte.is_ascii_digit());
            if !valid
                || value[..2].parse::<u8>().unwrap_or(255) > 23
                || value[3..].parse::<u8>().unwrap_or(255) > 59
            {
                return Err(CommandError::InvalidField("startTime"));
            }
            edits.push(("startTime", Edit::Set(Value::String(value.clone()))));
        }
    }
    match edit.planned_duration {
        Change::Keep => {}
        Change::Clear => edits.push(("plannedDuration", Edit::Remove)),
        Change::Set(0) => return Err(CommandError::InvalidField("plannedDuration")),
        Change::Set(value) => {
            edits.push(("plannedDuration", Edit::Set(Value::Integer(value.into()))))
        }
    }
    Ok(edits)
}

pub(crate) fn habit_settings(
    kind: HabitKind,
    unit: Option<&str>,
    target: Option<u8>,
) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    let (kind, goal) = match kind {
        HabitKind::Check => ("check", None),
        HabitKind::Target { goal } => ("target", Some(goal)),
        HabitKind::Limit { goal } => ("limit", Some(goal)),
    };
    if goal.is_some_and(|goal| !goal.is_finite() || goal <= 0.0) {
        return Err(CommandError::InvalidField("habit_goal"));
    }
    if target.is_some_and(|days| !(1..=7).contains(&days)) {
        return Err(CommandError::InvalidField("habit_target_days"));
    }
    Ok(vec![
        ("habit_type", Edit::Set(Value::String(kind.into()))),
        (
            "habit_goal",
            goal.map_or(Edit::Remove, |goal| {
                Edit::Set(Value::from_str(&goal.to_string()))
            }),
        ),
        (
            "habit_unit",
            unit.filter(|_| goal.is_some())
                .map_or(Edit::Remove, |unit| {
                    Edit::Set(Value::String(unit.trim().into()))
                }),
        ),
        (
            "habit_target_days",
            target
                .filter(|days| *days < 7)
                .map_or(Edit::Remove, |days| Edit::Set(Value::Integer(days.into()))),
        ),
    ])
}

fn append_time(
    document: &Document,
    date: NaiveDate,
    minutes: u32,
    note: Option<&str>,
    timestamp: &str,
) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    if minutes == 0 {
        return Err(CommandError::InvalidMinutes);
    }
    let mut entries = sequence(document, "timeEntries")?;
    let mut entry = yaml_rust2::yaml::Hash::new();
    entry.insert(Value::String("date".into()), string(date));
    entry.insert(
        Value::String("minutes".into()),
        Value::Integer(minutes.into()),
    );
    if let Some(note) = note.filter(|note| !note.is_empty()) {
        entry.insert(Value::String("note".into()), Value::String(note.into()));
    }
    entry.insert(
        Value::String("createdAt".into()),
        Value::String(timestamp.into()),
    );
    entries.push(Value::Hash(entry));
    Ok(vec![("timeEntries", Edit::Set(Value::Array(entries)))])
}

fn require_rule(document: &Document) -> Result<Rule, CommandError> {
    let raw = text(document, "recurrence")?.ok_or(CommandError::InvalidField("recurrence"))?;
    Rule::parse(raw).map_err(|_| CommandError::InvalidField("recurrence"))
}

fn mapping(document: &Document, key: &'static str) -> Result<yaml_rust2::yaml::Hash, CommandError> {
    match document.value(key) {
        None | Some(Value::Null) => Ok(Default::default()),
        Some(Value::Hash(values)) => Ok(values.clone()),
        _ => Err(CommandError::InvalidField(key)),
    }
}

fn move_to(
    document: &Document,
    instance: Option<NaiveDate>,
    target: NaiveDate,
) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    let mut edits = Vec::new();
    if recurring(document)? {
        require_rule(document)?;
        if let Some(instance) = instance {
            fields::date_map(document, "rescheduled_instances")?;
            let mut moves = mapping(document, "rescheduled_instances")?;
            if target == instance {
                moves.remove(&string(instance));
            } else {
                moves.insert(string(instance), string(target));
            }
            edits.push(("rescheduled_instances", Edit::Set(Value::Hash(moves))));
            let mut active = dates(document, "active_instances")?;
            if !active.contains(&instance) {
                active.push(instance);
                active.sort_unstable();
            }
            edits.push(("active_instances", date_edit(active)));
            // Moving a resolved occurrence explicitly reopens that occurrence,
            // as in day-kot. Other completions/skips are history and stay intact.
            for key in ["complete_instances", "skipped_instances"] {
                let history = dates(document, key)?;
                if history.contains(&instance) {
                    edits.push((
                        key,
                        date_edit(
                            history
                                .into_iter()
                                .filter(|date| *date != instance)
                                .collect(),
                        ),
                    ));
                }
            }
        } else {
            // Series-level scheduling retains its rule and occurrence ledgers.
            edits.push(("scheduled", Edit::Set(string(target))));
        }
    } else {
        if instance.is_some() {
            return Err(CommandError::InvalidField("instance_date"));
        }
        edits.push(("scheduled", Edit::Set(string(target))));
    }
    if matches!(
        text(document, "status")?,
        Some("done" | "cancelled" | "float")
    ) {
        edits.push(("status", Edit::Set(Value::String("open".into()))));
    }
    Ok(edits)
}

fn complete(
    document: &Document,
    date: NaiveDate,
) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    if matches!(text(document, "habit_type")?, Some("target" | "limit")) {
        return Err(CommandError::NumericHabitRequiresValue);
    }
    let mut completed = dates(document, "complete_instances")?;
    if !completed.contains(&date) {
        completed.push(date);
    }
    completed.sort_unstable();
    completed.dedup();
    let mut edits = vec![("complete_instances", date_edit(completed))];
    if recurring(document)? {
        let active = dates(document, "active_instances")?
            .into_iter()
            .filter(|item| *item != date)
            .collect();
        edits.push(("active_instances", date_edit(active)));
        let skipped = dates(document, "skipped_instances")?;
        if skipped.contains(&date) {
            edits.push((
                "skipped_instances",
                date_edit(skipped.into_iter().filter(|item| *item != date).collect()),
            ));
        }
    } else {
        edits.push(("scheduled", Edit::Remove));
    }
    Ok(edits)
}

fn uncomplete(
    document: &Document,
    date: NaiveDate,
) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    if matches!(text(document, "habit_type")?, Some("target" | "limit")) {
        return Err(CommandError::NumericHabitRequiresValue);
    }
    let completed: Vec<_> = dates(document, "complete_instances")?
        .into_iter()
        .filter(|item| *item != date)
        .collect();
    let mut edits = vec![("complete_instances", date_edit(completed))];
    if recurring(document)? {
        let mut active = dates(document, "active_instances")?;
        if !active.contains(&date) {
            active.push(date);
            active.sort_unstable();
        }
        edits.push(("active_instances", date_edit(active)));
    } else if fields::date(document, "scheduled")?.is_none() {
        // Complete removed the schedule; reopening puts it back on that day.
        edits.push(("scheduled", Edit::Set(string(date))));
    }
    if matches!(text(document, "status")?, Some("done" | "cancelled")) {
        edits.push(("status", Edit::Set(Value::String("open".into()))));
        if document.value("completedAt").is_some() {
            edits.push(("completedAt", Edit::Remove));
        }
    }
    Ok(edits)
}

fn reuse(document: &Document, options: &Reuse) -> Result<Vec<(&'static str, Edit)>, CommandError> {
    if recurring(document)? {
        return Err(CommandError::RecurringReuse);
    }
    let mut edits = vec![(
        "status",
        Edit::Set(Value::String(
            if options.floating { "float" } else { "open" }.into(),
        )),
    )];
    if let Some(date) = options.scheduled {
        edits.push(("scheduled", Edit::Set(string(date))));
    }
    if let Some(date) = options.due {
        edits.push(("due", Edit::Set(string(date))));
    }
    for (key, additions) in [("tags", &options.tags), ("projects", &options.projects)] {
        if additions.is_empty() {
            continue;
        }
        let mut current = if key == "projects" {
            fields::projects(document)?
                .into_iter()
                .map(Value::String)
                .collect()
        } else {
            sequence(document, key)?
        };
        if current.iter().any(|item| !matches!(item, Value::String(_))) {
            return Err(CommandError::InvalidField(key));
        }
        for addition in additions {
            let value = Value::String(addition.clone());
            if !current.contains(&value) {
                current.push(value);
            }
        }
        edits.push((key, Edit::Set(Value::Array(current))));
    }
    Ok(edits)
}

fn recurring(document: &Document) -> Result<bool, CommandError> {
    Ok(text(document, "recurrence")?.is_some_and(|rule| !rule.is_empty()))
}

fn string(date: NaiveDate) -> Value {
    Value::String(date.format("%Y-%m-%d").to_string())
}

fn date_edit(dates: Vec<NaiveDate>) -> Edit {
    Edit::Set(Value::Array(dates.into_iter().map(string).collect()))
}
