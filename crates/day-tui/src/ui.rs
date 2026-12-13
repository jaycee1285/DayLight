//! Screen layout: content area, one status line, one key-hint line. Views draw
//! only into the content area.
use crate::app::{App, StatusKind, View};
use crate::habits;
use crate::keys::{KEYS, Section};
use crate::prompt;
use crate::theme;
use crate::today;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};

pub fn draw(frame: &mut Frame, app: &App) {
    let [content, status, hints] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    match app.view {
        View::Today => today::render(frame, content, app),
        View::Habits => habits::render(frame, content, app),
    }
    frame.render_widget(
        Paragraph::new(status_line(app, usize::from(status.width))),
        status,
    );
    frame.render_widget(Paragraph::new(hint_line(app)), hints);
    if app.today.float_open {
        today::render_floats(frame, content, app);
    } else if content.width > 12 {
        frame.render_widget(
            Paragraph::new(Line::styled("f ▸ Floats", theme::accent())),
            Rect {
                x: content.right() - 10,
                y: content.y + content.height * 3 / 5,
                width: 10,
                height: 1,
            },
        );
    }
    if let Some(open) = &app.prompt {
        prompt::render(frame, content, open, app.clock.today());
    } else if let Some(scroll) = app.help {
        render_help(frame, content, scroll);
    }
}

/// Every row comes from `keys::KEYS`, grouped by section. A scroll past the end
/// stops at the last page.
fn render_help(frame: &mut Frame, area: Rect, scroll: u16) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    for section in Section::ALL {
        if !lines.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(Line::styled(section.title(), theme::group()));
        for key in KEYS.iter().filter(|key| key.section == section) {
            lines.push(Line::from(vec![
                Span::styled(format!("  {:<18}", key.keys), theme::bold()),
                Span::styled(key.desc, theme::text()),
            ]));
        }
    }
    let rect = prompt::centered(area, 78, area.height.saturating_sub(2).max(5));
    let inner = prompt::modal_frame(frame, area, rect, "Help: all keys");
    let body_height = inner.height.saturating_sub(1);
    let max = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_sub(body_height);
    let scroll = scroll.min(max);
    let [body, foot] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), body);
    frame.render_widget(
        Paragraph::new(Line::styled(
            "j/k scroll   PgUp/PgDn page   ? or Esc close",
            theme::muted(),
        )),
        foot,
    );
}

fn status_line(app: &App, width: usize) -> Line<'static> {
    let (text, style) = match &app.status {
        Some(status) => (
            status.text.clone(),
            match status.kind {
                StatusKind::Info => theme::text(),
                StatusKind::Error => theme::error(),
            },
        ),
        None => (String::new(), theme::muted()),
    };
    let mut right = Vec::new();
    if !app.loaded {
        right.push("cached");
    }
    let issues = app.issue_count();
    let issues_text = format!("{issues} issue{}", if issues == 1 { "" } else { "s" });
    if issues > 0 {
        right.push(&issues_text);
    }
    let right = right.join(" · ");
    let room = width.saturating_sub(right.chars().count() + 2);
    let shown: String = text.chars().take(room).collect();
    let pad = width.saturating_sub(1 + shown.chars().count() + right.chars().count());
    Line::from(vec![
        Span::styled(format!(" {shown}"), style),
        Span::raw(" ".repeat(pad)),
        Span::styled(right, theme::warning()),
    ])
}

fn hint_line(app: &App) -> Line<'static> {
    if let Some(open) = &app.prompt {
        return prompt::hint(open);
    }
    if app.help.is_some() {
        return Line::styled(" esc close help  j/k scroll", theme::muted());
    }
    let text = match app.view {
        View::Habits => {
            " tab today  a add  e edit  + - = value  space check  y yesterday  s stats  u undo  h help  q quit"
        }
        View::Today => {
            " a add  A subtask  + parent  e edit  space done  l log  m move  f floats  u undo  h help  q quit"
        }
    };
    Line::styled(text, theme::muted())
}
