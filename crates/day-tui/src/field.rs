//! One-line text fields with a movable caret: ←/→, Home/End, Backspace, Delete.
//! The caret is a char index into the text; `None` means "at the end", which is
//! where it sits after any focus change or programmatic fill. Every read clamps,
//! so a stale caret after the text changed underneath is harmless.
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Span;

use crate::theme;

fn at(text: &str, caret: Option<usize>) -> usize {
    let len = text.chars().count();
    caret.map_or(len, |c| c.min(len))
}

fn byte(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(b, _)| b)
}

/// Apply one key to the field. Returns false for keys a field does not use.
pub fn edit(text: &mut String, caret: &mut Option<usize>, key: KeyEvent) -> bool {
    let len = text.chars().count();
    let pos = at(text, *caret);
    let next = match key.code {
        KeyCode::Left => pos.saturating_sub(1),
        KeyCode::Right => (pos + 1).min(len),
        KeyCode::Home => 0,
        KeyCode::End => len,
        KeyCode::Backspace if pos > 0 => {
            text.remove(byte(text, pos - 1));
            pos - 1
        }
        KeyCode::Backspace => pos,
        KeyCode::Delete => {
            if pos < len {
                text.remove(byte(text, pos));
            }
            pos
        }
        KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            text.insert(byte(text, pos), ch);
            pos + 1
        }
        _ => return false,
    };
    *caret = if next >= text.chars().count() {
        None
    } else {
        Some(next)
    };
    true
}

/// The field as spans, scrolled so the caret is visible within `keep` chars.
/// Focused: the char under the caret is highlighted, or `_` marks the end.
pub fn spans(
    text: &str,
    caret: Option<usize>,
    focused: bool,
    keep: usize,
) -> (Vec<Span<'static>>, usize) {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    if !focused {
        let tail: String = chars[len.saturating_sub(keep)..].iter().collect();
        let width = tail.chars().count();
        return (vec![Span::styled(tail, theme::bold())], width);
    }
    let pos = at(text, caret);
    let start = pos
        .saturating_sub(keep.saturating_sub(1))
        .min(len.saturating_sub(keep));
    let end = (start + keep).min(len);
    let before: String = chars[start..pos.min(end)].iter().collect();
    let mut out = vec![Span::styled(before, theme::bold())];
    if pos < len {
        out.push(Span::styled(chars[pos].to_string(), theme::selected()));
        let after: String = chars[(pos + 1).min(end)..end].iter().collect();
        out.push(Span::styled(after, theme::bold()));
    } else {
        out.push(Span::styled("_", theme::bold()));
    }
    let width = out.iter().map(|s| s.content.chars().count()).sum();
    (out, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn run(text: &str, keys: &[KeyCode]) -> (String, Option<usize>) {
        let mut text = text.to_string();
        let mut caret = None;
        for code in keys {
            edit(&mut text, &mut caret, key(*code));
        }
        (text, caret)
    }

    #[test]
    fn types_at_the_end_by_default() {
        assert_eq!(
            run("Dish", &[KeyCode::Char('e'), KeyCode::Char('s')]),
            ("Dishes".into(), None)
        );
    }

    #[test]
    fn inserts_and_deletes_mid_word() {
        let keys = [
            KeyCode::Home,
            KeyCode::Right,
            KeyCode::Char('X'),
            KeyCode::Delete,
        ];
        assert_eq!(run("abc", &keys), ("aXc".into(), Some(2)));
        let keys = [KeyCode::Left, KeyCode::Backspace];
        assert_eq!(run("abc", &keys), ("ac".into(), Some(1)));
    }

    #[test]
    fn edges_are_safe_and_multibyte_ok() {
        let keys = [
            KeyCode::Home,
            KeyCode::Backspace,
            KeyCode::Left,
            KeyCode::End,
            KeyCode::Delete,
        ];
        assert_eq!(run("é→ü", &keys), ("é→ü".into(), None));
        let keys = [KeyCode::Left, KeyCode::Backspace];
        assert_eq!(run("é→ü", &keys), ("éü".into(), Some(1)));
    }

    #[test]
    fn stale_caret_clamps() {
        let mut text = "ab".to_string();
        let mut caret = Some(9);
        edit(&mut text, &mut caret, key(KeyCode::Char('c')));
        assert_eq!((text.as_str(), caret), ("abc", None));
    }

    #[test]
    fn scrolls_to_keep_caret_visible() {
        let text = "abcdefghij";
        let (shown, width) = spans(text, Some(0), true, 4);
        assert_eq!(shown[0].content, "");
        assert_eq!(shown[1].content, "a");
        assert_eq!(width, 4);
        let (shown, _) = spans(text, None, true, 4);
        let all: String = shown.iter().map(|s| s.content.to_string()).collect();
        assert_eq!(all, "ghij_");
    }
}
