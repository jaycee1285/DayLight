//! The Today view (PRD section 3): engine rows grouped Now / Past / Upcoming /
//! Wrapped in the engine's own order. This file only lays out and routes keys;
//! grouping, sorting, completion and minutes all arrive precomputed.
use crate::app::App;
use crate::dates::{day_name, iso_day_name};
use crate::engine::{DaySnapshot, Group, Row};
use crate::prompt;
use crate::suggest::LabelFilter;
use crate::theme;
use chrono::{Duration, NaiveDate};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Header(Group),
    /// Index into `TodayState::rows()`.
    Row(usize),
}

pub struct TodayState {
    pub day: NaiveDate,
    snapshot: Option<DaySnapshot>,
    pub cursor: usize,
    /// Now and Past open (Past is the accountability debt); Upcoming and
    /// Wrapped collapsed with their counts visible.
    expanded: [bool; 4],
    /// `#` picked a label: only rows carrying it are listed.
    pub filter: Option<LabelFilter>,
}

fn slot(group: Group) -> usize {
    Group::ALL.iter().position(|g| *g == group).unwrap_or(0)
}

impl TodayState {
    pub fn new(day: NaiveDate) -> Self {
        TodayState {
            day,
            snapshot: None,
            cursor: 0,
            expanded: [true, true, false, false],
            filter: None,
        }
    }

    pub fn snapshot(&self) -> Option<&DaySnapshot> {
        self.snapshot.as_ref()
    }

    pub fn rows(&self) -> &[Row] {
        self.snapshot.as_ref().map_or(&[], |s| s.rows.as_slice())
    }

    fn shown(&self, row: &Row) -> bool {
        self.filter
            .as_ref()
            .is_none_or(|filter| filter.matches(row))
    }

    pub fn count(&self, group: Group) -> usize {
        self.rows()
            .iter()
            .filter(|r| r.group == group && self.shown(r))
            .count()
    }

    pub fn is_expanded(&self, group: Group) -> bool {
        self.expanded[slot(group)]
    }

    pub fn items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        for group in Group::ALL {
            items.push(Item::Header(group));
            if self.is_expanded(group) {
                for (index, row) in self.rows().iter().enumerate() {
                    if row.group == group && self.shown(row) {
                        items.push(Item::Row(index));
                    }
                }
            }
        }
        items
    }

    pub fn selected_row(&self) -> Option<&Row> {
        match self.items().get(self.cursor) {
            Some(Item::Row(index)) => self.rows().get(*index),
            _ => None,
        }
    }

    /// Replace the snapshot, keeping the cursor on the same row (or header)
    /// when it still exists, else at the same position. Habits stay out of
    /// Today even if a future engine reports them.
    pub fn set_snapshot(&mut self, mut snapshot: DaySnapshot) {
        snapshot.rows.retain(|row| !row.is_habit());
        let anchor = self.items().get(self.cursor).map(|item| match item {
            Item::Header(group) => Err(*group),
            Item::Row(index) => Ok(self.rows()[*index].key()),
        });
        self.snapshot = Some(snapshot);
        let items = self.items();
        if let Some(anchor) = anchor
            && let Some(found) = items.iter().position(|item| match (item, &anchor) {
                (Item::Header(group), Err(wanted)) => group == wanted,
                (Item::Row(index), Ok(key)) => self.rows()[*index].key() == *key,
                _ => false,
            })
        {
            self.cursor = found;
        }
        self.cursor = self.cursor.min(items.len().saturating_sub(1));
    }

    pub fn clear_snapshot(&mut self) {
        self.snapshot = None;
        self.cursor = 0;
    }

    fn step(&mut self, delta: isize) {
        let last = self.items().len().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    fn toggle_group(&mut self, group: Group) {
        let index = slot(group);
        self.set_expanded(group, !self.expanded[index]);
    }

    /// Fold or unfold a group and leave the selection on its header.
    fn set_expanded(&mut self, group: Group, open: bool) {
        self.expanded[slot(group)] = open;
        self.select_header(group);
    }

    fn select_header(&mut self, group: Group) {
        if let Some(position) = self
            .items()
            .iter()
            .position(|item| *item == Item::Header(group))
        {
            self.cursor = position;
        }
    }

    /// The group of the selected header or row.
    fn selected_group(&self) -> Option<Group> {
        match self.items().get(self.cursor) {
            Some(Item::Header(group)) => Some(*group),
            Some(Item::Row(index)) => self.rows().get(*index).map(|row| row.group),
            None => None,
        }
    }
}

