//! Read-only snapshots from named source documents. No generated date is saved.
//! Existing unresolved dates remain; only the selected day may be projected from
//! its rule. Day-kot's moved-target suppression and finished-row identity apply.
use crate::document::{Document, Value};
use crate::fields::{self, FieldError};
use crate::habits::{self, DateRange, Habit, HabitError, HabitKind, HabitProjection, RangePreset};
use crate::recurrence::Rule;
use chrono::NaiveDate;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    /// Logical relative identity, not an Android content URI or absolute path.
    pub id: &'a str,
    pub filename: &'a str,
    pub document: &'a Document,
}

impl<'a> Source<'a> {
    pub fn new(filename: &'a str, document: &'a Document) -> Self {
        Self {
            id: filename,
            filename,
            document,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateGroup {
    Now,
    Past,
    Upcoming,
    Wrapped,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RowId {
    pub document_id: String,
    pub instance_date: Option<NaiveDate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRow {
    pub parent_id: Option<String>,
    pub id: RowId,
    pub filename: String,
    pub title: String,
    pub group: DateGroup,
    pub effective_date: Option<NaiveDate>,
    /// The document's deadline, for "by MM-DD" markers (day-tui, 2026-11-28).
    pub due: Option<NaiveDate>,
    /// The document's rule in the crate dialect, for edit forms (2026-12-01).
    pub recurrence: Option<String>,
    /// Someday (`status: float`), for edit forms.
    pub floating: bool,
    pub completion_date: NaiveDate,
    pub is_recurring: bool,
    pub is_moved: bool,
    pub urgency: i64,
    pub completed_on_day: bool,
    pub minutes_on_day: u64,
    pub tags: Vec<String>,
    pub contexts: Vec<String>,
    pub projects: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    InvalidDocument,
    Warning,
    ConflictCopy,
    DuplicateIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionIssue {
    pub document_id: String,
    pub filename: String,
    pub kind: IssueKind,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaySnapshot {
    pub day: NaiveDate,
    pub now: Vec<TaskRow>,
    pub past: Vec<TaskRow>,
    pub upcoming: Vec<TaskRow>,
    pub wrapped: Vec<TaskRow>,
    pub total_minutes: u64,
    pub issues: Vec<ProjectionIssue>,
}

impl DaySnapshot {
    pub fn rows(&self) -> impl Iterator<Item = &TaskRow> {
        self.now
            .iter()
            .chain(&self.past)
            .chain(&self.upcoming)
            .chain(&self.wrapped)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Open,
    Float,
    Closed,
    Unknown,
}

struct TaskData {
    parent_id: Option<String>,
    tags: Vec<String>,
    contexts: Vec<String>,
    projects: Vec<String>,
    habit: bool,
    status: Status,
    priority: i64,
    scheduled: Option<NaiveDate>,
    due: Option<NaiveDate>,
    rule: Option<Rule>,
    active: BTreeSet<NaiveDate>,
    completed: BTreeSet<NaiveDate>,
    skipped: BTreeSet<NaiveDate>,
    moves: BTreeMap<NaiveDate, NaiveDate>,
    minutes: u64,
    warnings: Vec<String>,
}

impl TaskData {
    fn read(document: &Document, day: NaiveDate) -> Result<Option<Self>, String> {
        let read = || -> Result<Option<Self>, FieldError> {
            let tags = fields::strings(document, "tags")?;
            if !tags.iter().any(|tag| tag == "task" || tag == "habit") {
                return Ok(None);
            }
            let mut warnings = Vec::new();
            let status = match fields::text(document, "status")? {
                None | Some("" | "open") => Status::Open,
                // John, 2026-11-27: cancelled work is wrapped, not open.
                Some("cancelled") => Status::Closed,
                Some("todo") => {
                    warnings
                        .push("Legacy status todo is projected as open; source retained".into());
                    Status::Open
                }
                Some("done") => Status::Closed,
                Some("float") => Status::Float,
                Some(value) => {
                    warnings.push(format!("Unknown status {value}; shown in Wrapped"));
                    Status::Unknown
                }
            };
            let priority = match fields::text(document, "priority")? {
                None | Some("" | "none") => 0,
                Some("low") => 1,
                Some("normal") => 2,
                Some("high") => 3,
                Some(value) => {
                    warnings.push(format!(
                        "Unknown priority {value}; no urgency weight applied"
                    ));
                    0
                }
            };
            // Rule errors are handled below with their specific diagnostic text.
            Ok(Some(Self {
                parent_id: fields::text(document, "parentId")?
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned),
                habit: tags.iter().any(|tag| tag == "habit"),
                tags,
                contexts: fields::strings(document, "contexts")?,
                projects: fields::projects(document)?,
                status,
                priority,
                scheduled: fields::date(document, "scheduled")?,
                due: fields::date(document, "due")?,
                rule: None,
                active: fields::dates(document, "active_instances")?
                    .into_iter()
                    .collect(),
                completed: fields::dates(document, "complete_instances")?
                    .into_iter()
                    .collect(),
                skipped: fields::dates(document, "skipped_instances")?
                    .into_iter()
                    .collect(),
                moves: fields::date_map(document, "rescheduled_instances")?,
                minutes: time_on_day(document, day)?,
                warnings,
            }))
        };
        let Some(mut task) = read().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        if let Some(raw) = fields::text(document, "recurrence")
            .map_err(|error| error.to_string())?
            .filter(|rule| !rule.is_empty())
        {
            task.rule = Some(Rule::parse(raw).map_err(|error| error.to_string())?);
        }
        Ok(Some(task))
    }

    fn effective(&self, original: NaiveDate) -> NaiveDate {
        self.moves.get(&original).copied().unwrap_or(original)
    }

    fn finished_on(&self, day: NaiveDate) -> bool {
        self.completed
            .iter()
            .any(|date| *date == day || (self.rule.is_some() && self.effective(*date) == day))
    }

    fn base_score(&self, day: NaiveDate) -> i64 {
        let next = [self.scheduled, self.due]
            .into_iter()
            .flatten()
            .filter(|date| *date >= day)
            .min();
        self.priority + next.map_or(0, |next| (10 - (next - day).num_days()).max(0))
    }

    fn fallback_group(&self, day: NaiveDate) -> DateGroup {
        match self.status {
            Status::Closed | Status::Unknown => return DateGroup::Wrapped,
            Status::Float => return DateGroup::Upcoming,
            Status::Open => {}
        }
        if self.completed.contains(&day) && (self.rule.is_some() || self.scheduled != Some(day)) {
            return DateGroup::Wrapped;
        }
        if self.rule.is_some() {
            return if self.scheduled == Some(day) && !self.skipped.contains(&day) {
                DateGroup::Now
            } else {
                DateGroup::Upcoming
            };
        }
        if self.scheduled == Some(day) || self.due == Some(day) {
            return DateGroup::Now;
        }
        for date in [self.scheduled, self.due].into_iter().flatten() {
            if date < day {
                return if self.completed.contains(&date) {
                    DateGroup::Wrapped
                } else {
                    DateGroup::Past
                };
            }
        }
        if [self.scheduled, self.due]
            .into_iter()
            .flatten()
            .any(|date| date > day)
        {
            return DateGroup::Upcoming;
        }
        DateGroup::Wrapped
    }

    fn row(
        &self,
        source: Source<'_>,
        day: NaiveDate,
        group: DateGroup,
        instance: Option<NaiveDate>,
        effective: Option<NaiveDate>,
    ) -> TaskRow {
        let urgency = if matches!(group, DateGroup::Past | DateGroup::Now) && instance.is_some() {
            self.priority + 10 + effective.map_or(0, |date| (day - date).num_days().max(0))
        } else {
            self.base_score(day)
        };
        TaskRow {
            parent_id: self.parent_id.clone(),
            id: RowId {
                document_id: source.id.into(),
                instance_date: instance,
            },
            filename: source.filename.into(),
            title: source
                .filename
                .strip_suffix(".md")
                .unwrap_or(source.filename)
                .into(),
            group,
            effective_date: effective,
            due: self.due,
            recurrence: self.rule.as_ref().map(|rule| rule.to_rrule()),
            floating: self.status == Status::Float,
            completion_date: instance.unwrap_or(day),
            is_recurring: self.rule.is_some(),
            is_moved: instance.is_some_and(|date| self.moves.contains_key(&date)),
            urgency,
            completed_on_day: instance.map_or_else(
                || self.finished_on(day),
                |date| {
                    self.completed.contains(&date) && (date == day || self.effective(date) == day)
                },
            ),
            minutes_on_day: self.minutes,
            tags: self.tags.clone(),
            contexts: self.contexts.clone(),
            projects: self.projects.clone(),
        }
    }

    fn project(&self, source: Source<'_>, day: NaiveDate) -> Vec<TaskRow> {
        if self.rule.is_none() || self.status != Status::Open {
            return vec![self.row(source, day, self.fallback_group(day), None, self.scheduled)];
        }
        let mut active = self.active.clone();
        let moved_onto_day = self
            .moves
            .iter()
            .any(|(original, target)| *original != day && *target == day);
        if moved_onto_day && !self.moves.contains_key(&day) {
            // Older clients may have materialized the rule date before the
            // move. Suppress that duplicate in the query, never by deleting data.
            active.remove(&day);
        }
        if !moved_onto_day && self.rule.as_ref().is_some_and(|rule| rule.occurs_on(day)) {
            active.insert(day);
        }
        let mut rows = Vec::new();
        for date in active {
            let effective = self.effective(date);
            if self.completed.contains(&date)
                || self.skipped.contains(&date)
                || effective > day
                || (self.scheduled.is_some_and(|date| date > day)
                    && !self.moves.contains_key(&date))
            {
                continue;
            }
            rows.push(self.row(
                source,
                day,
                if effective < day {
                    DateGroup::Past
                } else {
                    DateGroup::Now
                },
                Some(date),
                Some(effective),
            ));
        }
        for date in &self.completed {
            if *date == day || self.effective(*date) == day {
                rows.push(self.row(
                    source,
                    day,
                    DateGroup::Wrapped,
                    Some(*date),
                    Some(self.effective(*date)),
                ));
            }
        }
        if rows.is_empty() {
            rows.push(self.row(source, day, self.fallback_group(day), None, None));
        }
        rows
    }
}

/// Why a document appears on a calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarReason {
    Scheduled,
    Due,
    /// A recurring occurrence: rule date (not moved away), a move target, or a
    /// materialized active date.
    Occurrence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarEntry {
    pub parent_id: Option<String>,
    pub document_id: String,
    pub filename: String,
    pub title: String,
    /// Original occurrence date for recurring rows (identity), else None.
    pub instance_date: Option<NaiveDate>,
    pub reason: CalendarReason,
    pub completed: bool,
    pub recurring: bool,
    pub habit: bool,
    /// Minutes logged on this calendar day (the row badge), not the lifetime total.
    pub minutes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarDay {
    pub day: NaiveDate,
    pub entries: Vec<CalendarEntry>,
}

/// Longest range one calendar query may cover (a 6-week month grid plus slack).
pub const CALENDAR_MAX_DAYS: i64 = 62;

/// Read-only calendar projection over `start..=end` (B5b, 2026-11-28). It replaces
/// the TypeScript per-day rule matcher, so the calendar uses the same RRULE
/// dialect as Today. One-offs appear on their scheduled and due days. Recurring
/// documents appear on each rule date from `today` on, unless that occurrence was
/// moved away or skipped. Before `today` they appear only where history says
/// so: completed, materialized active, or a move target. A missed day is not
/// invented, matching "no backlog". Completed entries carry `completed`.
/// Unreadable documents are skipped here; Today's projection reports them.
pub fn project_calendar(
    sources: &[Source<'_>],
    start: NaiveDate,
    end: NaiveDate,
    today: NaiveDate,
) -> Result<Vec<CalendarDay>, String> {
    let span = (end - start).num_days();
    if !(0..CALENDAR_MAX_DAYS).contains(&span) {
        return Err(format!(
            "Calendar range must be 1 to {CALENDAR_MAX_DAYS} days"
        ));
    }
    let days: Vec<NaiveDate> = start.iter_days().take(span as usize + 1).collect();
    let mut out: Vec<CalendarDay> = days
        .iter()
        .map(|day| CalendarDay {
            day: *day,
            entries: Vec::new(),
        })
        .collect();
    for source in sources {
        let Ok(Some(task)) = TaskData::read(source.document, start) else {
            continue;
        };
        if task.status == Status::Float {
            continue;
        }
        let title = source
            .filename
            .strip_suffix(".md")
            .unwrap_or(source.filename)
            .to_owned();
        for (index, day) in days.iter().enumerate() {
            let minutes = time_on_day(source.document, *day).unwrap_or(0);
            let entry = |instance_date, reason, completed| CalendarEntry {
                parent_id: task
                    .parent_id
                    .as_deref()
                    .map(|parent| resolve_parent_id(sources, parent).to_owned()),
                document_id: source.id.to_owned(),
                filename: source.filename.to_owned(),
                title: title.clone(),
                instance_date,
                reason,
                completed,
                recurring: task.rule.is_some(),
                habit: task.habit,
                minutes,
            };
            let entries = &mut out[index].entries;
            if let Some(rule) = &task.rule {
                // Which original occurrences land on this day?
                let mut originals: BTreeSet<NaiveDate> = BTreeSet::new();
                let rule_day = rule.occurs_on(*day) && task.effective(*day) == *day;
                if rule_day && (*day >= today || task.completed.contains(day)) {
                    originals.insert(*day);
                }
                for (original, target) in &task.moves {
                    if target == day {
                        originals.insert(*original);
                    }
                }
                if task.active.contains(day) && task.effective(*day) == *day {
                    originals.insert(*day);
                }
                for original in originals {
                    if task.skipped.contains(&original) {
                        continue;
                    }
                    let done = task.completed.contains(&original);
                    entries.push(entry(Some(original), CalendarReason::Occurrence, done));
                }
            } else {
                let done = task.completed.contains(day);
                if task.scheduled == Some(*day) {
                    entries.push(entry(None, CalendarReason::Scheduled, done));
                } else if task.due == Some(*day) {
                    entries.push(entry(None, CalendarReason::Due, done));
                }
            }
        }
    }
    for day in &mut out {
        day.entries.sort_by(|a, b| {
            (a.completed, a.title.to_lowercase(), a.instance_date).cmp(&(
                b.completed,
                b.title.to_lowercase(),
                b.instance_date,
            ))
        });
    }
    Ok(out)
}

pub fn project_day(sources: &[Source<'_>], day: NaiveDate) -> DaySnapshot {
    let mut snapshot = DaySnapshot {
        day,
        now: Vec::new(),
        past: Vec::new(),
        upcoming: Vec::new(),
        wrapped: Vec::new(),
        total_minutes: 0,
        issues: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    for source in sources {
        if !accept_source(*source, &mut seen, &mut snapshot.issues) {
            continue;
        }
        match TaskData::read(source.document, day) {
            Ok(Some(task)) => {
                let Some(total) = snapshot.total_minutes.checked_add(task.minutes) else {
                    snapshot.issues.push(issue(
                        *source,
                        IssueKind::InvalidDocument,
                        "Day total exceeds supported minutes",
                    ));
                    continue;
                };
                snapshot.total_minutes = total;
                for warning in &task.warnings {
                    snapshot
                        .issues
                        .push(issue(*source, IssueKind::Warning, warning));
                }
                if task.habit {
                    continue;
                }
                for mut row in task.project(*source, day) {
                    row.parent_id = row
                        .parent_id
                        .as_deref()
                        .map(|parent| resolve_parent_id(sources, parent).to_owned());
                    match row.group {
                        DateGroup::Now => snapshot.now.push(row),
                        DateGroup::Past => snapshot.past.push(row),
                        DateGroup::Upcoming => snapshot.upcoming.push(row),
                        DateGroup::Wrapped => snapshot.wrapped.push(row),
                    }
                }
            }
            Ok(None) => {}
            Err(error) => snapshot
                .issues
                .push(issue(*source, IssueKind::InvalidDocument, &error)),
        }
    }
    for group in [
        &mut snapshot.now,
        &mut snapshot.past,
        &mut snapshot.upcoming,
        &mut snapshot.wrapped,
    ] {
        group.sort_by(|a, b| {
            let done_first =
                |row: &TaskRow| row.group == DateGroup::Wrapped && row.completed_on_day;
            done_first(b)
                .cmp(&done_first(a))
                .then_with(|| b.urgency.cmp(&a.urgency))
                .then_with(|| a.effective_date.cmp(&b.effective_date))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    snapshot
}

#[derive(Clone, Debug, PartialEq)]
pub struct HabitRow {
    pub document_id: String,
    pub filename: String,
    pub title: String,
    pub kind: HabitKind,
    pub unit: Option<String>,
    pub target_days_per_week: Option<u8>,
    pub projection: HabitProjection,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HabitsSnapshot {
    pub day: NaiveDate,
    pub range: DateRange,
    pub rows: Vec<HabitRow>,
    pub overall_rate: f64,
    pub issues: Vec<ProjectionIssue>,
}

/// Resolve a habit directly from retained frontmatter, without a second client
/// implementation of numeric truth or RRULE DTSTART interpretation.
pub fn read_habit(document: &Document) -> Result<Habit, String> {
    let read = || -> Result<Habit, FieldError> {
        let kind = match fields::text(document, "habit_type")? {
            None | Some("" | "check") => HabitKind::Check,
            Some(kind @ ("target" | "limit")) => {
                let goal = fields::number(
                    document
                        .value("habit_goal")
                        .ok_or(FieldError("habit_goal"))?,
                    "habit_goal",
                )?;
                if kind == "target" {
                    HabitKind::Target { goal }
                } else {
                    HabitKind::Limit { goal }
                }
            }
            _ => return Err(FieldError("habit_type")),
        };
        let target_days_per_week = match document.value("habit_target_days") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let value = fields::number(value, "habit_target_days")?;
                if value.fract() != 0.0 || !(1.0..=7.0).contains(&value) {
                    return Err(FieldError("habit_target_days"));
                }
                Some(value as u8)
            }
        };
        let habit_entries = match document.value("habit_entries") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Hash(entries)) => entries
                .iter()
                .map(|(date, value)| {
                    let Value::String(date) = date else {
                        return Err(FieldError("habit_entries"));
                    };
                    Ok((
                        habits::parse_day(date).map_err(|_| FieldError("habit_entries"))?,
                        fields::number(value, "habit_entries")?,
                    ))
                })
                .collect::<Result<_, _>>()?,
            _ => return Err(FieldError("habit_entries")),
        };
        Ok(Habit {
            kind,
            recurring: false,
            starts_on: None,
            target_days_per_week,
            complete_instances: fields::dates(document, "complete_instances")?
                .into_iter()
                .collect(),
            habit_entries,
        })
    };
    let mut habit = read().map_err(|error| error.to_string())?;
    if let Some(raw) = fields::text(document, "recurrence")
        .map_err(|error| error.to_string())?
        .filter(|rule| !rule.is_empty())
    {
        let rule = Rule::parse(raw).map_err(|error| error.to_string())?;
        habit.recurring = true;
        habit.starts_on = Some(rule.start());
    }
    Ok(habit)
}

pub fn project_habits(
    sources: &[Source<'_>],
    day: NaiveDate,
    today: NaiveDate,
    preset: RangePreset,
) -> Result<HabitsSnapshot, HabitError> {
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();
    let mut valid = Vec::new();
    let validation_range = DateRange::new(today, today)?;
    for source in sources {
        if !accept_source(*source, &mut seen, &mut issues) {
            continue;
        }
        let read = || -> Result<Option<(Habit, Option<String>)>, String> {
            if !fields::strings(source.document, "tags")
                .map_err(|error| error.to_string())?
                .iter()
                .any(|tag| tag == "habit")
            {
                return Ok(None);
            }
            let habit = read_habit(source.document)?;
            habit
                .project(day, validation_range)
                .map_err(|error| error.to_string())?;
            let unit = fields::text(source.document, "habit_unit")
                .map_err(|error| error.to_string())?
                .map(str::to_owned);
            Ok(Some((habit, unit)))
        };
        match read() {
            Ok(Some((habit, unit))) => valid.push((*source, habit, unit)),
            Ok(None) => {}
            Err(error) => issues.push(issue(*source, IssueKind::InvalidDocument, &error)),
        }
    }
    let habits: Vec<_> = valid.iter().map(|(_, habit, _)| habit.clone()).collect();
    let range = habits::range_for(preset, today, &habits)?;
    let mut rows = Vec::new();
    for (source, habit, unit) in valid {
        rows.push(HabitRow {
            document_id: source.id.into(),
            filename: source.filename.into(),
            title: source
                .filename
                .strip_suffix(".md")
                .unwrap_or(source.filename)
                .into(),
            kind: habit.kind,
            unit,
            target_days_per_week: habit.target_days_per_week,
            projection: habit.project(day, range)?,
        });
    }
    rows.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.document_id.cmp(&b.document_id))
    });
    let projections: Vec<_> = rows.iter().map(|row| row.projection).collect();
    Ok(HabitsSnapshot {
        day,
        range,
        rows,
        overall_rate: habits::overall_rate(&projections),
        issues,
    })
}

pub(crate) fn time_on_day(document: &Document, day: NaiveDate) -> Result<u64, FieldError> {
    let mut total = 0_u64;
    for value in fields::sequence(document, "timeEntries")? {
        let Value::Hash(entry) = value else {
            return Err(FieldError("timeEntries"));
        };
        let Value::String(date) = entry
            .get(&Value::String("date".into()))
            .ok_or(FieldError("timeEntries.date"))?
        else {
            return Err(FieldError("timeEntries.date"));
        };
        let date = habits::parse_day(date).map_err(|_| FieldError("timeEntries.date"))?;
        let minutes = entry
            .get(&Value::String("minutes".into()))
            .ok_or(FieldError("timeEntries.minutes"))?;
        let minutes = match minutes {
            Value::Integer(value) if *value >= 0 => *value as u64,
            _ => {
                let value = fields::number(minutes, "timeEntries.minutes")?;
                if value < 0.0 || value.fract() != 0.0 || value >= u64::MAX as f64 {
                    return Err(FieldError("timeEntries.minutes"));
                }
                value as u64
            }
        };
        if date == day {
            total = total
                .checked_add(minutes)
                .ok_or(FieldError("timeEntries.minutes"))?;
        }
    }
    Ok(total)
}

fn issue(source: Source<'_>, kind: IssueKind, message: &str) -> ProjectionIssue {
    ProjectionIssue {
        document_id: source.id.into(),
        filename: source.filename.into(),
        kind,
        message: message.into(),
    }
}

fn accept_source<'a>(
    source: Source<'a>,
    seen: &mut BTreeSet<&'a str>,
    issues: &mut Vec<ProjectionIssue>,
) -> bool {
    if source.filename.contains(".sync-conflict-") {
        issues.push(issue(
            source,
            IssueKind::ConflictCopy,
            "Syncthing conflict copy excluded; source retained",
        ));
        return false;
    }
    if !seen.insert(source.id) {
        issues.push(issue(
            source,
            IssueKind::DuplicateIdentity,
            "Duplicate logical document identity excluded",
        ));
        return false;
    }
    true
}

/// The old Svelte store derived task IDs from a JavaScript UTF-16 filename hash.
/// Read those links without rewriting files; new links use storage logical IDs.
pub(crate) fn legacy_task_id(filename: &str) -> String {
    let hash = filename.encode_utf16().fold(0_i32, |hash, ch| {
        hash.wrapping_mul(31).wrapping_add(i32::from(ch))
    });
    format!("md-{:08x}", hash.unsigned_abs())
}

fn resolve_parent_id<'a>(sources: &'a [Source<'_>], parent: &'a str) -> &'a str {
    if let Some(source) = sources.iter().find(|source| source.id == parent) {
        return source.id;
    }
    sources
        .iter()
        .find(|source| source.filename == parent || legacy_task_id(source.filename) == parent)
        .map_or(parent, |source| source.id)
}
