//! Modal prompts: the time-log stepper (PRD section 5) and the habit number entry.
//! A prompt owns every key while it is open and draws as a centered dialog.
use crate::app::App;
use crate::field;
use crate::theme;
use chrono::{Datelike, Duration, NaiveDate};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};
use serde_json::json;

pub const MIN_MINUTES: u32 = 5;
pub const MAX_MINUTES: u32 = 480;
pub const DEFAULT_MINUTES: u32 = 15;

#[derive(Clone, Debug)]
pub struct LogPrompt {
    pub id: String,
    pub title: String,
    pub minutes: u32,
    pub log_day: NaiveDate,
    /// The row's own completion date, used when logging and finishing.
    pub completion_date: String,
    pub finish: bool,
}

#[derive(Clone, Debug)]
pub struct NumberPrompt {
    pub id: String,
    pub title: String,
    pub day: NaiveDate,
    pub text: String,
    /// e.g. `target 4 glasses`, shown in the dialog.
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Month,
    Day,
    Year,
}

/// Explicit month/day/year picker, typed digits or arrows, with a live preview.
#[derive(Clone, Debug)]
pub struct Picker {
    pub month: u32,
    pub year: i32,
    pub day: u32,
    pub focus: Field,
    /// Digits typed into the focused field so far (cleared on field change).
    typed: String,
}

#[derive(Clone, Debug)]
pub enum MoveMode {
    /// The three options; the index is the highlighted one.
    Options(usize),
    Picker(Picker),
}

#[derive(Clone, Debug)]
pub struct MovePrompt {
    pub id: String,
    pub title: String,
    pub instance_date: Option<String>,
    pub mode: MoveMode,
}

#[derive(Clone, Debug)]
pub struct ContextPrompt {
    pub day: NaiveDate,
    pub text: String,
    pub caret: Option<usize>,
}

/// The `#` popup: every known label with its count, filtered by typing.
#[derive(Clone, Debug)]
pub struct LabelPopup {
    catalog: crate::suggest::Catalog,
    pub typed: String,
    pub cursor: usize,
}

#[derive(Clone, Debug)]
pub enum Prompt {
    Log(LogPrompt),
    Number(NumberPrompt),
    Move(MovePrompt),
    Context(ContextPrompt),
    Labels(LabelPopup),
    NewTask(Box<crate::create::TaskForm>),
    NewHabit(crate::create::HabitForm),
}

fn month_len(month: u32) -> u32 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Picker {
    /// Explicit year keeps past dates available instead of rolling them forward.
    pub fn date(&self) -> NaiveDate {
        let day = (1..=self.day)
            .rev()
            .find_map(|d| NaiveDate::from_ymd_opt(self.year, self.month, d));
        day.unwrap_or_else(|| {
            NaiveDate::from_ymd_opt(self.year, self.month, 1).expect("valid picker month/year")
        })
    }

    pub fn new(today: NaiveDate) -> Picker {
        Picker::at(today)
    }

    /// A picker showing this month and day.
    pub fn at(date: NaiveDate) -> Picker {
        Picker {
            month: date.month(),
            year: date.year(),
            day: date.day(),
            focus: Field::Month,
            typed: String::new(),
        }
    }

    pub fn switch(&mut self) {
        self.focus = match self.focus {
            Field::Month => Field::Day,
            Field::Day => Field::Year,
            Field::Year => Field::Month,
        };
        self.typed.clear();
    }

    pub fn switch_back(&mut self) {
        self.focus = match self.focus {
            Field::Month => Field::Year,
            Field::Day => Field::Month,
            Field::Year => Field::Day,
        };
        self.typed.clear();
    }

    pub fn bump(&mut self, up: bool) {
        self.typed.clear();
        let step = |value: u32, max: u32| {
            if up {
                if value >= max { 1 } else { value + 1 }
            } else if value <= 1 {
                max
            } else {
                value - 1
            }
        };
        match self.focus {
            Field::Month => self.month = step(self.month, 12),
            Field::Day => self.day = step(self.day, month_len(self.month)),
            Field::Year => self.year = (self.year + if up { 1 } else { -1 }).clamp(1, 9999),
        }
        self.day = self.day.min(month_len(self.month));
    }

    /// Type one digit into the focused field. Month jumps to Day once it cannot
    /// take another digit.
    pub fn digit(&mut self, digit: u32) {
        if self.focus == Field::Year {
            if self.typed.len() >= 4 {
                self.typed.clear();
            }
            self.typed.push(char::from_digit(digit, 10).unwrap_or('0'));
            if let Ok(year) = self.typed.parse::<i32>() {
                self.year = year.max(1);
            }
            return;
        }
        let (cap, limit) = match self.focus {
            Field::Month => (12, 12),
            // "31" typed into February still reads 31, then clamps to the month.
            Field::Day => (month_len(self.month), 31),
            Field::Year => unreachable!(),
        };
        let mut text = format!("{}{digit}", self.typed);
        if text.len() > 2 || text.parse::<u32>().is_ok_and(|v| v > limit) {
            text = digit.to_string();
        }
        let value = text.parse::<u32>().unwrap_or(0);
        let full = text.len() == 2 || value * 10 > limit;
        if value >= 1 {
            match self.focus {
                Field::Month => self.month = value,
                Field::Day => self.day = value.min(cap),
                Field::Year => unreachable!(),
            }
        }
        self.day = self.day.min(month_len(self.month));
        self.typed = text;
        if full {
            if self.focus == Field::Month {
                self.focus = Field::Day;
            }
            self.typed.clear();
        }
    }
}

