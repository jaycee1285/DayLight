//! The New task (`a` on Today) and New habit (`a` on Habits) dialogs. They only
//! collect fields and build a protocol request; the engine parses labels,
//! validates the rule and decides Created vs Reused. Nothing is written before
//! Enter, and a refused request leaves the dialog open with the error inline.
use crate::app::App;
use crate::dates::day_name;
use crate::engine::HabitKind;
use crate::prompt::{Picker, Prompt, picker_lines, resolve_date};
use crate::theme;
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::{Line, Span};
use serde_json::json;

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

/// The one place an RRULE string is built, in the crate dialect
/// `DTSTART:YYYYMMDD;FREQ=...[;INTERVAL=n][;BYDAY=..][;BYMONTHDAY=n]`.
/// `days` only matters for Weekly (it must not be empty there). Monthly repeats
/// on the start date's day of the month. `None` for Repeat::None.
pub fn build_rrule(
    start: NaiveDate,
    repeat: Repeat,
    every: u32,
    days: &[Weekday],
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
            let mut codes: Vec<usize> = days
                .iter()
                .map(|day| day.num_days_from_monday() as usize)
                .collect();
            codes.sort_unstable();
            codes.dedup();
            let codes: Vec<&str> = codes.into_iter().map(|index| DAY_CODES[index]).collect();
            rule.push_str(&format!(";BYDAY={}", codes.join(",")));
        }
        Repeat::Monthly => rule.push_str(&format!(";BYMONTHDAY={}", start.day())),
        _ => {}
    }
    Some(rule)
}

// ---------------------------------------------------------------- task form

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Today,
    Tomorrow,
    Pick,
    Someday,
}

