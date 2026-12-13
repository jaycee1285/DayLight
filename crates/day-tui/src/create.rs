//! The New task (`a` on Today) and New habit (`a` on Habits) dialogs. They only
//! collect fields and build a protocol request; the engine parses labels,
//! validates the rule and decides Created vs Reused. Nothing is written before
//! Enter, and a refused request leaves the dialog open with the error inline.
use crate::app::App;
use crate::dates::day_name;
use crate::engine::{HabitKind, HabitRow, Row};
use crate::field;
use crate::prompt::{Picker, Prompt, picker_lines};
use crate::suggest::{self, Catalog, TitleKind};
use crate::theme;
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use daylight_core::creation::parse_capture_labels;
use ratatui::text::{Line, Span};
use serde_json::{Value, json};

// ---------------------------------------------------------------- the rule

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    None,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    const ALL: [Repeat; 5] = [
        Repeat::None,
        Repeat::Daily,
        Repeat::Weekly,
        Repeat::Monthly,
        Repeat::Yearly,
    ];
    fn label(self) -> &'static str {
        match self {
            Repeat::None => "None",
            Repeat::Daily => "Daily",
            Repeat::Weekly => "Weekly",
            Repeat::Monthly => "Monthly",
            Repeat::Yearly => "Yearly",
        }
    }
    fn unit(self) -> &'static str {
        match self {
            Repeat::None => "",
            Repeat::Daily => "day",
            Repeat::Weekly => "week",
            Repeat::Monthly => "month",
            Repeat::Yearly => "year",
        }
    }
}

const WEEKDAYS: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];
const DAY_CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
const DAY_SHORT: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

/// What the form can show of a repeat rule. Equality is semantic: `days` is
/// sorted Monday first and empty unless Weekly, `month_day` is 0 unless Monthly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleParts {
    pub start: NaiveDate,
    pub repeat: Repeat,
    pub every: u32,
    pub days: Vec<Weekday>,
    pub month_day: u32,
}

impl RuleParts {
    pub fn new(
        start: NaiveDate,
        repeat: Repeat,
        every: u32,
        days: &[Weekday],
        month_day: u32,
    ) -> RuleParts {
        let mut days: Vec<Weekday> = if repeat == Repeat::Weekly {
            days.to_vec()
        } else {
            Vec::new()
        };
        days.sort_by_key(|day| day.num_days_from_monday());
        days.dedup();
        RuleParts {
            start,
            repeat,
            every,
            days,
            month_day: if repeat == Repeat::Monthly {
                month_day
            } else {
                0
            },
        }
    }
}

/// The one place an RRULE string is built, in the crate dialect
/// `DTSTART:YYYYMMDD;FREQ=...[;INTERVAL=n][;BYDAY=..][;BYMONTHDAY=n]`.
/// `days` only matters for Weekly (it must not be empty there); `month_day`
/// (1-31) only for Monthly. `None` for Repeat::None.
pub fn build_rrule(
    start: NaiveDate,
    repeat: Repeat,
    every: u32,
    days: &[Weekday],
    month_day: u32,
) -> Option<String> {
    let freq = match repeat {
        Repeat::None => return None,
        Repeat::Daily => "DAILY",
        Repeat::Weekly => "WEEKLY",
        Repeat::Monthly => "MONTHLY",
        Repeat::Yearly => "YEARLY",
    };
    let mut rule = format!("DTSTART:{};FREQ={freq}", start.format("%Y%m%d"));
    if every > 1 {
        rule.push_str(&format!(";INTERVAL={every}"));
    }
    match repeat {
        Repeat::Weekly => {
            let codes: Vec<&str> = RuleParts::new(start, repeat, every, days, month_day)
                .days
                .iter()
                .map(|day| DAY_CODES[day.num_days_from_monday() as usize])
                .collect();
            rule.push_str(&format!(";BYDAY={}", codes.join(",")));
        }
        Repeat::Monthly => rule.push_str(&format!(";BYMONTHDAY={month_day}")),
        _ => {}
    }
    Some(rule)
}

/// Read a rule the form can show. DTSTART comes first; the other keys may come
/// in any order and BYDAY in any day order (the crate and old files differ).
/// Anything the form cannot show (UNTIL, COUNT, BYDAY ordinals, an INTERVAL of
/// 1, a repeated or misplaced key, BYDAY off Weekly, no BYMONTHDAY on Monthly)
/// is `None`: it stays a custom rule and is never half-understood or rewritten.
pub fn parse_rrule(rule: &str) -> Option<RuleParts> {
    let mut parts = rule.split(';');
    let start =
        NaiveDate::parse_from_str(parts.next()?.strip_prefix("DTSTART:")?, "%Y%m%d").ok()?;
    let (mut repeat, mut every, mut days, mut month_day) = (None, None, None, None);
    for part in parts {
        if let Some(freq) = part.strip_prefix("FREQ=") {
            let found = match freq {
                "DAILY" => Repeat::Daily,
                "WEEKLY" => Repeat::Weekly,
                "MONTHLY" => Repeat::Monthly,
                "YEARLY" => Repeat::Yearly,
                _ => return None,
            };
            if repeat.replace(found).is_some() {
                return None;
            }
        } else if let Some(count) = part.strip_prefix("INTERVAL=") {
            if every.replace(count.parse::<u32>().ok()?).is_some() {
                return None;
            }
        } else if let Some(list) = part.strip_prefix("BYDAY=") {
            let mut found = Vec::new();
            for code in list.split(',') {
                let at = DAY_CODES.iter().position(|known| *known == code)?;
                found.push(WEEKDAYS[at]);
            }
            if days.replace(found).is_some() {
                return None;
            }
        } else {
            let day = part.strip_prefix("BYMONTHDAY=")?;
            if month_day.replace(day.parse::<u32>().ok()?).is_some() {
                return None;
            }
        }
    }
    let repeat = repeat?;
    let every = every.unwrap_or(1);
    if !(1..=99).contains(&every) || (every == 1 && rule.contains("INTERVAL=")) {
        return None;
    }
    let shown = match repeat {
        Repeat::Weekly => days.as_ref().is_some_and(|d| !d.is_empty()) && month_day.is_none(),
        Repeat::Monthly => days.is_none() && month_day.is_some_and(|d| (1..=31).contains(&d)),
        _ => days.is_none() && month_day.is_none(),
    };
    shown.then(|| {
        RuleParts::new(
            start,
            repeat,
            every,
            &days.unwrap_or_default(),
            month_day.unwrap_or(0),
        )
    })
}

// ---------------------------------------------------------------- task form

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Today,
    Tomorrow,
    Pick,
    Someday,
    Yesterday,
}