/// Short hint-line text while a dialog is open (the dialog itself lists the keys).
pub fn hint(prompt: &Prompt) -> Line<'static> {
    let text = match prompt {
        Prompt::Move(MovePrompt {
            mode: MoveMode::Picker(_),
            ..
        }) => " enter move  esc back  left/right field  up/down change  or type digits",
        Prompt::Move(_) => " t today  m tomorrow  d date  f float  y yesterday  esc cancel",
        Prompt::Labels(_) => " type to filter  up/down choose  enter filter Today  esc cancel",
        Prompt::NewTask(form) if form.parent_picker.is_some() => {
            " type to search  up/down choose  enter select parent  esc back"
        }
        Prompt::NewTask(form) if form.picker.is_some() => {
            " enter use date  esc back  left/right field  up/down change  or type digits"
        }
        Prompt::NewTask(form) if form.edit.is_some() => {
            " tab/shift-tab next field  left/right change  enter save  ctrl+d delete  esc cancel"
        }
        Prompt::NewHabit(form) if form.edit.is_some() => {
            " tab/shift-tab next field  left/right change  enter save  ctrl+d delete  esc cancel"
        }
        Prompt::NewTask(_) | Prompt::NewHabit(_) => {
            " tab/shift-tab next field  left/right change  enter create  esc cancel"
        }
        _ => " enter confirm  esc cancel",
    };
    Line::styled(text, theme::muted())
}

fn day_label(day: NaiveDate, today: NaiveDate) -> String {
    crate::dates::day_name(day, today)
}

/// Centered rect of at most `width` x `height`, clipped to `area`.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// Dim what is behind the dialog, clear its rectangle, draw the bordered frame
/// and return the inner area.
pub fn modal_frame(frame: &mut Frame, backdrop: Rect, rect: Rect, title: &str) -> Rect {
    frame
        .buffer_mut()
        .set_style(backdrop, Style::new().add_modifier(Modifier::DIM));
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .title(Line::styled(format!(" {title} "), theme::bold()))
        .border_style(theme::accent());
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    inner
}

