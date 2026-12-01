//! The Habits view (PRD section 4). Rows, values, completion and rates all come from
//! the engine's `snapshot.habits`; this file lays them out and turns keys into
//! `habit_value` / `habit_clear` / `habit_check` commands for the logging day.
use crate::app::App;
use crate::engine::{DaySnapshot, HabitKind, HabitRow, Range};
use crate::prompt::{NumberPrompt, Prompt};
use crate::theme;
use chrono::{Duration, NaiveDate};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};
use serde_json::json;

pub struct HabitsState {
    pub rows: Vec<HabitRow>,
    /// Mean rate over the current range, from the engine.
    pub rate: f64,
    pub cursor: usize,
    /// Logging day is yesterday instead of today (`y` toggles).
    pub yesterday: bool,
    /// Per-row rate column visible (`s` cycles week / month / all, then off).
    pub stats: bool,
    pub range: Range,
}

impl HabitsState {
    pub fn new() -> Self {
        HabitsState {
            rows: Vec::new(),
            rate: 0.0,
            cursor: 0,
            yesterday: false,
            stats: false,
            range: Range::Week,
        }
    }

    pub fn day(&self, today: NaiveDate) -> NaiveDate {
        if self.yesterday {
            today - Duration::days(1)
        } else {
            today
        }
    }

    pub fn selected(&self) -> Option<&HabitRow> {
        self.rows.get(self.cursor)
    }

    /// Take the habits from a snapshot, keeping the cursor on the same habit.
    pub fn set(&mut self, snapshot: &DaySnapshot) {
        let anchor = self.selected().map(|row| row.id.clone());
        self.rows = snapshot.habits.clone();
        self.rate = snapshot.habit_rate;
        if let Some(anchor) = anchor
            && let Some(found) = self.rows.iter().position(|row| row.id == anchor)
        {
            self.cursor = found;
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    fn step(&mut self, delta: isize) {
        let last = self.rows.len().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }
}

impl Default for HabitsState {
    fn default() -> Self {
        Self::new()
    }
}

/// `8`, `2.5`: no trailing `.0`.
pub fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

const METER: usize = 10;

fn meter(row: &HabitRow) -> Option<(String, Style)> {
    let goal = row.goal.filter(|goal| *goal > 0.0)?;
    let value = row.value.unwrap_or(0.0);
    let ratio = value / goal;
    let filled = ((ratio.clamp(0.0, 1.0) * METER as f64).round() as usize).min(METER);
    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(METER - filled));
    let style = match row.kind {
        HabitKind::Target if row.completed => theme::success(),
        HabitKind::Target => theme::text(),
        // Limit drains: <=50% fine, <=80% careful, at the limit it is red.
        _ if ratio >= 1.0 => theme::error(),
        _ if ratio > 0.5 => theme::warning(),
        _ => theme::success(),
    };
    Some((bar, style))
}

fn row_line(row: &HabitRow, stats: bool, width: usize) -> Line<'static> {
    let (mark, mark_style) = if row.completed {
        ("[x]", theme::completed())
    } else {
        ("[ ]", theme::text())
    };
    let mut meta: Vec<Span<'static>> = Vec::new();
    if row.kind != HabitKind::Check {
        let value = row.value.map_or("-".to_owned(), format_number);
        let goal = row.goal.map_or(String::new(), format_number);
        let unit = row.unit.as_deref().unwrap_or("");
        meta.push(Span::styled(
            format!("{value}/{goal} {unit}").trim_end().to_owned(),
            theme::text(),
        ));
        meta.push(Span::raw("  "));
        if let Some((bar, style)) = meter(row) {
            meta.push(Span::styled(bar, style));
        }
    }
    if stats {
        meta.push(Span::raw("  "));
        meta.push(Span::styled(
            format!("{:>3.0}%", row.rate * 100.0),
            theme::rate(row.rate),
        ));
        meta.push(Span::styled(
            format!(" {}/{}d", row.completed_days, row.eligible_days),
            theme::muted(),
        ));
    }
    let meta_width: usize = meta.iter().map(Span::width).sum();
    let room = width.saturating_sub(4 + meta_width + 1).max(8);
    let title: String = row.title.chars().take(room).collect();
    let pad = width.saturating_sub(4 + title.chars().count() + meta_width);
    let mut spans = vec![
        Span::styled(format!("{mark} "), mark_style),
        Span::styled(
            title,
            if row.completed {
                theme::muted()
            } else {
                theme::text()
            },
        ),
        Span::raw(" ".repeat(pad)),
    ];
    spans.extend(meta);
    Line::from(spans)
}