impl When {
    const ALL: [When; 5] = [
        When::Today,
        When::Tomorrow,
        When::Pick,
        When::Someday,
        When::Yesterday,
    ];
    fn label(self) -> &'static str {
        match self {
            When::Today => "Today",
            When::Tomorrow => "Tomorrow",
            When::Pick => "Date Picker",
            When::Someday => "Float",
            When::Yesterday => "Yesterday",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskField {
    Title,
    When,
    Repeat,
    Every,
    MonthDay,
    Days,
    Labels,
    /// Edit only: the `Delete task` line.
    Delete,
}

/// What an edit form was opened from; Enter sends only what differs from it.
#[derive(Clone, Debug)]
pub struct EditTask {
    pub id: String,
    pub title: String,
    parent_id: Option<String>,
    /// (floating, scheduled/effective day) as the row had them.
    when_key: (bool, Option<NaiveDate>),
    rule: Option<String>,
    /// The rule as the form read it; `None` when there was none or it is custom.
    parts: Option<RuleParts>,
    tags: Vec<String>,
    projects: Vec<String>,
    contexts: Vec<String>,
}

/// Role tags stay with the file; the Labels field shows the rest.
fn labels_text(row: &Row) -> String {
    let tags = row
        .tags
        .iter()
        .filter(|tag| !suggest::is_role_tag(tag))
        .cloned();
    let projects = row.projects.iter().map(|name| format!("+{name}"));
    let contexts = row.contexts.iter().map(|name| format!("@{name}"));
    tags.chain(projects)
        .chain(contexts)
        .collect::<Vec<_>>()
        .join(" ")
}

fn sorted(list: &[String]) -> Vec<String> {
    let mut list = list.to_vec();
    list.sort();
    list
}

#[derive(Clone, Debug)]
pub struct TaskForm {
    pub title: String,
    pub parent_id: Option<String>,
    pub parent_picker: Option<crate::parents::ParentPicker>,
    parent_chosen: bool,
    pub when: When,
    pub picked: Option<NaiveDate>,
    /// Open while the month/day picker is on screen.
    pub picker: Option<Picker>,
    pub repeat: Repeat,
    pub every: u32,
    /// Weekly day toggles, Monday first. Until touched, only the start weekday.
    days: [bool; 7],
    days_touched: bool,
    day_cursor: usize,
    /// Monthly day of the month. Until touched, the start date's day.
    month_day: u32,
    month_day_touched: bool,
    /// The last key was a digit typed into Day of month.
    month_typing: bool,
    pub labels: String,
    /// Keep inherited multiword labels intact until the user edits the field.
    inherited_labels: Option<(String, Vec<String>, Vec<String>)>,
    pub focus: TaskField,
    pub error: Option<String>,
    today: NaiveDate,
    /// Known titles and labels, for the suggestion lists.
    catalog: Catalog,
    /// `Some` when this is the Edit form.
    pub edit: Option<EditTask>,
    /// The repeat rule's own DTSTART, until the When choice is changed.
    rule_start: Option<NaiveDate>,
    /// A rule the form cannot show: kept as is, never rewritten.
    custom_rule: Option<String>,
    when_touched: bool,
    /// The highlighted suggestion while the cursor is inside the list.
    list: Option<usize>,
    /// Set after a pick so the list does not pop straight back up.
    title_hidden: bool,
    /// Caret in the focused text field (`None` = end).
    caret: Option<usize>,
    confirm_delete: bool,
}

impl TaskForm {
    /// The When choice starts on the viewed day.
    pub fn new(viewed: NaiveDate, today: NaiveDate, catalog: Catalog) -> TaskForm {
        let (when, picked) = if viewed == today {
            (When::Today, None)
        } else if viewed == today + Duration::days(1) {
            (When::Tomorrow, None)
        } else if viewed == today - Duration::days(1) {
            (When::Yesterday, None)
        } else {
            (When::Pick, Some(viewed))
        };
        TaskForm {
            title: String::new(),
            parent_id: None,
            parent_picker: None,
            parent_chosen: false,
            when,
            picked,
            picker: None,
            repeat: Repeat::None,
            every: 1,
            days: [false; 7],
            days_touched: false,
            day_cursor: 0,
            month_day: 1,
            month_day_touched: false,
            month_typing: false,
            labels: String::new(),
            inherited_labels: None,
            focus: TaskField::Title,
            error: None,
            today,
            catalog,
            edit: None,
            rule_start: None,
            custom_rule: None,
            when_touched: false,
            list: None,
            title_hidden: false,
            caret: None,
            confirm_delete: false,
        }
    }

    /// The Edit form, filled from a Today row.
    pub fn from_row(row: &Row, today: NaiveDate, catalog: Catalog) -> TaskForm {
        let day = row
            .effective_date
            .as_deref()
            .and_then(|iso| NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok());
        let mut form = TaskForm::new(today, today, catalog);
        (form.when, form.picked) = match day {
            None => (When::Someday, None),
            Some(day) if day == today => (When::Today, None),
            Some(day) if day == today + Duration::days(1) => (When::Tomorrow, None),
            Some(day) if day == today - Duration::days(1) => (When::Yesterday, None),
            Some(day) => (When::Pick, Some(day)),
        };
        if row.floating {
            form.when = When::Someday;
        }
        form.parent_id = row.parent_id.clone();
        form.title = row.title.clone();
        form.labels = labels_text(row);
        let mut parts = None;
        if let Some(rule) = &row.recurrence {
            match parse_rrule(rule) {
                Some(found) => {
                    form.repeat = found.repeat;
                    form.every = found.every;
                    form.rule_start = Some(found.start);
                    if found.repeat == Repeat::Weekly {
                        form.days = std::array::from_fn(|i| found.days.contains(&WEEKDAYS[i]));
                        form.days_touched = true;
                        form.day_cursor = found
                            .days
                            .first()
                            .map_or(0, |d| d.num_days_from_monday() as usize);
                    }
                    if found.repeat == Repeat::Monthly {
                        form.month_day = found.month_day;
                        form.month_day_touched = true;
                    }
                    parts = Some(found);
                }
                None => form.custom_rule = Some(rule.clone()),
            }
        }
        form.edit = Some(EditTask {
            id: row.id.clone(),
            title: row.title.clone(),
            parent_id: row.parent_id.clone(),
            when_key: (row.floating, day),
            rule: row.recurrence.clone(),
            parts,
            tags: row
                .tags
                .iter()
                .filter(|tag| !suggest::is_role_tag(tag))
                .cloned()
                .collect(),
            projects: row.projects.clone(),
            contexts: row.contexts.clone(),
        });
        form
    }

    fn own_id(&self) -> Option<&str> {
        self.edit.as_ref().map(|edit| edit.id.as_str())
    }

    /// The day a repeat starts on: its own DTSTART until When is changed.
    fn rule_day(&self) -> Option<NaiveDate> {
        self.start().map(|day| self.rule_start.unwrap_or(day))
    }

    /// The date the task starts on; `None` for Someday.
    pub fn start(&self) -> Option<NaiveDate> {
        match self.when {
            When::Today => Some(self.today),
            When::Tomorrow => Some(self.today + Duration::days(1)),
            When::Pick => Some(self.picked.unwrap_or(self.today)),
            When::Someday => None,
            When::Yesterday => Some(self.today - Duration::days(1)),
        }
    }

    /// Chosen weekdays; the start date's weekday until the user touches them.
    pub fn weekdays(&self) -> Vec<Weekday> {
        if self.days_touched {
            WEEKDAYS
                .iter()
                .zip(self.days)
                .filter_map(|(day, on)| on.then_some(*day))
                .collect()
        } else {
            self.rule_day()
                .map(|start| start.weekday())
                .into_iter()
                .collect()
        }
    }

    /// The day of the month a Monthly repeat lands on; the start date's day
    /// until the user sets it.
    pub fn month_day(&self) -> u32 {
        if self.month_day_touched {
            self.month_day
        } else {
            self.rule_day().map_or(1, |start| start.day())
        }
    }

    fn set_month_day(&mut self, day: u32) {
        self.month_day = day.clamp(1, 31);
        self.month_day_touched = true;
    }

    fn bump_month_day(&mut self, up: bool) {
        let now = self.month_day();
        self.set_month_day(if up { now + 1 } else { now.saturating_sub(1) });
    }

    /// Digits typed into Day of month: a second digit follows the first (17).
    fn type_month_digit(&mut self, digit: u32) {
        let now = self.month_day();
        let joined = now * 10 + digit;
        if self.month_typing && joined <= 31 {
            self.set_month_day(joined);
        } else if digit > 0 {
            self.set_month_day(digit);
        }
        self.month_typing = true;
    }

    fn day_on(&self, index: usize) -> bool {
        self.weekdays().contains(&WEEKDAYS[index])
    }

    fn toggle_day(&mut self, index: usize) {
        if !self.days_touched {
            self.days = std::array::from_fn(|i| self.day_on(i));
            self.days_touched = true;
        }
        self.days[index] = !self.days[index];
        self.day_cursor = index;
    }

    fn fields(&self) -> Vec<TaskField> {
        let mut fields = vec![TaskField::Title, TaskField::When];
        if self.custom_rule.is_none() {
            fields.push(TaskField::Repeat);
            if self.repeat != Repeat::None {
                fields.push(TaskField::Every);
            }
            if self.repeat == Repeat::Weekly {
                fields.push(TaskField::Days);
            }
            if self.repeat == Repeat::Monthly {
                fields.push(TaskField::MonthDay);
            }
        }
        fields.push(TaskField::Labels);
        if self.edit.is_some() {
            fields.push(TaskField::Delete);
        }
        fields
    }

    fn move_focus(&mut self, delta: isize) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(fields.len() as isize) as usize;
        self.focus = fields[next];
        self.caret = None;
        self.list = None;
    }

    /// The rule for the chosen repeat, or why there is none.
    fn rule(&self) -> Result<Option<String>, String> {
        if self.repeat == Repeat::None {
            return Ok(None);
        }
        let Some(start) = self.rule_day() else {
            return Err("Float tasks cannot repeat: a repeat needs a start date".into());
        };
        let days = self.weekdays();
        if self.repeat == Repeat::Weekly && days.is_empty() {
            return Err("Pick at least one weekday".into());
        }
        Ok(build_rrule(
            start,
            self.repeat,
            self.every,
            &days,
            self.month_day(),
        ))
    }

    /// The repeat as the form now has it, for comparing with what it opened with.
    fn parts(&self) -> Option<RuleParts> {
        if self.repeat == Repeat::None {
            return None;
        }
        Some(RuleParts::new(
            self.rule_day()?,
            self.repeat,
            self.every,
            &self.weekdays(),
            self.month_day(),
        ))
    }

    fn preview(&self) -> String {
        let when = match self.start() {
            Some(day) => day_name(day, self.today),
            None => "Someday (no date)".to_owned(),
        };
        if self.custom_rule.is_some() {
            return format!("→ {when}; repeat: custom rule, unchanged");
        }
        if self.repeat == Repeat::None {
            return format!("→ One-off, {when}");
        }
        let Some(start) = self.rule_day() else {
            return "→ Someday cannot repeat".into();
        };
        let unit = self.repeat.unit();
        let mut text = if self.every > 1 {
            format!("→ Repeats every {} {unit}s", self.every)
        } else if self.repeat == Repeat::Monthly {
            "→ Repeats monthly".to_owned()
        } else {
            format!("→ Repeats every {unit}")
        };
        match self.repeat {
            Repeat::Weekly => {
                let names: Vec<String> =
                    self.weekdays().iter().map(|day| day.to_string()).collect();
                if names.is_empty() {
                    return "→ Pick at least one weekday".into();
                }
                text.push_str(&format!(" on {}", names.join(", ")));
            }
            Repeat::Monthly => text.push_str(&format!(" on the {}", ordinal(self.month_day()))),
            _ => {}
        }
        text.push_str(&format!(" starting {}", day_name(start, self.today)));
        text
    }

    /// Cycle When; Pick opens the picker, Someday clears any repeat.
    fn cycle_when(&mut self, forward: bool) {
        let at = When::ALL.iter().position(|w| *w == self.when).unwrap_or(0);
        let next = (at + if forward { 1 } else { When::ALL.len() - 1 }) % When::ALL.len();
        self.when = When::ALL[next];
        self.when_touched = true;
        self.rule_start = None;
        match self.when {
            When::Pick => {
                self.picker = Some(Picker::at(self.picked.unwrap_or(self.today)));
            }
            When::Someday if self.custom_rule.is_none() => self.repeat = Repeat::None,
            _ => {}
        }
    }

    fn cycle_repeat(&mut self, forward: bool) {
        if self.when == When::Someday {
            return;
        }
        let at = Repeat::ALL
            .iter()
            .position(|r| *r == self.repeat)
            .unwrap_or(0);
        let next = (at + if forward { 1 } else { 4 }) % 5;
        self.repeat = Repeat::ALL[next];
    }
}

/// One line in a suggestion list.
struct Suggestion {
    /// What a pick puts into the field.
    text: String,
    note: String,
}

impl TaskForm {
    /// The list under the focused field: titles under Title, labels under Labels.
    fn suggestions(&self) -> Vec<Suggestion> {
        match self.focus {
            TaskField::Title if !self.title_hidden => self
                .catalog
                .title_matches(&self.title, self.own_id())
                .into_iter()
                .map(|entry| Suggestion {
                    text: entry.title.clone(),
                    note: match entry.kind {
                        TitleKind::OneOff => String::new(),
                        TitleKind::Taken => "repeating".to_owned(),
                    },
                })
                .collect(),
            TaskField::Labels => self
                .catalog
                .label_matches(suggest::current_word(&self.labels))
                .into_iter()
                .map(|label| Suggestion {
                    text: label.word(),
                    note: format!("({})", label.count),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Shown under Title when the typed text is exactly an existing title.
    fn title_hint(&self) -> Option<&'static str> {
        let entry = self.catalog.exact_title(&self.title, self.own_id())?;
        Some(match (self.edit.is_some(), entry.kind) {
            (true, _) => "taken: another task already has this title (rename is refused)",
            (false, TitleKind::OneOff) => "exists: will be reused (history kept)",
            (false, TitleKind::Taken) => "taken by a repeating task/habit",
        })
    }
}

/// `a` on Today: the New task dialog, starting on the viewed day.
pub fn open_task(app: &mut App) {
    let mut form = TaskForm::new(app.today.day, app.clock.today(), app.catalog());
    if app.today.float_open {
        form.when = When::Someday;
    }
    app.prompt = Some(Prompt::NewTask(Box::new(form)));
}

/// `e` on a Today row: the same form, filled from the row.
pub fn open_edit_task(app: &mut App) {
    let Some(row) = app.today.selected_row().cloned() else {
        return;
    };
    let form = TaskForm::from_row(&row, app.clock.today(), app.catalog());
    app.prompt = Some(Prompt::NewTask(Box::new(form)));
}

/// `A` adds a child to the selected task, using the same task editor.
pub fn open_subtask(app: &mut App) {
    let Some(parent) = app.today.selected_row().cloned() else {
        return;
    };
    let day = parent
        .effective_date
        .as_deref()
        .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
        .unwrap_or(app.today.day);
    let mut form = TaskForm::new(day, app.clock.today(), app.catalog());
    form.parent_id = Some(parent.id.clone());
    form.parent_chosen = true;
    form.labels = parent
        .projects
        .iter()
        .map(|project| format!("+{project}"))
        .chain(parent.contexts.iter().map(|context| format!("@{context}")))
        .collect::<Vec<_>>()
        .join(" ");
    form.inherited_labels = Some((
        form.labels.clone(),
        parent.projects.clone(),
        parent.contexts.clone(),
    ));
    if parent.floating {
        form.when = When::Someday;
    }
    app.today.open_task_tree(&parent.id);
    app.prompt = Some(Prompt::NewTask(Box::new(form)));
}

/// `+` on a row starts an edit with its parent chooser open.
pub fn open_parent(app: &mut App) {
    let Some(row) = app.today.selected_row().cloned() else {
        return;
    };
    let mut form = TaskForm::from_row(&row, app.clock.today(), app.catalog());
    form.parent_picker = Some(crate::parents::ParentPicker::new(app, Some(&row.id)));
    app.prompt = Some(Prompt::NewTask(Box::new(form)));
}

fn open_parent_picker(app: &App, form: &mut TaskForm) {
    form.list = None;
    let own = form.own_id().or_else(|| {
        form.catalog
            .exact_title(&form.title, None)
            .map(|entry| entry.id.as_str())
    });
    form.parent_picker = Some(crate::parents::ParentPicker::new(app, own));
}

fn marker_at_caret(text: &str, caret: Option<usize>) -> bool {
    let at = caret
        .unwrap_or_else(|| text.chars().count())
        .min(text.chars().count());
    at == 0 || text.chars().nth(at - 1).is_some_and(char::is_whitespace)
}

pub fn handle_task(app: &mut App, mut form: Box<TaskForm>, key: KeyEvent) -> bool {
    if let Some(mut picker) = form.parent_picker.take() {
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Enter => {
                form.parent_id = picker.selected();
                form.parent_chosen = true;
            }
            KeyCode::Up => {
                picker.step(false);
                form.parent_picker = Some(picker);
            }
            KeyCode::Down => {
                picker.step(true);
                form.parent_picker = Some(picker);
            }
            _ => {
                let handled = picker.type_key(key);
                form.parent_picker = Some(picker);
                app.prompt = Some(Prompt::NewTask(form));
                return handled;
            }
        }
        app.prompt = Some(Prompt::NewTask(form));
        return true;
    }

    if let Some(picker) = form.picker.as_mut() {
        match key.code {
            KeyCode::Esc => {
                form.picker = None;
                if form.picked.is_none() {
                    form.when = When::Today;
                }
            }
            KeyCode::Enter => {
                form.picked = Some(picker.date());
                form.picker = None;
                form.when_touched = true;
                form.rule_start = None;
            }
            KeyCode::Right | KeyCode::Tab => picker.switch(),
            KeyCode::Left | KeyCode::BackTab => picker.switch_back(),
            KeyCode::Up => picker.bump(true),
            KeyCode::Down => picker.bump(false),
            KeyCode::Char(ch) if ch.is_ascii_digit() => picker.digit(ch.to_digit(10).unwrap_or(0)),
            _ => {
                app.prompt = Some(Prompt::NewTask(form));
                return false;
            }
        }
        app.prompt = Some(Prompt::NewTask(form));
        return true;
    }
    if form.confirm_delete {
        return handle_task_delete(app, form, key);
    }
    if key.code == KeyCode::Char('d') && key.modifiers.contains(KeyModifiers::CONTROL) {
        let editing = form.edit.is_some();
        form.confirm_delete = editing;
        app.prompt = Some(Prompt::NewTask(form));
        return editing;
    }
    let marker = key.code == KeyCode::Char('+')
        && !key.modifiers.contains(KeyModifiers::CONTROL)
        && match form.focus {
            TaskField::Title => marker_at_caret(&form.title, form.caret),
            TaskField::Labels => marker_at_caret(&form.labels, form.caret),
            _ => false,
        };
    if marker {
        open_parent_picker(app, &mut form);
        app.prompt = Some(Prompt::NewTask(form));
        return true;
    }
    if let Some(at) = form.list {
        return handle_list(app, form, at, key);
    }
    let focus = form.focus;
    let typing = std::mem::take(&mut form.month_typing);
    let mut handled = true;
    match key.code {
        KeyCode::Esc => {
            app.info("Cancelled, nothing written");
            return true;
        }
        KeyCode::Enter if focus == TaskField::Delete => form.confirm_delete = true,
        KeyCode::Enter => return submit_task(app, form),
        KeyCode::Tab => form.move_focus(1),
        KeyCode::BackTab => form.move_focus(-1),
        KeyCode::Down if !form.suggestions().is_empty() => form.list = Some(0),
        KeyCode::Up if focus == TaskField::Every => form.every = (form.every + 1).min(99),
        KeyCode::Down if focus == TaskField::Every => form.every = (form.every - 1).max(1),
        KeyCode::Up if focus == TaskField::MonthDay => form.bump_month_day(true),
        KeyCode::Down if focus == TaskField::MonthDay => form.bump_month_day(false),
        KeyCode::Up => form.move_focus(-1),
        KeyCode::Down => form.move_focus(1),
        KeyCode::Left | KeyCode::Right => {
            let forward = key.code == KeyCode::Right;
            match focus {
                TaskField::When => form.cycle_when(forward),
                TaskField::Repeat => form.cycle_repeat(forward),
                TaskField::Every => {
                    form.every = if forward {
                        (form.every + 1).min(99)
                    } else {
                        (form.every - 1).max(1)
                    }
                }
                TaskField::MonthDay => form.bump_month_day(forward),
                TaskField::Days => {
                    form.day_cursor = (form.day_cursor + if forward { 1 } else { 6 }) % 7;
                }
                TaskField::Title => {
                    field::edit(&mut form.title, &mut form.caret, key);
                }
                TaskField::Labels => {
                    field::edit(&mut form.labels, &mut form.caret, key);
                }
                TaskField::Delete => {}
            }
        }
        _ => match focus {
            TaskField::Title => {
                handled = field::edit(&mut form.title, &mut form.caret, key);
                form.title_hidden = false;
            }
            TaskField::Labels => handled = field::edit(&mut form.labels, &mut form.caret, key),
            TaskField::MonthDay => match key.code {
                KeyCode::Char(ch) if ch.is_ascii_digit() => {
                    form.month_typing = typing;
                    form.type_month_digit(ch.to_digit(10).unwrap_or(0));
                }
                _ => handled = false,
            },
            TaskField::Days => {
                let index = match key.code {
                    KeyCode::Char(' ') => Some(form.day_cursor),
                    KeyCode::Char(ch) => match ch.to_ascii_lowercase() {
                        'm' => Some(0),
                        't' => Some(1),
                        'w' => Some(2),
                        'h' => Some(3),
                        'f' => Some(4),
                        's' => Some(5),
                        'u' => Some(6),
                        d @ '1'..='7' => Some(usize::from(d as u8 - b'1')),
                        _ => None,
                    },
                    _ => None,
                };
                match index {
                    Some(index) => form.toggle_day(index),
                    None => handled = false,
                }
            }
            _ => handled = false,
        },
    }
    form.error = None;
    app.prompt = Some(Prompt::NewTask(form));
    handled
}

/// Keys while the cursor is inside a suggestion list: arrows move, Enter picks
/// (Tab too under Labels), Esc leaves the list, any other key goes back to the field.
fn handle_list(app: &mut App, mut form: Box<TaskForm>, at: usize, key: KeyEvent) -> bool {
    let items = form.suggestions();
    if items.is_empty() {
        form.list = None;
        return handle_task(app, form, key);
    }
    let last = items.len() - 1;
    match key.code {
        KeyCode::Up => form.list = at.checked_sub(1),
        KeyCode::Down => form.list = Some((at + 1).min(last)),
        KeyCode::Esc => form.list = None,
        KeyCode::Enter | KeyCode::Tab
            if key.code == KeyCode::Enter || form.focus == TaskField::Labels =>
        {
            let text = items[at.min(last)].text.clone();
            if form.focus == TaskField::Title {
                form.title = text;
                form.title_hidden = true;
            } else {
                suggest::insert_word(&mut form.labels, &text);
            }
            form.list = None;
            form.caret = None;
        }
        _ => {
            form.list = None;
            return handle_task(app, form, key);
        }
    }
    app.prompt = Some(Prompt::NewTask(form));
    true
}

/// `Delete "X"? y/n`: only `y` removes the file.
fn handle_task_delete(app: &mut App, mut form: Box<TaskForm>, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('y' | 'Y') => {
            let Some(edit) = form.edit.clone() else {
                return false;
            };
            if let Err(message) = app.delete_document(&edit.id, &edit.title) {
                form.confirm_delete = false;
                form.error = Some(message);
                app.prompt = Some(Prompt::NewTask(form));
            }
            true
        }
        KeyCode::Char('n' | 'N') | KeyCode::Esc => {
            form.confirm_delete = false;
            app.prompt = Some(Prompt::NewTask(form));
            true
        }
        _ => {
            app.prompt = Some(Prompt::NewTask(form));
            false
        }
    }
}

fn submit_edit(app: &mut App, mut form: Box<TaskForm>) -> bool {
    let Some(mut edit) = form.edit.clone() else {
        return false;
    };
    let title = form.title.trim().to_owned();
    let rule = if form.custom_rule.is_some() {
        Ok(edit.rule.clone())
    } else {
        form.rule()
    };
    let problem = if title.is_empty() {
        Some("Type a title first".to_owned())
    } else {
        rule.clone().err()
    };
    if let Some(message) = problem {
        form.error = Some(message);
        app.prompt = Some(Prompt::NewTask(form));
        return true;
    }
    let rule = rule.unwrap_or(None);
    let labels = parse_capture_labels(&form.labels);
    let when_key = (form.when == When::Someday, form.start());
    let mut fields = serde_json::Map::new();
    if form.parent_id != edit.parent_id {
        fields.insert("parent_id".into(), json!(form.parent_id));
    }
    if form.when_touched && when_key != edit.when_key {
        fields.insert(
            "scheduled".into(),
            when_key.1.map_or(Value::Null, |day| json!(day.to_string())),
        );
        if when_key.0 != edit.when_key.0 {
            fields.insert("floating".into(), json!(when_key.0));
        }
    }
    for (key, now, was) in [
        ("tags", &labels.tags, &edit.tags),
        ("projects", &labels.projects, &edit.projects),
        ("contexts", &labels.contexts, &edit.contexts),
    ] {
        if sorted(now) != sorted(was) {
            fields.insert(key.into(), json!(now));
        }
    }
    // Semantic, not textual: BYDAY=SA,TU read and shown untouched is no change.
    let rule_changed = form.custom_rule.is_none() && form.parts() != edit.parts;
    if title == edit.title && fields.is_empty() && !rule_changed {
        if form.parent_chosen
            && let Some(parent) = &form.parent_id
        {
            crate::parents::remember(app, parent);
        }
        app.info("No changes, nothing written");
        return true;
    }

    // Rename first (it changes the file's id), then the field edit, then the
    // repeat. A failure keeps the dialog open and remembers what already landed.
    let mut result = Ok(());
    if title != edit.title {
        match app.rename_document(&edit.id, &title) {
            Ok(id) => {
                edit.id = id;
                edit.title = title.clone();
            }
            Err(message) => result = Err(message),
        }
    }
    if result.is_ok() && !fields.is_empty() {
        let mut command = fields.clone();
        command.insert("kind".into(), json!("edit"));
        result = app.write_result(
            &edit.id,
            Value::Object(command),
            &format!("Saved \"{title}\""),
        );
        if result.is_ok() {
            edit.parent_id = form.parent_id.clone();
            edit.when_key = when_key;
            edit.tags = labels.tags.clone();
            edit.projects = labels.projects.clone();
            edit.contexts = labels.contexts.clone();
        }
    }
    if result.is_ok() && rule_changed {
        let command = json!({
            "kind": "set_recurrence",
            "rule": rule,
            "day": app.clock.today().to_string(),
        });
        let label = if rule.is_some() {
            format!("Changed the repeat of \"{title}\"")
        } else {
            format!("Removed the repeat of \"{title}\"")
        };
        result = app.write_result(&edit.id, command, &label);
        if result.is_ok() {
            edit.rule = rule;
        }
    }
    match result {
        Ok(()) => {
            if form.parent_chosen
                && let Some(parent) = &form.parent_id
            {
                crate::parents::remember(app, parent);
            }
            let undo = if app.last_write.is_some() {
                " — u to undo"
            } else {
                ""
            };
            app.info(&format!("Saved \"{title}\"{undo}"));
        }
        Err(message) => {
            app.error(&message);
            form.edit = Some(edit);
            form.error = Some(message);
            app.prompt = Some(Prompt::NewTask(form));
        }
    }
    true
}

fn submit_task(app: &mut App, mut form: Box<TaskForm>) -> bool {
    if form.edit.is_some() {
        return submit_edit(app, form);
    }
    let title = form.title.trim().to_owned();
    let rule = form.rule();
    let problem = if title.is_empty() {
        Some("Type a title first".to_owned())
    } else {
        rule.clone().err()
    };
    if let Some(message) = problem {
        form.error = Some(message);
        app.prompt = Some(Prompt::NewTask(form));
        return true;
    }
    let mut request = json!({
        "title": title,
        "scheduled": form.start().map(|day| day.to_string()),
        "floating": form.when == When::Someday,
        "parent_id": form.parent_id,
        "labels": form.labels.trim(),
        "recurrence": rule.unwrap_or(None),
    });
    if let Some((labels, projects, contexts)) = &form.inherited_labels
        && labels == &form.labels
    {
        request["labels"] = json!("");
        request["projects"] = json!(projects);
        request["contexts"] = json!(contexts);
    }
    match app.add("add_task", request, &title, false) {
        Ok(()) => {
            if form.parent_chosen
                && let Some(parent) = &form.parent_id
            {
                crate::parents::remember(app, parent);
            }
        }
        Err(message) => {
            form.error = Some(message);
            app.prompt = Some(Prompt::NewTask(form));
        }
    }
    true
}

// ---------------------------------------------------------------- habit form

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitField {
    Title,
    Kind,
    Goal,
    Unit,
    Days,
    /// Edit only: the `Delete habit` line.
    Delete,
}

/// What the Edit habit form was opened from.
#[derive(Clone, Debug)]
pub struct EditHabit {
    pub id: String,
    pub title: String,
    kind: HabitKind,
    goal: Option<f64>,
    unit: String,
    days: u32,
}

#[derive(Clone, Debug)]
pub struct HabitForm {
    pub title: String,
    pub kind: HabitKind,
    pub goal: String,
    pub unit: String,
    pub days: u32,
    pub focus: HabitField,
    caret: Option<usize>,
    pub error: Option<String>,
    pub edit: Option<EditHabit>,
    confirm_delete: bool,
}

impl HabitForm {
    pub fn new() -> HabitForm {
        HabitForm {
            title: String::new(),
            kind: HabitKind::Check,
            goal: String::new(),
            unit: String::new(),
            days: 7,
            focus: HabitField::Title,
            caret: None,
            error: None,
            edit: None,
            confirm_delete: false,
        }
    }