pub fn format_minutes(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m:02}m"),
    }
}

pub fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let keep = width.saturating_sub(1);
    let mut cut: String = text.chars().take(keep).collect();
    cut.push('…');
    cut
}

fn row_line(row: &Row, today: NaiveDate, width: usize) -> Line<'static> {
    let short_date = |iso: &str| iso_day_name(iso, today);
    let (mark, mark_style) = if row.completed {
        ("[x]", theme::completed())
    } else {
        ("[ ]", theme::text())
    };
    let mut meta: Vec<Span<'static>> = Vec::new();
    let show_date = row.recurring || matches!(row.group, Group::Past | Group::Upcoming);
    if show_date && let Some(effective) = &row.effective_date {
        let style = if row.group == Group::Past {
            theme::error()
        } else {
            theme::muted()
        };
        meta.push(Span::styled(short_date(effective), style));
        if row.moved
            && let Some(original) = &row.instance_date
        {
            meta.push(Span::styled(
                format!(" (was {})", short_date(original)),
                theme::warning(),
            ));
        }
        meta.push(Span::raw("  "));
    }
    if let Some(due) = &row.due {
        meta.push(Span::styled(
            format!("by {}", short_date(due)),
            theme::warning(),
        ));
        meta.push(Span::raw("  "));
    }
    let tags: Vec<&str> = row
        .tags
        .iter()
        .map(String::as_str)
        .filter(|tag| *tag != "task")
        .collect();
    if !tags.is_empty() {
        meta.push(Span::styled(tags.join(" "), theme::tag()));
        meta.push(Span::raw("  "));
    }
    let time = if row.minutes > 0 {
        format!(" {}", format_minutes(row.minutes))
    } else {
        String::new()
    };
    let time_width = time.chars().count();
    let meta_width: usize = meta.iter().map(Span::width).sum();
    let title_room = width.saturating_sub(4 + time_width + meta_width + 1).max(8);
    let title = fit(&row.title, title_room);
    let used = 4 + title.chars().count() + time_width + meta_width;
    let pad = width.saturating_sub(used);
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
        Span::styled(time, theme::accent()),
        Span::raw(" ".repeat(pad)),
    ];
    spans.extend(meta);
    Line::from(spans)
}

fn header_line(state: &TodayState, group: Group) -> Line<'static> {
    let count = state.count(group);
    let arrow = if count == 0 {
        ""
    } else if state.is_expanded(group) {
        " ▾"
    } else {
        " ▸"
    };
    let style = match group {
        Group::Past if count > 0 => theme::error().patch(theme::bold()),
        _ => theme::group(),
    };
    Line::from(vec![Span::styled(
        format!("{} ({}){}", group.label(), count, arrow),
        style,
    )])
}

fn title_line(state: &TodayState, context: &str, today: NaiveDate, width: usize) -> Line<'static> {
    let day = state.day;
    let total = state.snapshot().map_or(0, |s| s.total_minutes);
    let time = format!("{} logged", format_minutes(total));
    let left = format!(" {}", day_name(day, today));
    // The context line is the day's first line of context.md, after the total.
    let first_line = context.lines().next().unwrap_or("").trim();
    let used = left.chars().count() + time.chars().count() + 1;
    let tail = if first_line.is_empty() {
        String::new()
    } else {
        fit(
            &format!("  · {first_line}"),
            width.saturating_sub(used + 2 + 8),
        )
    };
    let pad = width.saturating_sub(used + tail.chars().count());
    Line::from(vec![
        Span::styled(left, theme::accent()),
        Span::raw(" ".repeat(pad)),
        Span::styled(time, theme::text()),
        Span::styled(tail, theme::muted()),
    ])
}

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    let state = &app.today;
    let width = usize::from(area.width);
    let height = usize::from(area.height);
    if height == 0 {
        return;
    }
    frame.render_widget(
        Paragraph::new(title_line(state, &app.context, app.clock.today(), width)),
        Rect { height: 1, ..area },
    );
    let mut body = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    if let Some(filter) = &state.filter
        && body.height > 1
    {
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" filter: {}  (Esc clears)", filter.word()),
                theme::warning(),
            )),
            Rect { height: 1, ..body },
        );
        body = Rect {
            y: body.y + 1,
            height: body.height - 1,
            ..body
        };
    }
    let rows = usize::from(body.height);
    if rows == 0 {
        return;
    }
    if state.snapshot().is_none() {
        frame.render_widget(
            Paragraph::new(Line::styled(" loading…", theme::muted())),
            body,
        );
        return;
    }
    let items = state.items();
    let offset = if items.len() <= rows {
        0
    } else {
        state
            .cursor
            .saturating_sub(rows / 2)
            .min(items.len() - rows)
    };
    let lines: Vec<Line> = items
        .iter()
        .enumerate()
        .skip(offset)
        .take(rows)
        .map(|(position, item)| {
            let mut line = match item {
                Item::Header(group) => header_line(state, *group),
                Item::Row(index) => row_line(
                    &state.rows()[*index],
                    app.clock.today(),
                    width.saturating_sub(1),
                ),
            };
            if position == state.cursor {
                line = line.patch_style(theme::selected());
            }
            line
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), body);
}