/// Draw the open dialog over `backdrop` (the list stays visible, dimmed).
pub fn render(frame: &mut Frame, backdrop: Rect, prompt: &Prompt, today: NaiveDate) {
    let (title, lines, height) = match prompt {
        Prompt::Log(log) => (format!("Log time: {}", log.title), log_lines(log, today), 9),
        Prompt::Number(number) => (
            format!("Habit value: {}", number.title),
            number_lines(number),
            9,
        ),
        Prompt::Move(mv) => (
            format!("Move \"{}\"", crate::today::fit(&mv.title, 44)),
            move_lines(mv, today),
            match mv.mode {
                MoveMode::Options(_) => 10,
                MoveMode::Picker(_) => 9,
            },
        ),
        Prompt::Context(ctx) => (
            format!("Context for {}", day_label(ctx.day, today)),
            context_lines(ctx),
            7,
        ),
        Prompt::Labels(popup) => {
            let lines = label_lines(popup);
            let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
            ("Known labels".to_owned(), lines, height)
        }
        Prompt::NewTask(form) => {
            let (title, lines) = crate::create::task_view(form, today);
            let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
            (title, lines, height)
        }
        Prompt::NewHabit(form) => {
            let (title, lines) = crate::create::habit_view(form);
            let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
            (title, lines, height)
        }
    };
    let width = match prompt {
        Prompt::NewTask(_) | Prompt::NewHabit(_) => 84,
        _ => 66,
    };
    let rect = centered(backdrop, width, height);
    let inner = modal_frame(frame, backdrop, rect, &title);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn log_lines(log: &LogPrompt, today: NaiveDate) -> Vec<Line<'static>> {
    let enter = if log.finish { "Log & complete" } else { "Log" };
    vec![
        Line::from(vec![
            Span::styled("Minutes", theme::focus_label()),
            Span::styled(format!(": {}   ", log.minutes), theme::bold()),
            Span::styled("[←/h −5  →/l +5  H −15  L +15]", theme::muted()),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("Day", theme::focus_label()),
            Span::styled(
                format!(": {}   ", day_label(log.log_day, today)),
                theme::bold(),
            ),
            Span::styled("[t today · y yesterday · [ ] step]", theme::muted()),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                format!(
                    "[{}] Also mark complete   ",
                    if log.finish { "x" } else { " " }
                ),
                theme::bold(),
            ),
            Span::styled("[c toggle]", theme::muted()),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(format!("Enter  {enter}"), theme::accent()),
            Span::raw("     "),
            Span::styled("Esc  Cancel", theme::accent()),
        ]),
    ]
}

fn move_lines(mv: &MovePrompt, today: NaiveDate) -> Vec<Line<'static>> {
    let cancel = Line::styled("Esc  Cancel", theme::accent());
    match &mv.mode {
        MoveMode::Options(selected) => {
            let tomorrow = today + Duration::days(1);
            let options = [
                format!("t  Today ({})", day_label(today, today)),
                format!("m  Tomorrow ({})", day_label(tomorrow, today)),
                "d  Date Picker…".to_owned(),
                "f  Float".to_owned(),
                "y  Yesterday".to_owned(),
            ];
            let mut lines: Vec<Line<'static>> = options
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    if index == *selected {
                        Line::styled(format!("▸ {text}"), theme::selected())
                    } else {
                        Line::styled(format!("  {text}"), theme::bold())
                    }
                })
                .collect();
            lines.push(Line::styled("↑/↓ then Enter also works", theme::muted()));
            lines.push(Line::from(""));
            lines.push(cancel);
            lines
        }
        MoveMode::Picker(picker) => picker_lines(picker, today, "Enter  Move"),
    }
}

/// Date picker body, shared by the Move and New task dialogs.
pub fn picker_lines(picker: &Picker, _today: NaiveDate, enter: &str) -> Vec<Line<'static>> {
    let field = |label: &str, value: u32, on: bool| {
        let style = if on { theme::selected() } else { theme::bold() };
        Span::styled(format!(" {label} {value:02} "), style)
    };
    let target = picker.date();
    vec![
        Line::from(vec![
            field("Month", picker.month, picker.focus == Field::Month),
            Span::raw("   "),
            field("Day", picker.day, picker.focus == Field::Day),
            Span::raw("   "),
            field("Year", picker.year as u32, picker.focus == Field::Year),
        ]),
        Line::from(""),
        Line::styled(
            format!("→ {}", target.format("%a %b %-d, %Y")),
            theme::accent(),
        ),
        Line::from(""),
        Line::styled(
            "←/→ or Tab: field   ↑/↓: change   or type digits",
            theme::muted(),
        ),
        Line::from(vec![
            Span::styled(enter.to_owned(), theme::accent()),
            Span::raw("     "),
            Span::styled("Esc  Back", theme::accent()),
        ]),
    ]
}