    /// The Edit habit form, filled from a Habits row.
    pub fn from_row(row: &HabitRow) -> HabitForm {
        let mut form = HabitForm::new();
        form.title = row.title.clone();
        form.kind = row.kind;
        if row.kind != HabitKind::Check {
            form.goal = row
                .goal
                .map(crate::habits::format_number)
                .unwrap_or_default();
            form.unit = row.unit.clone().unwrap_or_default();
        }
        form.days = row.target_days;
        form.edit = Some(EditHabit {
            id: row.id.clone(),
            title: row.title.clone(),
            kind: row.kind,
            goal: row.goal,
            unit: row.unit.clone().unwrap_or_default(),
            days: row.target_days,
        });
        form
    }

    /// Goal and Unit are hidden for Check.
    fn fields(&self) -> Vec<HabitField> {
        let mut fields = if self.kind == HabitKind::Check {
            vec![HabitField::Title, HabitField::Kind, HabitField::Days]
        } else {
            vec![
                HabitField::Title,
                HabitField::Kind,
                HabitField::Goal,
                HabitField::Unit,
                HabitField::Days,
            ]
        };
        if self.edit.is_some() {
            fields.push(HabitField::Delete);
        }
        fields
    }

    fn move_focus(&mut self, delta: isize) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(fields.len() as isize) as usize;
        self.focus = fields[next];
        self.caret = None;
    }