fn title_line(app: &App, width: usize) -> Line<'static> {
    let state = &app.habits;
    let done = state.rows.iter().filter(|row| row.completed).count();
    let day = if state.yesterday {
        "Yesterday"
    } else {
        "Today"
    };
    let left = format!(" {day} ({done}/{})", state.rows.len());
    let right = if state.stats {
        format!(
            "{} {:.0}%",
            state.range.label(),
            (state.rate * 100.0).round()
        )
    } else {
        String::new()
    };
    let pad = width.saturating_sub(left.chars().count() + right.chars().count() + 1);
    Line::from(vec![
        Span::styled(left, theme::accent()),
        Span::raw(" ".repeat(pad)),
        Span::styled(right, theme::rate(state.rate)),
    ])
}

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    let width = usize::from(area.width);
    if area.height == 0 {
        return;
    }
    frame.render_widget(
        Paragraph::new(title_line(app, width)),
        Rect { height: 1, ..area },
    );
    let body = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    let rows = usize::from(body.height);
    if rows == 0 {
        return;
    }
    if app.today.snapshot().is_none() {
        frame.render_widget(
            Paragraph::new(Line::styled(" loading…", theme::muted())),
            body,
        );
        return;
    }
    let state = &app.habits;
    if state.rows.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(" no habits", theme::muted())),
            body,
        );
        return;
    }
    let offset = if state.rows.len() <= rows {
        0
    } else {
        state
            .cursor
            .saturating_sub(rows / 2)
            .min(state.rows.len() - rows)
    };
    let lines: Vec<Line> = state
        .rows
        .iter()
        .enumerate()
        .skip(offset)
        .take(rows)
        .map(|(position, row)| {
            let mut line = row_line(row, state.stats, width.saturating_sub(1));
            if position == state.cursor {
                line = line.patch_style(theme::selected());
            }
            line
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), body);
}

/// Habits keys. Returns true when the key was consumed.
pub fn handle_key(app: &mut App, key: KeyEvent) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => app.habits.step(1),
        KeyCode::Char('k') | KeyCode::Up => app.habits.step(-1),
        KeyCode::Char('g') | KeyCode::Home => app.habits.cursor = 0,
        KeyCode::Char('G') | KeyCode::End => {
            app.habits.cursor = app.habits.rows.len().saturating_sub(1);
        }
        KeyCode::Char('y') => {
            app.habits.yesterday = !app.habits.yesterday;
            app.resnapshot();
        }
        KeyCode::Char('s') => {
            let state = &mut app.habits;
            match (state.stats, state.range) {
                (false, _) => state.stats = true,
                (true, Range::Week) => state.range = Range::Month,
                (true, Range::Month) => state.range = Range::All,
                (true, Range::All) => {
                    state.stats = false;
                    state.range = Range::Week;
                }
            }
            app.resnapshot();
        }
        KeyCode::Char('+') => bump(app, 1.0),
        KeyCode::Char('-') => bump(app, -1.0),
        KeyCode::Char('a') => crate::create::open_habit(app),
        KeyCode::Char('e') => crate::create::open_edit_habit(app),
        KeyCode::Char('=') => open_number_prompt(app),
        KeyCode::Char(' ') => toggle_check(app),
        _ => return false,
    }
    true
}

fn log_day(app: &App) -> NaiveDate {
    app.habits.day(app.clock.today())
}

/// `+` / `-`: one step from the recorded value, floored at 0. A recorded 0 is
/// data, so `-` on an absent value records 0 rather than clearing.
fn bump(app: &mut App, delta: f64) {
    let Some(row) = app.habits.selected().cloned() else {
        return;
    };
    if row.kind == HabitKind::Check {
        app.info("check habit: space toggles it");
        return;
    }
    let value = (row.value.unwrap_or(0.0) + delta).max(0.0);
    let day = log_day(app);
    let command = json!({"kind": "habit_value", "date": day.to_string(), "value": value});
    let label = format!(
        "Set \"{}\" to {} for {}",
        row.title,
        format_number(value),
        day
    );
    app.write(&row.id, command, &label);
}

fn open_number_prompt(app: &mut App) {
    let Some(row) = app.habits.selected() else {
        return;
    };
    if row.kind == HabitKind::Check {
        app.info("check habit: space toggles it");
        return;
    }
    app.prompt = Some(Prompt::Number(NumberPrompt {
        id: row.id.clone(),
        title: row.title.clone(),
        day: log_day(app),
        text: String::new(),
        detail: {
            let kind = if row.kind == HabitKind::Limit {
                "limit"
            } else {
                "target"
            };
            let unit = row.unit.as_deref().unwrap_or("");
            match row.goal {
                Some(goal) => format!("{kind} {} {unit}", format_number(goal))
                    .trim_end()
                    .to_owned(),
                None => kind.to_owned(),
            }
        },
    }));
}

fn toggle_check(app: &mut App) {
    let Some(row) = app.habits.selected().cloned() else {
        return;
    };
    if row.kind != HabitKind::Check {
        app.info("numeric habit: use + - =");
        return;
    }
    let day = log_day(app);
    let command =
        json!({"kind": "habit_check", "date": day.to_string(), "completed": !row.completed});
    let label = format!(
        "{} \"{}\" for {}",
        if row.completed {
            "Unchecked"
        } else {
            "Checked"
        },
        row.title,
        day
    );
    app.write(&row.id, command, &label);
}