fn label_lines(popup: &LabelPopup) -> Vec<Line<'static>> {
    let all = popup.catalog.filter_labels(&popup.typed);
    let mut lines = vec![
        Line::styled(format!("Filter: {}_", popup.typed), theme::bold()),
        Line::from(""),
    ];
    if all.is_empty() {
        lines.push(Line::styled("  nothing matches", theme::muted()));
    }
    // A window of 12 around the cursor keeps long vocabularies on screen.
    let shown = 12;
    let start = popup
        .cursor
        .saturating_sub(shown - 1)
        .min(all.len().saturating_sub(shown));
    for (index, label) in all.iter().enumerate().skip(start).take(shown) {
        let text = format!(
            "{}{:<24} {:>3}",
            if index == popup.cursor { "▸ " } else { "  " },
            label.word(),
            label.count
        );
        lines.push(if index == popup.cursor {
            Line::styled(text, theme::selected())
        } else {
            Line::styled(text, theme::bold())
        });
    }
    lines.push(Line::from(""));
    lines.push(Line::styled(
        "Enter  Filter Today     Esc  Cancel     +x projects  @x contexts",
        theme::accent(),
    ));
    lines
}

/// `#` on Today: the known-labels popup.
pub fn open_labels(app: &mut App) {
    app.prompt = Some(Prompt::Labels(LabelPopup {
        catalog: app.catalog(),
        typed: String::new(),
        cursor: 0,
    }));
}

fn handle_labels(app: &mut App, mut popup: LabelPopup, key: KeyEvent) -> bool {
    let count = popup.catalog.filter_labels(&popup.typed).len();
    match key.code {
        KeyCode::Esc => return true,
        KeyCode::Up => popup.cursor = popup.cursor.saturating_sub(1),
        KeyCode::Down => popup.cursor = (popup.cursor + 1).min(count.saturating_sub(1)),
        KeyCode::PageUp => popup.cursor = popup.cursor.saturating_sub(10),
        KeyCode::PageDown => popup.cursor = (popup.cursor + 10).min(count.saturating_sub(1)),
        KeyCode::Backspace => {
            popup.typed.pop();
            popup.cursor = 0;
        }
        KeyCode::Char(ch)
            if !key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL) =>
        {
            popup.typed.push(ch);
            popup.cursor = 0;
        }
        KeyCode::Enter => {
            let picked = popup
                .catalog
                .filter_labels(&popup.typed)
                .get(popup.cursor)
                .map(|label| crate::suggest::LabelFilter {
                    kind: label.kind,
                    name: label.name.clone(),
                });
            if let Some(filter) = picked {
                app.info(&format!("filter: {}", filter.word()));
                app.today.filter = Some(filter);
                app.today.cursor = 0;
                return true;
            }
        }
        _ => {
            app.prompt = Some(Prompt::Labels(popup));
            return false;
        }
    }
    app.prompt = Some(Prompt::Labels(popup));
    true
}

fn context_lines(ctx: &ContextPrompt) -> Vec<Line<'static>> {
    let (shown, _) = field::spans(&ctx.text, ctx.caret, true, 56);
    vec![
        Line::from(shown),
        Line::from(""),
        Line::from(vec![
            Span::styled("Enter  Save", theme::accent()),
            Span::raw("   "),
            Span::styled("Esc  Cancel", theme::accent()),
        ]),
        Line::styled("Empty + Enter  Remove this day's entry", theme::muted()),
    ]
}

fn number_lines(number: &NumberPrompt) -> Vec<Line<'static>> {
    let input = if number.text.is_empty() {
        "___".to_owned()
    } else {
        format!("{}_", number.text)
    };
    vec![
        Line::styled(
            format!("Value for {} ({}): {input}", number.title, number.detail),
            theme::bold(),
        ),
        Line::styled(format!("Day: {}", number.day), theme::muted()),
        Line::from(""),
        Line::from(vec![
            Span::styled("Enter  Save", theme::accent()),
            Span::raw("   "),
            Span::styled("Esc  Cancel", theme::accent()),
        ]),
        Line::styled("Empty + Enter  Clear (no entry)", theme::accent()),
        Line::styled("0 = recorded zero", theme::muted()),
    ]
}

