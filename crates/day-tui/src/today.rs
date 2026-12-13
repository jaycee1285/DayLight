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
use std::collections::{HashMap, HashSet};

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
    task_expanded: HashSet<(Option<Group>, String, Option<String>)>,
    pub float_open: bool,
    saved_cursor: usize,
    /// `#` picked a label: only rows carrying it are listed.
    pub filter: Option<LabelFilter>,
}

fn slot(group: Group) -> usize {
    Group::ALL.iter().position(|g| *g == group).unwrap_or(0)
}

/// A view contains its matching occurrences and their ancestors, never siblings
/// pulled in merely because they share a parent document.
struct TaskScope {
    parents: Vec<Option<usize>>,
    included: HashSet<usize>,
    children: Vec<Vec<usize>>,
}

impl TodayState {
    pub fn new(day: NaiveDate) -> Self {
        TodayState {
            day,
            snapshot: None,
            cursor: 0,
            expanded: [true, true, false, false],
            task_expanded: HashSet::new(),
            float_open: false,
            saved_cursor: 0,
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

    fn parent_indices(&self) -> Vec<Option<usize>> {
        let rows = self.rows();
        let mut documents: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            documents.entry(&row.id).or_default().push(index);
        }
        let raw: Vec<_> = rows
            .iter()
            .map(|row| {
                let candidates = documents.get(row.parent_id.as_deref()?)?;
                candidates
                    .iter()
                    .find(|index| rows[**index].instance_date == row.instance_date)
                    .or_else(|| candidates.first())
                    .copied()
            })
            .collect();
        // External cycles have one stable root. Only cut a member of the
        // actual cycle: a lexically earlier descendant is still a child.
        let mut cut = HashSet::new();
        let mut checked = HashSet::new();
        for start in 0..rows.len() {
            if checked.contains(rows[start].id.as_str()) {
                continue;
            }
            let mut path: Vec<usize> = Vec::new();
            let mut current = Some(start);
            while let Some(index) = current {
                if let Some(at) = path
                    .iter()
                    .position(|previous| rows[*previous].id == rows[index].id)
                {
                    if let Some(root) = path[at..].iter().min_by_key(|index| &rows[**index].id) {
                        cut.insert(rows[*root].id.as_str());
                    }
                    break;
                }
                if checked.contains(rows[index].id.as_str()) {
                    break;
                }
                path.push(index);
                current = raw[index];
            }
            checked.extend(path.into_iter().map(|index| rows[index].id.as_str()));
        }
        raw.into_iter()
            .enumerate()
            .map(|(index, parent)| {
                if cut.contains(rows[index].id.as_str()) {
                    None
                } else {
                    parent
                }
            })
            .collect()
    }

    fn scope(&self, group: Option<Group>) -> TaskScope {
        let parents = self.parent_indices();
        let mut included = HashSet::new();
        for (index, row) in self.rows().iter().enumerate() {
            let matches = group.map_or(row.floating, |group| row.group == group && self.shown(row));
            if !matches {
                continue;
            }
            let mut current = Some(index);
            while let Some(index) = current {
                if !included.insert(index) {
                    break;
                }
                current = parents[index];
            }
        }
        let mut children = vec![Vec::new(); self.rows().len()];
        for (child, parent) in parents.iter().enumerate() {
            if included.contains(&child)
                && let Some(parent) = parent
            {
                children[*parent].push(child);
            }
        }
        TaskScope {
            parents,
            included,
            children,
        }
    }

    fn child_count(&self, index: usize, scope: &TaskScope) -> usize {
        scope.children[index].len()
    }

    fn depth(&self, index: usize, scope: &TaskScope) -> usize {
        let mut depth = 0;
        let mut current = scope.parents[index];
        while let Some(parent) = current {
            depth += 1;
            current = scope.parents[parent];
        }
        depth.min(8)
    }

    fn task_is_expanded(&self, index: usize, group: Option<Group>) -> bool {
        let row = &self.rows()[index];
        self.task_expanded
            .contains(&(group, row.id.clone(), row.instance_date.clone()))
    }

    pub fn open_task_tree(&mut self, id: &str) {
        let row = self
            .selected_row()
            .filter(|row| row.id == id)
            .or_else(|| self.rows().iter().find(|row| row.id == id));
        if let Some(row) = row {
            let group = if self.float_open {
                None
            } else {
                self.selected_group()
            };
            self.task_expanded
                .insert((group, row.id.clone(), row.instance_date.clone()));
        }
    }

    fn append_tree(
        &self,
        index: usize,
        group: Option<Group>,
        scope: &TaskScope,
        items: &mut Vec<Item>,
        seen: &mut HashSet<usize>,
    ) {
        if !seen.insert(index) {
            return;
        }
        items.push(Item::Row(index));
        if self.task_is_expanded(index, group) {
            for child in &scope.children[index] {
                self.append_tree(*child, group, scope, items, seen);
            }
        }
    }

    pub fn main_items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        for group in Group::ALL {
            items.push(Item::Header(group));
            if self.is_expanded(group) {
                let scope = self.scope(Some(group));
                let mut seen = HashSet::new();
                for index in 0..self.rows().len() {
                    if scope.included.contains(&index) && scope.parents[index].is_none() {
                        self.append_tree(index, Some(group), &scope, &mut items, &mut seen);
                    }
                }
            }
        }
        items
    }