/// Today's keys. Returns true when the key was consumed.
pub fn handle_key(app: &mut App, key: KeyEvent) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => app.today.step(1),
        KeyCode::Char('k') | KeyCode::Up => app.today.step(-1),
        KeyCode::PageDown => app.today.step(10),
        KeyCode::PageUp => app.today.step(-10),
        KeyCode::Char('g') | KeyCode::Home => app.today.cursor = 0,
        KeyCode::Char('G') | KeyCode::End => {
            app.today.cursor = app.today.items().len().saturating_sub(1);
        }
        KeyCode::Char(']') => app.show_day(app.today.day + Duration::days(1)),
        KeyCode::Char('[') => app.show_day(app.today.day - Duration::days(1)),
        KeyCode::Char('t') => app.show_day(app.clock.today()),
        // Left folds the row's group (selection moves to the header); Right
        // unfolds a collapsed header, or steps into an open group's first row.
        KeyCode::Left => {
            if let Some(group) = app.today.selected_group() {
                app.today.set_expanded(group, false);
            }
        }
        KeyCode::Right => {
            if let Some(Item::Header(group)) = app.today.items().get(app.today.cursor).copied() {
                if !app.today.is_expanded(group) {
                    app.today.set_expanded(group, true);
                } else if matches!(
                    app.today.items().get(app.today.cursor + 1),
                    Some(Item::Row(_))
                ) {
                    app.today.cursor += 1;
                }
            }
        }
        KeyCode::Enter => {
            if let Some(group) = app.today.selected_group() {
                app.today.toggle_group(group);
            }
        }
        KeyCode::Char(' ') => match app.today.items().get(app.today.cursor) {
            Some(Item::Header(group)) => {
                let group = *group;
                app.today.toggle_group(group);
            }
            _ => toggle_complete(app),
        },
        KeyCode::Char('a') => crate::create::open_task(app),
        KeyCode::Char('e') => crate::create::open_edit_task(app),
        KeyCode::Char('#') => prompt::open_labels(app),
        KeyCode::Esc => {
            if app.today.filter.take().is_some() {
                app.today.cursor = 0;
                app.info("filter cleared");
            }
        }
        KeyCode::Char('m') => prompt::open_move(app),
        KeyCode::Char('c') => prompt::open_context(app),
        // Time-log stepper; `L` opens it with "and complete" already on.
        KeyCode::Char('l') => prompt::open_log(app, false),
        KeyCode::Char('L') => prompt::open_log(app, true),
        _ => return false,
    }
    true
}

/// `space`: complete or uncomplete. The date is the row's `completion_date`
/// (the occurrence for recurring rows, the viewed day for one-offs).
fn toggle_complete(app: &mut App) {
    let Some(row) = app.today.selected_row().cloned() else {
        return;
    };
    let kind = if row.completed {
        "uncomplete"
    } else {
        "complete"
    };
    let done = if row.completed {
        "Reopened"
    } else {
        "Completed"
    };
    let command = json!({"kind": kind, "date": row.completion_date});
    app.write(&row.id, command, &format!("{done} \"{}\"", row.title));
}

/// Move one task to `target`. Recurring rows move their instance; one-offs pass null.
pub fn move_task(
    app: &mut App,
    id: &str,
    title: &str,
    instance_date: Option<String>,
    target: NaiveDate,
) {
    let command = json!({
        "kind": "move",
        "instance_date": instance_date,
        "target": target.to_string(),
    });
    let label = format!(
        "Moved \"{}\" to {}",
        title,
        day_name(target, app.clock.today())
    );
    app.write(id, command, &label);
}