/// Open the stepper on the selected Today row. The log day starts at the viewed
/// day, never in the future.
pub fn open_log(app: &mut App, finish: bool) {
    let Some(row) = app.today.selected_row() else {
        return;
    };
    let log_day = app.today.day.min(app.clock.today());
    app.prompt = Some(Prompt::Log(LogPrompt {
        id: row.id.clone(),
        title: row.title.clone(),
        minutes: DEFAULT_MINUTES,
        log_day,
        completion_date: row.completion_date.clone(),
        finish,
    }));
}

/// `m` on a Today row: the move dialog.
pub fn open_move(app: &mut App) {
    let Some(row) = app.today.selected_row() else {
        return;
    };
    app.prompt = Some(Prompt::Move(MovePrompt {
        id: row.id.clone(),
        title: row.title.clone(),
        instance_date: row.instance_date.clone(),
        mode: MoveMode::Options(0),
    }));
}

/// `c` on Today: edit the viewed day's context entry.
pub fn open_context(app: &mut App) {
    app.prompt = Some(Prompt::Context(ContextPrompt {
        day: app.today.day,
        text: app.context.clone(),
        caret: None,
    }));
}

/// Route one key to the open prompt. Anything unknown is ignored; `esc` closes.
pub fn handle_key(app: &mut App, key: KeyEvent) -> bool {
    let Some(prompt) = app.prompt.take() else {
        return false;
    };
    match prompt {
        Prompt::Log(log) => handle_log(app, log, key),
        Prompt::Number(number) => handle_number(app, number, key),
        Prompt::Move(mv) => handle_move(app, mv, key),
        Prompt::Context(ctx) => handle_context(app, ctx, key),
        Prompt::Labels(popup) => handle_labels(app, popup, key),
        Prompt::NewTask(form) => crate::create::handle_task(app, form, key),
        Prompt::NewHabit(form) => crate::create::handle_habit(app, form, key),
    }
}

fn handle_move(app: &mut App, mut mv: MovePrompt, key: KeyEvent) -> bool {
    let today = app.clock.today();
    let mut target = None;
    match &mut mv.mode {
        MoveMode::Options(selected) => match key.code {
            KeyCode::Esc => {
                app.info("Cancelled, nothing written");
                return true;
            }
            KeyCode::Up => *selected = (*selected + 4) % 5,
            KeyCode::Down => *selected = (*selected + 1) % 5,
            KeyCode::Char('t') => target = Some(today),
            KeyCode::Char('m') => target = Some(today + Duration::days(1)),
            KeyCode::Char('d') => mv.mode = MoveMode::Picker(Picker::new(today)),
            KeyCode::Char('y') => target = Some(today - Duration::days(1)),
            KeyCode::Char('f') => {
                app.write(
                    &mv.id,
                    json!({"kind":"edit", "floating":true}),
                    &format!("Floated \"{}\"", mv.title),
                );
                return true;
            }
            KeyCode::Enter => match *selected {
                0 => target = Some(today),
                1 => target = Some(today + Duration::days(1)),
                2 => mv.mode = MoveMode::Picker(Picker::new(today)),
                3 => {
                    app.write(
                        &mv.id,
                        json!({"kind":"edit", "floating":true}),
                        &format!("Floated \"{}\"", mv.title),
                    );
                    return true;
                }
                _ => target = Some(today - Duration::days(1)),
            },
            _ => {
                app.prompt = Some(Prompt::Move(mv));
                return false;
            }
        },
        MoveMode::Picker(picker) => match key.code {
            KeyCode::Esc => mv.mode = MoveMode::Options(2),
            KeyCode::Right | KeyCode::Tab => picker.switch(),
            KeyCode::Left | KeyCode::BackTab => picker.switch_back(),
            KeyCode::Up => picker.bump(true),
            KeyCode::Down => picker.bump(false),
            KeyCode::Char(ch) if ch.is_ascii_digit() => picker.digit(ch.to_digit(10).unwrap_or(0)),
            KeyCode::Enter => target = Some(picker.date()),
            _ => {
                app.prompt = Some(Prompt::Move(mv));
                return false;
            }
        },
    }
    match target {
        Some(target) => crate::today::move_task(app, &mv.id, &mv.title, mv.instance_date, target),
        None => app.prompt = Some(Prompt::Move(mv)),
    }
    true
}

