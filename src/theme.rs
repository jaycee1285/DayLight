//! Every color in the app lives here, and views only call these functions.
//!
//! Colors are `Color::Reset` or ANSI indices 0-15, never RGB, so the terminal's own
//! base16 scheme drives the look (and it stays right on a light scheme). Nothing sets a
//! background. Selection is the reversed modifier, not a color. `NO_COLOR` (any
//! non-empty value, https://no-color.org) drops every color and keeps the modifiers.
//!
//! The accent: ~/repos/base16changer/ACCENT-COLORS.md says the accent is the scheme's
//! `accent:` else base0D, and that ANSI 4 (= base0D) paints blue where a theme says
//! cream/orange/green. An ANSI-only palette cannot carry a hue the terminal does not
//! have, so `accent()` is the terminal foreground in bold: weight, not blue. If the
//! RGB rule ever returns (gtk.css `accent_bg_color`, else `active.json`), this is the
//! one function to change.
use ratatui::style::{Color, Modifier, Style};
use std::sync::atomic::{AtomicBool, Ordering};

static NO_COLOR: AtomicBool = AtomicBool::new(false);

/// Called once from `main` with the environment's answer.
pub fn set_no_color(on: bool) {
    NO_COLOR.store(on, Ordering::Relaxed);
}

/// The `NO_COLOR` convention: set and non-empty.
pub fn no_color_from_env() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

/// A foreground color, unless colors are off.
fn fg(color: Color) -> Style {
    if NO_COLOR.load(Ordering::Relaxed) {
        Style::default()
    } else {
        Style::default().fg(color)
    }
}

/// Normal text: the terminal's foreground.
pub fn text() -> Style {
    fg(Color::Reset)
}

/// Secondary text (counts, dates, hints, completed titles): ANSI bright black.
pub fn muted() -> Style {
    fg(Color::Indexed(8))
}

/// Tags: ANSI magenta.
pub fn tag() -> Style {
    fg(Color::Indexed(5))
}

/// Done / on-target: ANSI green.
pub fn success() -> Style {
    fg(Color::Indexed(2))
}

/// Deadline, moved and nearly-over-limit markers: ANSI yellow.
pub fn warning() -> Style {
    fg(Color::Indexed(3))
}

/// Past debt, over-limit and errors: ANSI red.
pub fn error() -> Style {
    fg(Color::Indexed(1))
}

/// The completed-row checkbox.
pub fn completed() -> Style {
    success()
}

/// Headers and primary text: see the module note, bold terminal foreground.
pub fn accent() -> Style {
    fg(Color::Reset).add_modifier(Modifier::BOLD)
}

/// Group and section headers.
pub fn group() -> Style {
    accent()
}

/// Selection is a modifier, never a color (PRD section 6).
pub fn selected() -> Style {
    Style::default().add_modifier(Modifier::REVERSED)
}

pub fn bold() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}

/// Success / warning / error by a 0..1 rate (>=85%, >=70%, else).
pub fn rate(rate: f64) -> Style {
    if rate >= 0.85 {
        success()
    } else if rate >= 0.70 {
        warning()
    } else {
        error()
    }
}

/// The focused field's label (and the log dialog's live controls): bold + underline.
pub fn focus_label() -> Style {
    bold().add_modifier(Modifier::UNDERLINED)
}