    fn cycle_kind(&mut self, forward: bool) {
        const ALL: [HabitKind; 3] = [HabitKind::Check, HabitKind::Target, HabitKind::Limit];
        let at = ALL.iter().position(|k| *k == self.kind).unwrap_or(0);
        self.kind = ALL[(at + if forward { 1 } else { 2 }) % 3];
    }

    fn explain(&self) -> &'static str {
        match self.kind {
            HabitKind::Check => "Check: done or not done each day",
            HabitKind::Target => "Target: reach at least the goal",
            HabitKind::Limit => "Limit: stay at or under the goal",
        }
    }

    /// The goal as a positive number, for Target and Limit.
    fn goal_value(&self) -> Result<f64, String> {
        self.goal
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|goal| goal.is_finite() && *goal > 0.0)
            .ok_or_else(|| "Goal is required: a number above 0".to_owned())
    }
}

impl Default for HabitForm {
    fn default() -> Self {
        Self::new()
    }
}

/// `a` on Habits: the New habit dialog.
pub fn open_habit(app: &mut App) {
    app.prompt = Some(Prompt::NewHabit(HabitForm::new()));
}

/// `e` on a Habits row: the same form, filled from the row.
pub fn open_edit_habit(app: &mut App) {
    let Some(row) = app.habits.selected() else {
        return;
    };
    app.prompt = Some(Prompt::NewHabit(HabitForm::from_row(row)));
}