fn handle_context(app: &mut App, mut ctx: ContextPrompt, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => app.info("Cancelled, nothing written"),
        KeyCode::Enter => app.save_context(ctx.day, ctx.text.trim()),
        _ => {
            let handled = field::edit(&mut ctx.text, &mut ctx.caret, key);
            app.prompt = Some(Prompt::Context(ctx));
            return handled;
        }
    }
    true
}

fn handle_log(app: &mut App, mut log: LogPrompt, key: KeyEvent) -> bool {
    let mut handled = true;
    let today = app.clock.today();
    let step = |minutes: u32, delta: i32| {
        u32::try_from(
            (i64::from(minutes) + i64::from(delta))
                .clamp(i64::from(MIN_MINUTES), i64::from(MAX_MINUTES)),
        )
        .unwrap_or(minutes)
    };
    match key.code {
        KeyCode::Esc => {
            app.info("Cancelled, nothing written");
            return true;
        }
        KeyCode::Char('h') | KeyCode::Left => log.minutes = step(log.minutes, -5),
        KeyCode::Char('l') | KeyCode::Right => log.minutes = step(log.minutes, 5),
        KeyCode::Char('H') => log.minutes = step(log.minutes, -15),
        KeyCode::Char('L') => log.minutes = step(log.minutes, 15),
        KeyCode::Char('t') => log.log_day = today,
        KeyCode::Char('y') => log.log_day = today - Duration::days(1),
        KeyCode::Char('[') => log.log_day -= Duration::days(1),
        KeyCode::Char(']') => log.log_day = (log.log_day + Duration::days(1)).min(today),
        KeyCode::Char('c') => log.finish = !log.finish,
        KeyCode::Enter => {
            submit_log(app, &log);
            return true;
        }
        _ => handled = false,
    }
    app.prompt = Some(Prompt::Log(log));
    handled
}

fn submit_log(app: &mut App, log: &LogPrompt) {
    let (command, label) = if log.finish {
        (
            json!({
                "kind": "log_and_finish",
                "log_date": log.log_day.to_string(),
                "completion_date": log.completion_date,
                "minutes": log.minutes,
                "note": null,
            }),
            format!(
                "Logged {}m on \"{}\" and completed it",
                log.minutes, log.title
            ),
        )
    } else {
        (
            json!({
                "kind": "append_time",
                "date": log.log_day.to_string(),
                "minutes": log.minutes,
                "note": null,
            }),
            format!("Logged {}m on \"{}\"", log.minutes, log.title),
        )
    };
    app.write(&log.id, command, &label);
}

fn handle_number(app: &mut App, mut number: NumberPrompt, key: KeyEvent) -> bool {
    let mut handled = true;
    match key.code {
        KeyCode::Esc => {
            app.info("Cancelled, nothing written");
            return true;
        }
        KeyCode::Backspace => {
            number.text.pop();
        }
        KeyCode::Char(ch) if ch.is_ascii_digit() => number.text.push(ch),
        KeyCode::Char('.') if !number.text.contains('.') => number.text.push('.'),
        KeyCode::Enter => {
            submit_number(app, &number);
            return true;
        }
        _ => handled = false,
    }
    app.prompt = Some(Prompt::Number(number));
    handled
}

/// Empty input clears the key (absent is not zero); `0` records a zero.
fn submit_number(app: &mut App, number: &NumberPrompt) {
    let text = number.text.trim();
    let date = number.day.to_string();
    if text.is_empty() {
        let command = json!({"kind": "habit_clear", "date": date});
        app.write(
            &number.id,
            command,
            &format!("Cleared \"{}\" for {}", number.title, number.day),
        );
        return;
    }
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() && value >= 0.0 => {
            let command = json!({"kind": "habit_value", "date": date, "value": value});
            app.write(
                &number.id,
                command,
                &format!("Set \"{}\" to {text} for {}", number.title, number.day),
            );
        }
        _ => app.error(&format!("not a number: {text}")),
    }
}