impl When {
    const ALL: [When; 4] = [When::Today, When::Tomorrow, When::Pick, When::Someday];
    fn label(self) -> &'static str {
        match self {
            When::Today => "Today",
            When::Tomorrow => "Tomorrow",
            When::Pick => "Pick date",
            When::Someday => "Someday",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskField {
    Title,
    When,
    Repeat,
    Every,
    Days,
    Labels,
}

#[derive(Clone, Debug)]
pub struct TaskForm {
    pub title: String,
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
    pub labels: String,
    pub focus: TaskField,
    pub error: Option<String>,
    today: NaiveDate,
}

impl TaskForm {
    /// The When choice starts on the viewed day.
    pub fn new(viewed: NaiveDate, today: NaiveDate) -> TaskForm {
        let (when, picked) = if viewed == today {
            (When::Today, None)
        } else if viewed == today + Duration::days(1) {
            (When::Tomorrow, None)
        } else {
            (When::Pick, Some(viewed))
        };
        TaskForm {
            title: String::new(),
            when,
            picked,
            picker: None,
            repeat: Repeat::None,
            every: 1,
            days: [false; 7],
            days_touched: false,
            day_cursor: 0,
            labels: String::new(),
            focus: TaskField::Title,
            error: None,
            today,
        }
    }

    /// The date the task starts on; `None` for Someday.
    pub fn start(&self) -> Option<NaiveDate> {
        match self.when {
            When::Today => Some(self.today),
            When::Tomorrow => Some(self.today + Duration::days(1)),
            When::Pick => Some(self.picked.unwrap_or(self.today)),
            When::Someday => None,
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
            self.start()
                .map(|start| start.weekday())
                .into_iter()
                .collect()
        }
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
        let mut fields = vec![TaskField::Title, TaskField::When, TaskField::Repeat];
        if self.repeat != Repeat::None {
            fields.push(TaskField::Every);
        }
        if self.repeat == Repeat::Weekly {
            fields.push(TaskField::Days);
        }
        fields.push(TaskField::Labels);
        fields
    }

    fn move_focus(&mut self, delta: isize) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(fields.len() as isize) as usize;
        self.focus = fields[next];
    }

    /// The rule for the chosen repeat, or why there is none.
    fn rule(&self) -> Result<Option<String>, String> {
        if self.repeat == Repeat::None {
            return Ok(None);
        }
        let Some(start) = self.start() else {
            return Err("Someday tasks cannot repeat: a repeat needs a start date".into());
        };
        let days = self.weekdays();
        if self.repeat == Repeat::Weekly && days.is_empty() {
            return Err("Pick at least one weekday".into());
        }
        Ok(build_rrule(start, self.repeat, self.every, &days))
    }

    fn preview(&self) -> String {
        let when = match self.start() {
            Some(day) => day_name(day, self.today),
            None => "Someday (no date)".to_owned(),
        };
        if self.repeat == Repeat::None {
            return format!("→ One-off, {when}");
        }
        let Some(start) = self.start() else {
            return "→ Someday cannot repeat".into();
        };
        let unit = self.repeat.unit();
        let mut text = if self.every > 1 {
            format!("→ Repeats every {} {unit}s", self.every)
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
            Repeat::Monthly => text.push_str(&format!(" on day {}", start.day())),
            _ => {}
        }
        text.push_str(&format!(" starting {}", day_name(start, self.today)));
        text
    }

    /// Cycle When; Pick opens the picker, Someday clears any repeat.
    fn cycle_when(&mut self, forward: bool) {
        let at = When::ALL.iter().position(|w| *w == self.when).unwrap_or(0);
        let next = (at + if forward { 1 } else { 3 }) % 4;
        self.when = When::ALL[next];
        match self.when {
            When::Pick => {
                self.picker = Some(Picker::at(self.picked.unwrap_or(self.today)));
            }
            When::Someday => self.repeat = Repeat::None,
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

/// `a` on Today: the New task dialog, starting on the viewed day.
pub fn open_task(app: &mut App) {
    let form = TaskForm::new(app.today.day, app.clock.today());
    app.prompt = Some(Prompt::NewTask(Box::new(form)));
}

fn text_input(text: &mut String, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Backspace => {
            text.pop();
            true
        }
        KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            text.push(ch);
            true
        }
        _ => false,
    }
}

pub fn handle_task(app: &mut App, mut form: Box<TaskForm>, key: KeyEvent) -> bool {
    let today = app.clock.today();
    if let Some(picker) = form.picker.as_mut() {
        match key.code {
            KeyCode::Esc => {
                form.picker = None;
                if form.picked.is_none() {
                    form.when = When::Today;
                }
            }
            KeyCode::Enter => {
                form.picked = Some(resolve_date(picker.month, picker.day, today));
                form.picker = None;
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => picker.switch(),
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
    let focus = form.focus;
    let mut handled = true;
    match key.code {
        KeyCode::Esc => {
            app.info("Cancelled, nothing written");
            return true;
        }
        KeyCode::Enter => return submit_task(app, form),
        KeyCode::Tab => form.move_focus(1),
        KeyCode::BackTab => form.move_focus(-1),
        KeyCode::Up if focus == TaskField::Every => form.every = (form.every + 1).min(99),
        KeyCode::Down if focus == TaskField::Every => form.every = (form.every - 1).max(1),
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
                TaskField::Days => {
                    form.day_cursor = (form.day_cursor + if forward { 1 } else { 6 }) % 7;
                }
                TaskField::Title | TaskField::Labels => {}
            }
        }
        _ => match focus {
            TaskField::Title => handled = text_input(&mut form.title, key),
            TaskField::Labels => handled = text_input(&mut form.labels, key),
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

fn submit_task(app: &mut App, mut form: Box<TaskForm>) -> bool {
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
    let request = json!({
        "title": title,
        "scheduled": form.start().map(|day| day.to_string()),
        "floating": form.when == When::Someday,
        "labels": form.labels.trim(),
        "recurrence": rule.unwrap_or(None),
    });
    match app.add("add_task", request, &title, false) {
        Ok(()) => {}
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
}

#[derive(Clone, Debug)]
pub struct HabitForm {
    pub title: String,
    pub kind: HabitKind,
    pub goal: String,
    pub unit: String,
    pub days: u32,
    pub focus: HabitField,
    pub error: Option<String>,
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
            error: None,
        }
    }

    /// Goal and Unit are hidden for Check.
    fn fields(&self) -> Vec<HabitField> {
        if self.kind == HabitKind::Check {
            vec![HabitField::Title, HabitField::Kind, HabitField::Days]
        } else {
            vec![
                HabitField::Title,
                HabitField::Kind,
                HabitField::Goal,
                HabitField::Unit,
                HabitField::Days,
            ]
        }
    }

    fn move_focus(&mut self, delta: isize) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(fields.len() as isize) as usize;
        self.focus = fields[next];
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

pub fn handle_habit(app: &mut App, mut form: HabitForm, key: KeyEvent) -> bool {
    let focus = form.focus;
    let mut handled = true;
    match key.code {
        KeyCode::Esc => {
            app.info("Cancelled, nothing written");
            return true;
        }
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
                _ => {}
            }
        }
        _ => match focus {
            HabitField::Title => handled = text_input(&mut form.title, key),
            HabitField::Unit => handled = text_input(&mut form.unit, key),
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

fn submit_habit(app: &mut App, mut form: HabitForm) -> bool {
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
        "kind": match form.kind {
            HabitKind::Check => "check",
            HabitKind::Target => "target",
            HabitKind::Limit => "limit",
        },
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
        Span::styled(format!("{label:<8}"), theme::bold()),
    ];
    spans.append(&mut value);
    spans.push(Span::raw(" ".repeat(VALUE_WIDTH.saturating_sub(width) + 1)));
    spans.push(Span::styled(format!("[{keys}]"), theme::muted()));
    Line::from(spans)
}

fn text_value(text: &str, focused: bool) -> (Vec<Span<'static>>, usize) {
    let keep = 30;
    let count = text.chars().count();
    let tail: String = text.chars().skip(count.saturating_sub(keep)).collect();
    let shown = if focused { format!("{tail}_") } else { tail };
    let width = shown.chars().count();
    (vec![Span::styled(shown, theme::bold())], width)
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
    if let Some(picker) = &form.picker {
        return (
            "New task: pick a date".into(),
            picker_lines(picker, today, "Enter  Use this date"),
        );
    }
    let at = |field| form.focus == field;
    let mut lines = Vec::new();

    let (value, width) = text_value(&form.title, at(TaskField::Title));
    lines.push(row(
        at(TaskField::Title),
        "Title",
        value,
        width,
        "type · Backspace",
    ));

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
    if form.when == When::Someday {
        lines.push(Line::styled(
            "          Someday tasks cannot repeat (a repeat needs a start date)",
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

    let (value, width) = text_value(&form.labels, at(TaskField::Labels));
    lines.push(row(
        at(TaskField::Labels),
        "Labels",
        value,
        width,
        "tags  +project  @context",
    ));
    lines.push(Line::from(""));
    lines.push(Line::styled(form.preview(), theme::accent()));
    lines.extend(buttons(&form.error, "Create"));
    ("New task".into(), lines)
}

fn plural(count: u32) -> &'static str {
    if count == 1 { "" } else { "s" }
}

pub fn habit_view(form: &HabitForm) -> (String, Vec<Line<'static>>) {
    let at = |field| form.focus == field;
    let mut lines = Vec::new();

    let (value, width) = text_value(&form.title, at(HabitField::Title));
    lines.push(row(
        at(HabitField::Title),
        "Title",
        value,
        width,
        "type · Backspace",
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
        let (value, width) = text_value(&form.goal, at(HabitField::Goal));
        lines.push(row(
            at(HabitField::Goal),
            "Goal",
            value,
            width,
            "digits . · Backspace",
        ));
        let (value, width) = text_value(&form.unit, at(HabitField::Unit));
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
    lines.push(Line::from(""));
    lines.extend(buttons(&form.error, "Create"));
    ("New habit".into(), lines)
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
        let rule = build_rrule(start, repeat, every, days).unwrap();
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
        assert_eq!(build_rrule(day(2026, 3, 1), Repeat::None, 1, &[]), None);
    }
}