/// `Delete "X"? y/n` for the habit form.
fn handle_habit_delete(app: &mut App, mut form: HabitForm, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('y' | 'Y') => {
            let Some(edit) = form.edit.clone() else {
                return false;
            };
            if let Err(message) = app.delete_document(&edit.id, &edit.title) {
                form.confirm_delete = false;
                form.error = Some(message);
                app.prompt = Some(Prompt::NewHabit(form));
            }
            true
        }
        KeyCode::Char('n' | 'N') | KeyCode::Esc => {
            form.confirm_delete = false;
            app.prompt = Some(Prompt::NewHabit(form));
            true
        }
        _ => {
            app.prompt = Some(Prompt::NewHabit(form));
            false
        }
    }
}

pub fn handle_habit(app: &mut App, mut form: HabitForm, key: KeyEvent) -> bool {
    if form.confirm_delete {
        return handle_habit_delete(app, form, key);
    }
    if key.code == KeyCode::Char('d') && key.modifiers.contains(KeyModifiers::CONTROL) {
        let editing = form.edit.is_some();
        form.confirm_delete = editing;
        app.prompt = Some(Prompt::NewHabit(form));
        return editing;
    }
    let focus = form.focus;
    let mut handled = true;
    match key.code {
        KeyCode::Esc => {
            app.info("Cancelled, nothing written");
            return true;
        }
        KeyCode::Enter if focus == HabitField::Delete => form.confirm_delete = true,
        KeyCode::Enter => return submit_habit(app, form),
        KeyCode::Tab => form.move_focus(1),
        KeyCode::BackTab => form.move_focus(-1),
        KeyCode::Up if focus == HabitField::Days => form.days = (form.days + 1).min(7),
        KeyCode::Down if focus == HabitField::Days => form.days = (form.days - 1).max(1),
        KeyCode::Up => form.move_focus(-1),
        KeyCode::Down => form.move_focus(1),
        KeyCode::Left | KeyCode::Right => {
            let forward = key.code == KeyCode::Right;
            match focus {
                HabitField::Kind => form.cycle_kind(forward),
                HabitField::Days => {
                    form.days = if forward {
                        (form.days + 1).min(7)
                    } else {
                        (form.days - 1).max(1)
                    }
                }
                HabitField::Title => {
                    field::edit(&mut form.title, &mut form.caret, key);
                }
                HabitField::Unit => {
                    field::edit(&mut form.unit, &mut form.caret, key);
                }
                _ => {}
            }
        }
        _ => match focus {
            HabitField::Title => handled = field::edit(&mut form.title, &mut form.caret, key),
            HabitField::Unit => handled = field::edit(&mut form.unit, &mut form.caret, key),
            HabitField::Goal => match key.code {
                KeyCode::Backspace => {
                    form.goal.pop();
                }
                KeyCode::Char(ch) if ch.is_ascii_digit() => form.goal.push(ch),
                KeyCode::Char('.') if !form.goal.contains('.') => form.goal.push('.'),
                _ => handled = false,
            },
            _ => handled = false,
        },
    }
    form.error = None;
    app.prompt = Some(Prompt::NewHabit(form));
    handled
}