    pub fn float_items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let scope = self.scope(None);
        for index in 0..self.rows().len() {
            if scope.included.contains(&index) && scope.parents[index].is_none() {
                self.append_tree(index, None, &scope, &mut items, &mut seen);
            }
        }
        items
    }

    pub fn items(&self) -> Vec<Item> {
        if self.float_open {
            self.float_items()
        } else {
            self.main_items()
        }
    }

    pub fn collapse_tasks(&mut self) {
        self.task_expanded.clear();
    }

    pub fn toggle_floats(&mut self) {
        self.float_open = !self.float_open;
        std::mem::swap(&mut self.cursor, &mut self.saved_cursor);
        if self.float_open {
            self.task_expanded.clear();
        }
        self.cursor = self.cursor.min(self.items().len().saturating_sub(1));
    }

    fn fold_task(&mut self, open: bool) -> bool {
        let items = self.items();
        let Some(Item::Row(index)) = items.get(self.cursor).copied() else {
            return false;
        };
        let row = self.rows()[index].clone();
        let group = if self.float_open {
            None
        } else {
            self.selected_group()
        };
        let scope = self.scope(group);
        let expansion = (group, row.id, row.instance_date);
        if self.child_count(index, &scope) > 0 {
            if open {
                if !self.task_expanded.insert(expansion) {
                    self.cursor = (self.cursor + 1).min(self.items().len().saturating_sub(1));
                }
                return true;
            } else if self.task_expanded.remove(&expansion) {
                return true;
            }
        }
        if !open
            && let Some(parent) = scope.parents[index]
            && let Some(at) = self
                .items()
                .iter()
                .enumerate()
                .take(self.cursor)
                .rev()
                .find_map(|(at, item)| (*item == Item::Row(parent)).then_some(at))
        {
            self.cursor = at;
            return true;
        }
        false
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
        let anchor_group = if self.float_open {
            None
        } else {
            self.selected_group()
        };
        let anchor = self.items().get(self.cursor).map(|item| match item {
            Item::Header(group) => Err(*group),
            Item::Row(index) => Ok((anchor_group, self.rows()[*index].key())),
        });
        self.snapshot = Some(snapshot);
        let items = self.items();
        let mut group = None;
        if let Some(anchor) = anchor
            && let Some(found) = items.iter().position(|item| {
                if let Item::Header(current) = item {
                    group = Some(*current);
                }
                match (item, &anchor) {
                    (Item::Header(group), Err(wanted)) => group == wanted,
                    (Item::Row(index), Ok((wanted_group, key))) => {
                        group == *wanted_group && self.rows()[*index].key() == *key
                    }
                    _ => false,
                }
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
        self.items()
            .iter()
            .take(self.cursor + 1)
            .rev()
            .find_map(|item| match item {
                Item::Header(group) => Some(*group),
                _ => None,
            })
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

pub fn row_line(row: &Row, today: NaiveDate, width: usize) -> Line<'static> {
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
    let items = state.main_items();
    let scopes = Group::ALL.map(|group| state.scope(Some(group)));
    let cursor = if state.float_open {
        state.saved_cursor
    } else {
        state.cursor
    };
    let offset = if items.len() <= rows {
        0
    } else {
        cursor.saturating_sub(rows / 2).min(items.len() - rows)
    };
    let lines: Vec<Line> = items
        .iter()
        .enumerate()
        .skip(offset)
        .take(rows)
        .map(|(position, item)| {
            let mut line = match item {
                Item::Header(group) => header_line(state, *group),
                Item::Row(index) => {
                    let group = items[..position].iter().rev().find_map(|item| match item {
                        Item::Header(group) => Some(*group),
                        _ => None,
                    });
                    let scope = &scopes[slot(group.unwrap_or(Group::Now))];
                    tree_line(
                        state,
                        *index,
                        group,
                        scope,
                        app.clock.today(),
                        width.saturating_sub(1),
                    )
                }
            };
            if position == cursor {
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
            if app.today.fold_task(false) {
                return true;
            }
            if let Some(group) = app.today.selected_group() {
                app.today.set_expanded(group, false);
            }
        }
        KeyCode::Right => {
            if app.today.fold_task(true) {
                return true;
            }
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
            if let Some(Item::Row(index)) = app.today.items().get(app.today.cursor).copied() {
                let group = if app.today.float_open {
                    None
                } else {
                    app.today.selected_group()
                };
                let open = !app.today.task_is_expanded(index, group);
                if app.today.fold_task(open) {
                    return true;
                }
            }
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
        KeyCode::Char('A') => crate::create::open_subtask(app),
        KeyCode::Char('+') => crate::create::open_parent(app),
        KeyCode::Char('f' | 'F') => app.today.toggle_floats(),
        KeyCode::Char('e') => crate::create::open_edit_task(app),
        KeyCode::Char('#') => prompt::open_labels(app),
        KeyCode::Esc => {
            if app.today.float_open {
                app.today.toggle_floats();
                return true;
            }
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

fn tree_line(
    state: &TodayState,
    index: usize,
    group: Option<Group>,
    scope: &TaskScope,
    today: NaiveDate,
    width: usize,
) -> Line<'static> {
    let row = &state.rows()[index];
    let count = state.child_count(index, scope);
    let marker = if count == 0 {
        "  "
    } else if state.task_is_expanded(index, group) {
        "▾ "
    } else {
        "▸ "
    };
    let prefix = format!("{}{marker}", "  ".repeat(state.depth(index, scope)));
    let mut line = row_line(
        row,
        today,
        width.saturating_sub(prefix.chars().count() + if count > 0 { 4 } else { 0 }),
    );
    line.spans.insert(0, Span::styled(prefix, theme::accent()));
    if count > 0 {
        line.spans
            .push(Span::styled(format!(" ({count})"), theme::muted()));
    }
    line
}

/// The same lower right fly-in footprint as the editor reading drawer.
pub fn render_floats(frame: &mut Frame, area: Rect, app: &App) {
    use ratatui::widgets::{Block, Borders, Clear};
    let width = area.width.clamp(1, 64);
    let top = area.height * 3 / 5;
    let rect = Rect {
        x: area.right().saturating_sub(width),
        y: area.y + top,
        width,
        height: area.height.saturating_sub(top),
    };
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Floats · f / Esc close ")
        .border_style(theme::accent());
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let items = app.today.float_items();
    let scope = app.today.scope(None);
    let body_height = inner.height.saturating_sub(1) as usize;
    let offset = app
        .today
        .cursor
        .saturating_sub(body_height.saturating_sub(1));
    let mut lines: Vec<Line> = items
        .iter()
        .enumerate()
        .skip(offset)
        .take(body_height)
        .filter_map(|(at, item)| {
            let Item::Row(index) = item else {
                return None;
            };
            let line = tree_line(
                &app.today,
                *index,
                None,
                &scope,
                app.clock.today(),
                inner.width.saturating_sub(1) as usize,
            );
            Some(if at == app.today.cursor {
                line.patch_style(theme::selected())
            } else {
                line
            })
        })
        .collect();
    if items.is_empty() {
        lines.push(Line::styled("No float tasks · a to add", theme::muted()));
    }
    frame.render_widget(Paragraph::new(lines), inner);
    if inner.height > 0 {
        frame.render_widget(
            Paragraph::new(Line::styled(
                "↔ expand · m move · a add · A subtask",
                theme::muted(),
            )),
            Rect {
                y: inner.bottom() - 1,
                height: 1,
                ..inner
            },
        );
    }
}