fn habit_kind_name(kind: HabitKind) -> &'static str {
    match kind {
        HabitKind::Check => "check",
        HabitKind::Target => "target",
        HabitKind::Limit => "limit",
    }
}

/// Rename if the title changed, then one `edit_habit` if kind, goal, unit or
/// days changed. Recorded entries are never part of the request.
fn submit_habit_edit(app: &mut App, mut form: HabitForm, mut edit: EditHabit) -> bool {
    let title = form.title.trim().to_owned();
    let check = form.kind == HabitKind::Check;
    let goal = if check {
        Ok(None)
    } else {
        form.goal_value().map(Some)
    };
    let problem = if title.is_empty() {
        Some("Type a title first".to_owned())
    } else {
        goal.clone().err()
    };
    if let Some(message) = problem {
        form.error = Some(message);
        app.prompt = Some(Prompt::NewHabit(form));
        return true;
    }
    let goal = goal.unwrap_or(None);
    let unit = if check { "" } else { form.unit.trim() };
    let settings_changed =
        form.kind != edit.kind || goal != edit.goal || unit != edit.unit || form.days != edit.days;
    if title == edit.title && !settings_changed {
        app.info("No changes, nothing written");
        return true;
    }
    let mut result = Ok(());
    if title != edit.title {
        match app.rename_document(&edit.id, &title) {
            Ok(id) => {
                edit.id = id;
                edit.title = title.clone();
            }
            Err(message) => result = Err(message),
        }
    }
    if result.is_ok() && settings_changed {
        let command = json!({
            "kind": "edit_habit",
            "habit_kind": habit_kind_name(form.kind),
            "goal": goal,
            "unit": if unit.is_empty() { None } else { Some(unit) },
            "target_days_per_week": form.days,
        });
        result = app.write_result(&edit.id, command, &format!("Saved \"{title}\""));
    }
    match result {
        Ok(()) => {
            let undo = if app.last_write.is_some() {
                " — u to undo"
            } else {
                ""
            };
            app.info(&format!("Saved \"{title}\"{undo}"));
        }
        Err(message) => {
            app.error(&message);
            form.edit = Some(edit);
            form.error = Some(message);
            app.prompt = Some(Prompt::NewHabit(form));
        }
    }
    true
}

fn submit_habit(app: &mut App, mut form: HabitForm) -> bool {
    if let Some(edit) = form.edit.clone() {
        return submit_habit_edit(app, form, edit);
    }
    let title = form.title.trim().to_owned();
    let goal = if form.kind == HabitKind::Check {
        Ok(None)
    } else {
        form.goal_value().map(Some)
    };
    let problem = if title.is_empty() {
        Some("Type a title first".to_owned())
    } else {
        goal.clone().err()
    };
    if let Some(message) = problem {
        form.error = Some(message);
        app.prompt = Some(Prompt::NewHabit(form));
        return true;
    }
    let unit = form.unit.trim();
    let check = form.kind == HabitKind::Check;
    let request = json!({
        "title": title,
        "kind": habit_kind_name(form.kind),
        "goal": goal.unwrap_or(None),
        "unit": if check || unit.is_empty() { None } else { Some(unit) },
        "target_days_per_week": form.days,
    });
    if let Err(message) = app.add("add_habit", request, &title, true) {
        form.error = Some(message);
        app.prompt = Some(Prompt::NewHabit(form));
    }
    true
}

// ---------------------------------------------------------------- drawing

const VALUE_WIDTH: usize = 40;

/// One labelled row: marker, label, value spans padded to a column, then the
/// keys that work on it.
fn row(
    focused: bool,
    label: &str,
    mut value: Vec<Span<'static>>,
    width: usize,
    keys: &str,
) -> Line<'static> {
    let marker = if focused { "▸ " } else { "  " };
    let mut spans = vec![
        Span::styled(
            marker.to_owned(),
            if focused {
                theme::accent()
            } else {
                theme::muted()
            },
        ),
        Span::styled(
            label.to_owned(),
            if focused {
                theme::focus_label()
            } else {
                theme::bold()
            },
        ),
        Span::raw(" ".repeat(8usize.saturating_sub(label.chars().count()))),
    ];
    spans.append(&mut value);
    spans.push(Span::raw(" ".repeat(VALUE_WIDTH.saturating_sub(width) + 1)));
    spans.push(Span::styled(format!("[{keys}]"), theme::muted()));
    Line::from(spans)
}

fn choices(labels: &[String], on: usize, focused: bool) -> (Vec<Span<'static>>, usize) {
    let mut spans = Vec::new();
    let mut width = 0;
    for (index, label) in labels.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("  "));
            width += 2;
        }
        let style = match (index == on, focused) {
            (true, true) => theme::selected(),
            (true, false) => theme::accent(),
            (false, _) => theme::muted(),
        };
        width += label.chars().count();
        spans.push(Span::styled(label.clone(), style));
    }
    (spans, width)
}

/// Lines under a field: the suggestions, the picked one highlighted.
fn suggestion_lines(items: &[Suggestion], at: Option<usize>) -> Vec<Line<'static>> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let on = at == Some(index);
            let marker = if on { "▸ " } else { "  " };
            let style = if on { theme::selected() } else { theme::text() };
            let mut spans = vec![
                Span::raw("          "),
                Span::styled(format!("{marker}{}", item.text), style),
            ];
            if !item.note.is_empty() {
                spans.push(Span::styled(format!("  {}", item.note), theme::muted()));
            }
            Line::from(spans)
        })
        .collect()
}

fn delete_line(focused: bool, what: &str) -> Line<'static> {
    row(
        focused,
        "",
        vec![Span::styled(format!("Delete {what}"), theme::error())],
        what.len() + 7,
        "Enter or Ctrl+D",
    )
}

fn confirm_line(title: &str) -> Line<'static> {
    Line::styled(
        format!("Delete \"{title}\"? y/n   (removed outright, not undoable)"),
        theme::error(),
    )
}

fn buttons(error: &Option<String>, create: &str) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(message) = error {
        lines.push(Line::styled(format!("! {message}"), theme::error()));
    }
    lines.push(Line::from(vec![
        Span::styled(format!("Enter  {create}"), theme::accent()),
        Span::raw("     "),
        Span::styled("Esc  Cancel", theme::accent()),
        Span::raw("     "),
        Span::styled("Tab / Shift-Tab  next / previous field", theme::muted()),
    ]));
    lines
}

pub fn task_view(form: &TaskForm, today: NaiveDate) -> (String, Vec<Line<'static>>) {
    if let Some(picker) = &form.parent_picker {
        return ("Choose parent task".into(), picker.lines());
    }

    if let Some(picker) = &form.picker {
        return (
            "New task: pick a date".into(),
            picker_lines(picker, today, "Enter  Use this date"),
        );
    }
    let at = |field| form.focus == field;
    let mut lines = Vec::new();
    if let Some(parent) = &form.parent_id {
        lines.push(Line::styled(
            crate::today::fit(&format!("Parent: {parent}  (+ changes parent)"), 76),
            theme::muted(),
        ));
    }

    let suggestions = form.suggestions();
    let (value, width) = field::spans(&form.title, form.caret, at(TaskField::Title), 30);
    let title_keys = if at(TaskField::Title) && !suggestions.is_empty() {
        "↓ suggest · + parent"
    } else {
        "type · + parent"
    };
    lines.push(row(at(TaskField::Title), "Title", value, width, title_keys));
    if at(TaskField::Title) {
        lines.extend(suggestion_lines(&suggestions, form.list));
    }
    if let Some(hint) = form.title_hint() {
        lines.push(Line::styled(format!("          {hint}"), theme::warning()));
    }

    let labels: Vec<String> = When::ALL
        .iter()
        .map(|w| match (w, form.picked) {
            (When::Pick, Some(day)) if form.when == When::Pick => {
                format!("Pick date ({})", day_name(day, today))
            }
            _ => w.label().to_owned(),
        })
        .collect();
    let on = When::ALL.iter().position(|w| *w == form.when).unwrap_or(0);
    let (value, width) = choices(&labels, on, at(TaskField::When));
    lines.push(row(at(TaskField::When), "When", value, width, "←/→ change"));

    if form.custom_rule.is_some() {
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<8}", "Repeat"), theme::bold()),
            Span::styled("(custom rule, unchanged)", theme::muted()),
        ]));
    } else {
        let labels: Vec<String> = Repeat::ALL.iter().map(|r| r.label().to_owned()).collect();
        let on = Repeat::ALL
            .iter()
            .position(|r| *r == form.repeat)
            .unwrap_or(0);
        let (value, width) = choices(&labels, on, at(TaskField::Repeat));
        lines.push(row(
            at(TaskField::Repeat),
            "Repeat",
            value,
            width,
            "←/→ change",
        ));
    }
    if form.when == When::Someday && form.custom_rule.is_none() {
        lines.push(Line::styled(
            "          Float tasks cannot repeat (a repeat needs a start date)",
            theme::warning(),
        ));
    }

    if form.repeat != Repeat::None {
        let text = format!(
            "Every {} {}{}",
            form.every,
            form.repeat.unit(),
            plural(form.every)
        );
        let width = text.chars().count();
        let style = if at(TaskField::Every) {
            theme::selected()
        } else {
            theme::bold()
        };
        lines.push(row(
            at(TaskField::Every),
            "Every",
            vec![Span::styled(text, style)],
            width,
            "↑/↓ or ←/→ 1-99",
        ));
    }
    if form.repeat == Repeat::Monthly {
        let text = format!("Day of month: {}", form.month_day());
        let width = text.chars().count();
        let style = if at(TaskField::MonthDay) {
            theme::selected()
        } else {
            theme::bold()
        };
        lines.push(row(
            at(TaskField::MonthDay),
            "On",
            vec![Span::styled(text, style)],
            width,
            "↑/↓ or ←/→ or digits 1-31",
        ));
    }
    if form.repeat == Repeat::Weekly {
        let mut spans = Vec::new();
        for (index, name) in DAY_SHORT.iter().enumerate() {
            let on = form.day_on(index);
            let text = if on {
                format!("[{name}]")
            } else {
                format!(" {name} ")
            };
            let style = if at(TaskField::Days) && index == form.day_cursor {
                theme::selected()
            } else if on {
                theme::accent()
            } else {
                theme::muted()
            };
            spans.push(Span::styled(text, style));
        }
        lines.push(row(
            at(TaskField::Days),
            "On",
            spans,
            28,
            "m t w h f s u or 1-7 · ←/→ space",
        ));
    }

    let (value, width) = field::spans(&form.labels, form.caret, at(TaskField::Labels), 30);
    lines.push(row(
        at(TaskField::Labels),
        "Labels",
        value,
        width,
        if at(TaskField::Labels) && !suggestions.is_empty() {
            "↓ suggestions"
        } else {
            "tags  @context  +parent"
        },
    ));
    if at(TaskField::Labels) {
        lines.extend(suggestion_lines(&suggestions, form.list));
    }
    if form.edit.is_some() {
        lines.push(delete_line(at(TaskField::Delete), "task"));
    }
    lines.push(Line::from(""));
    lines.push(Line::styled(form.preview(), theme::accent()));
    if let Some(edit) = form.edit.as_ref().filter(|_| form.confirm_delete) {
        lines.push(confirm_line(&edit.title));
    } else {
        lines.extend(buttons(
            &form.error,
            if form.edit.is_some() {
                "Save"
            } else {
                "Create"
            },
        ));
    }
    let title = match &form.edit {
        Some(edit) => format!("Edit \"{}\"", edit.title),
        None if form.parent_id.is_some() => "New subtask".into(),
        None => "New task".into(),
    };
    (title, lines)
}

/// 1 -> "1st", 17 -> "17th", 22 -> "22nd".
fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

fn plural(count: u32) -> &'static str {
    if count == 1 { "" } else { "s" }
}

pub fn habit_view(form: &HabitForm) -> (String, Vec<Line<'static>>) {
    let at = |field| form.focus == field;
    let mut lines = Vec::new();

    let (value, width) = field::spans(&form.title, form.caret, at(HabitField::Title), 30);
    lines.push(row(
        at(HabitField::Title),
        "Title",
        value,
        width,
        "type · + parent",
    ));

    let labels = ["Check", "Target", "Limit"].map(str::to_owned);
    let on = match form.kind {
        HabitKind::Check => 0,
        HabitKind::Target => 1,
        HabitKind::Limit => 2,
    };
    let (value, width) = choices(&labels, on, at(HabitField::Kind));
    lines.push(row(
        at(HabitField::Kind),
        "Type",
        value,
        width,
        "←/→ change",
    ));
    lines.push(Line::styled(
        format!("          {}", form.explain()),
        theme::muted(),
    ));

    if form.kind != HabitKind::Check {
        let (value, width) = field::spans(&form.goal, None, at(HabitField::Goal), 30);
        lines.push(row(
            at(HabitField::Goal),
            "Goal",
            value,
            width,
            "digits . · Backspace",
        ));
        let (value, width) = field::spans(&form.unit, form.caret, at(HabitField::Unit), 30);
        lines.push(row(
            at(HabitField::Unit),
            "Unit",
            value,
            width,
            "type, e.g. glasses",
        ));
    }

    let text = if form.days == 7 {
        "7 days a week (every day)".to_owned()
    } else {
        format!("{} day{} a week", form.days, plural(form.days))
    };
    let width = text.chars().count();
    let style = if at(HabitField::Days) {
        theme::selected()
    } else {
        theme::bold()
    };
    lines.push(row(
        at(HabitField::Days),
        "Days",
        vec![Span::styled(text, style)],
        width,
        "↑/↓ or ←/→ 1-7",
    ));
    if form.edit.is_some() {
        lines.push(delete_line(at(HabitField::Delete), "habit"));
    }
    lines.push(Line::from(""));
    if let Some(edit) = form.edit.as_ref().filter(|_| form.confirm_delete) {
        lines.push(confirm_line(&edit.title));
    } else {
        lines.extend(buttons(
            &form.error,
            if form.edit.is_some() {
                "Save"
            } else {
                "Create"
            },
        ));
    }
    let title = match &form.edit {
        Some(edit) => format!("Edit habit \"{}\"", edit.title),
        None => "New habit".into(),
    };
    (title, lines)
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use daylight_core::recurrence::Rule;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn built(start: NaiveDate, repeat: Repeat, every: u32, days: &[Weekday]) -> String {
        let rule = build_rrule(start, repeat, every, days, start.day()).unwrap();
        assert!(Rule::parse(&rule).is_ok(), "crate rejects {rule}");
        rule
    }

    #[test]
    fn rrule_daily() {
        assert_eq!(
            built(day(2026, 11, 26), Repeat::Daily, 1, &[]),
            "DTSTART:20261126;FREQ=DAILY"
        );
    }

    #[test]
    fn rrule_every_two_weeks_monday_wednesday() {
        // Given out of order: the rule lists Monday first.
        assert_eq!(
            built(
                day(2026, 11, 30),
                Repeat::Weekly,
                2,
                &[Weekday::Wed, Weekday::Mon]
            ),
            "DTSTART:20261130;FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE"
        );
    }

    #[test]
    fn rrule_monthly_on_the_31st_and_yearly() {
        assert_eq!(
            built(day(2026, 12, 31), Repeat::Monthly, 1, &[]),
            "DTSTART:20261231;FREQ=MONTHLY;BYMONTHDAY=31"
        );
        assert_eq!(
            built(day(2026, 3, 1), Repeat::Yearly, 3, &[]),
            "DTSTART:20260301;FREQ=YEARLY;INTERVAL=3"
        );
        assert_eq!(build_rrule(day(2026, 3, 1), Repeat::None, 1, &[], 1), None);
    }

    #[test]
    fn the_live_vault_rules_round_trip_semantically() {
        for rule in [
            "DTSTART:20260724;FREQ=MONTHLY;BYMONTHDAY=23",
            "DTSTART:20260215;FREQ=MONTHLY;BYMONTHDAY=17",
            "DTSTART:20260201;FREQ=MONTHLY;BYMONTHDAY=10",
            "DTSTART:20260124;FREQ=MONTHLY;BYMONTHDAY=28",
            "DTSTART:20260207;FREQ=WEEKLY;BYDAY=SA,TU",
        ] {
            let parts = parse_rrule(rule).unwrap_or_else(|| panic!("{rule} is custom"));
            let rebuilt = build_rrule(
                parts.start,
                parts.repeat,
                parts.every,
                &parts.days,
                parts.month_day,
            )
            .unwrap();
            assert!(Rule::parse(&rebuilt).is_ok(), "crate rejects {rebuilt}");
            assert_eq!(parse_rrule(&rebuilt), Some(parts.clone()), "{rule}");
        }
    }

    #[test]
    fn monthly_on_the_17th_starting_feb_15_builds_bymonthday_17() {
        let today = day(2026, 2, 15);
        let mut form = TaskForm::new(today, today, Catalog::default());
        form.repeat = Repeat::Monthly;
        assert_eq!(form.month_day(), 15, "defaults to the start date's day");
        form.set_month_day(17);
        assert_eq!(
            form.rule().unwrap().as_deref(),
            Some("DTSTART:20260215;FREQ=MONTHLY;BYMONTHDAY=17")
        );
        assert!(
            form.preview()
                .starts_with("→ Repeats monthly on the 17th starting")
        );
        // Digits: 1 then 7 types 17; a third digit starts over.
        let mut typed = TaskForm::new(today, today, Catalog::default());
        typed.type_month_digit(1);
        typed.type_month_digit(7);
        assert_eq!(typed.month_day(), 17);
        typed.type_month_digit(5);
        assert_eq!(typed.month_day(), 5);
    }
}
