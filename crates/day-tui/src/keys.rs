//! The one key table. The help popup is generated from `KEYS`, and a test
//! (`every_key_in_the_table_is_handled`) presses each entry's `probe` codes in
//! the right context and checks a handler claimed them, so help cannot drift
//! from the bindings. Add a binding: add a row here AND the handler arm.
use crossterm::event::KeyCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Global,
    Today,
    Habits,
    LogDialog,
    MoveDialog,
    DatePicker,
    ContextDialog,
    NumberDialog,
    NewTaskDialog,
    NewHabitDialog,
    LabelsDialog,
}

impl Section {
    pub const ALL: [Section; 11] = [
        Section::Global,
        Section::Today,
        Section::Habits,
        Section::LogDialog,
        Section::MoveDialog,
        Section::DatePicker,
        Section::ContextDialog,
        Section::NumberDialog,
        Section::NewTaskDialog,
        Section::NewHabitDialog,
        Section::LabelsDialog,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Global => "Global",
            Section::Today => "Today",
            Section::Habits => "Habits",
            Section::LogDialog => "Log dialog",
            Section::MoveDialog => "Move dialog",
            Section::DatePicker => "Date picker",
            Section::ContextDialog => "Context dialog",
            Section::NumberDialog => "Number dialog",
            Section::NewTaskDialog => "New task dialog",
            Section::NewHabitDialog => "New habit dialog",
            Section::LabelsDialog => "Known labels popup (#)",
        }
    }
}

pub struct Key {
    /// Shown in help.
    pub keys: &'static str,
    pub desc: &'static str,
    pub section: Section,
    /// Codes the test presses; each must be handled in `section`'s context.
    #[cfg_attr(not(test), allow(dead_code))] // only the key-table test reads it
    pub probe: &'static [KeyCode],
}

const fn k(
    keys: &'static str,
    desc: &'static str,
    section: Section,
    probe: &'static [KeyCode],
) -> Key {
    Key {
        keys,
        desc,
        section,
        probe,
    }
}

use Section::{
    ContextDialog, DatePicker, Global, Habits, LabelsDialog, LogDialog, MoveDialog, NewHabitDialog,
    NewTaskDialog, NumberDialog, Today,
};

pub const KEYS: &[Key] = &[
    k(
        "F1  h  ?",
        "show / hide this help (arrows scroll, esc closes)",
        Global,
        &[KeyCode::F(1), KeyCode::Char('h'), KeyCode::Char('?')],
    ),
    k("Tab", "switch Today / Habits", Global, &[KeyCode::Tab]),
    k(
        "f / F",
        "open / close float fly-in",
        Global,
        &[KeyCode::Char('f'), KeyCode::Char('F')],
    ),
    k(
        "u",
        "undo the last change (after an edit: only its last field change; rename and delete cannot be undone)",
        Global,
        &[KeyCode::Char('u')],
    ),
    k("R", "reload from disk", Global, &[KeyCode::Char('R')]),
    k("q / ctrl-c", "quit", Global, &[KeyCode::Char('q')]),
    k(
        "up down / j k",
        "move the cursor over headers and rows",
        Today,
        &[
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Down,
            KeyCode::Up,
        ],
    ),
    k(
        "g G / PgUp PgDn",
        "top / bottom / page",
        Today,
        &[
            KeyCode::Char('g'),
            KeyCode::Char('G'),
            KeyCode::PageUp,
            KeyCode::PageDown,
        ],
    ),
    k(
        "space",
        "complete / reopen the task (instant, press u to undo)",
        Today,
        &[KeyCode::Char(' ')],
    ),
    k(
        "enter",
        "fold or unfold a task or group",
        Today,
        &[KeyCode::Enter],
    ),
    k(
        "left / right",
        "fold / unfold subtasks; left on a child selects its parent; otherwise fold / unfold groups",
        Today,
        &[KeyCode::Left, KeyCode::Right],
    ),
    k(
        "a",
        "add a task: opens the New task dialog (starts on the viewed day)",
        Today,
        &[KeyCode::Char('a')],
    ),
    k(
        "A",
        "add a subtask to the selected task",
        Today,
        &[KeyCode::Char('A')],
    ),
    k(
        "+",
        "assign / change parent (choose, then Enter saves edit)",
        Today,
        &[KeyCode::Char('+')],
    ),
    k(
        "e",
        "edit the task: the New task form filled in, titled Edit \"...\"; Enter saves only what changed",
        Today,
        &[KeyCode::Char('e')],
    ),
    k(
        "#",
        "known labels (tags, +projects, @contexts) with counts; Enter on one filters Today",
        Today,
        &[KeyCode::Char('#')],
    ),
    k("esc", "clear the label filter", Today, &[KeyCode::Esc]),
    k(
        "m",
        "move the task: opens the Move dialog",
        Today,
        &[KeyCode::Char('m')],
    ),
    k(
        "c",
        "edit the day's context line (saved at once; u does NOT undo it)",
        Today,
        &[KeyCode::Char('c')],
    ),
    k(
        "[ ]  t",
        "previous / next day;  jump to today",
        Today,
        &[KeyCode::Char('['), KeyCode::Char(']'), KeyCode::Char('t')],
    ),
    k(
        "l",
        "log time on the task (opens the dialog)",
        Today,
        &[KeyCode::Char('l')],
    ),
    k(
        "L",
        "log time and complete (dialog opens with complete on)",
        Today,
        &[KeyCode::Char('L')],
    ),
    k(
        "j k / g G",
        "move the cursor",
        Habits,
        &[
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Char('g'),
            KeyCode::Char('G'),
        ],
    ),
    k(
        "a",
        "add a habit: opens the New habit dialog",
        Habits,
        &[KeyCode::Char('a')],
    ),
    k(
        "e",
        "edit the habit: the New habit form filled in (recorded entries are never touched)",
        Habits,
        &[KeyCode::Char('e')],
    ),
    k(
        "+ / -",
        "value up / down by 1 (not below 0)",
        Habits,
        &[KeyCode::Char('+'), KeyCode::Char('-')],
    ),
    k(
        "=",
        "type a number (opens the number dialog)",
        Habits,
        &[KeyCode::Char('=')],
    ),
    k(
        "space",
        "tick / untick a check habit",
        Habits,
        &[KeyCode::Char(' ')],
    ),
    k(
        "y",
        "log for Today / Yesterday",
        Habits,
        &[KeyCode::Char('y')],
    ),
    k(
        "s",
        "stats: week, month, all time, off",
        Habits,
        &[KeyCode::Char('s')],
    ),
    k(
        "left h / right l",
        "minutes -5 / +5",
        LogDialog,
        &[
            KeyCode::Left,
            KeyCode::Char('h'),
            KeyCode::Right,
            KeyCode::Char('l'),
        ],
    ),
    k(
        "H / L",
        "minutes -15 / +15",
        LogDialog,
        &[KeyCode::Char('H'), KeyCode::Char('L')],
    ),
    k(
        "t / y",
        "day: today / yesterday",
        LogDialog,
        &[KeyCode::Char('t'), KeyCode::Char('y')],
    ),
    k(
        "[ ]",
        "day: step back / forward (never the future)",
        LogDialog,
        &[KeyCode::Char('['), KeyCode::Char(']')],
    ),
    k(
        "c",
        "toggle \"also mark complete\"",
        LogDialog,
        &[KeyCode::Char('c')],
    ),
    k(
        "enter",
        "log (and complete when on)",
        LogDialog,
        &[KeyCode::Enter],
    ),
    k(
        "esc",
        "cancel, nothing is written",
        LogDialog,
        &[KeyCode::Esc],
    ),
    k(
        "t / m / d / f / y",
        "Today / Tomorrow / Date Picker / Float / Yesterday",
        MoveDialog,
        &[
            KeyCode::Char('t'),
            KeyCode::Char('m'),
            KeyCode::Char('d'),
            KeyCode::Char('f'),
            KeyCode::Char('y'),
        ],
    ),
    k(
        "up down + enter",
        "choose an option with the arrows",
        MoveDialog,
        &[KeyCode::Up, KeyCode::Down, KeyCode::Enter],
    ),
    k(
        "esc",
        "cancel, nothing is written",
        MoveDialog,
        &[KeyCode::Esc],
    ),
    k(
        "left right / tab",
        "switch between Month, Day and Year",
        DatePicker,
        &[KeyCode::Left, KeyCode::Right, KeyCode::Tab],
    ),
    k(
        "up down",
        "change the focused value (wraps)",
        DatePicker,
        &[KeyCode::Up, KeyCode::Down],
    ),
    k(
        "0-9",
        "type the value (month jumps to day); explicit year allows past dates",
        DatePicker,
        &[KeyCode::Char('1'), KeyCode::Char('5')],
    ),
    k(
        "enter",
        "move to the shown date",
        DatePicker,
        &[KeyCode::Enter],
    ),
    k("esc", "back to the options", DatePicker, &[KeyCode::Esc]),
    k(
        "type / backspace",
        "edit the line (pre-filled with the current entry)",
        ContextDialog,
        &[KeyCode::Char('x'), KeyCode::Backspace],
    ),
    k(
        "enter",
        "save; empty removes the entry (not undoable)",
        ContextDialog,
        &[KeyCode::Enter],
    ),
    k(
        "esc",
        "cancel, nothing is written",
        ContextDialog,
        &[KeyCode::Esc],
    ),
    k(
        "0-9 .",
        "type the value",
        NumberDialog,
        &[KeyCode::Char('7'), KeyCode::Char('.')],
    ),
    k(
        "backspace",
        "delete a character",
        NumberDialog,
        &[KeyCode::Backspace],
    ),
    k(
        "enter",
        "save; empty clears the entry, 0 records zero",
        NumberDialog,
        &[KeyCode::Enter],
    ),
    k(
        "esc",
        "cancel, nothing is written",
        NumberDialog,
        &[KeyCode::Esc],
    ),
    k(
        "tab / shift-tab",
        "next / previous field (up down also move, except on Every)",
        NewTaskDialog,
        &[KeyCode::Tab, KeyCode::BackTab, KeyCode::Down, KeyCode::Up],
    ),
    k(
        "+",
        "Title / Labels: choose a parent; up selects No parent to detach",
        NewTaskDialog,
        &[KeyCode::Char('+')],
    ),
    k(
        "left right",
        "When: Today / Tomorrow / Date Picker / Float / Yesterday",
        NewTaskDialog,
        &[KeyCode::Left, KeyCode::Right],
    ),
    k(
        "up down",
        "Every: 1-99 (when Repeat is on; left right too)",
        NewTaskDialog,
        &[KeyCode::Tab],
    ),
    k(
        "m t w h f s u",
        "Weekly days Mo Tu We Th Fr Sa Su (or 1-7; space toggles the one under the cursor)",
        NewTaskDialog,
        &[KeyCode::Tab],
    ),
    k(
        "type / backspace",
        "edit Title or Labels (tags  @context); + at a word boundary chooses a parent",
        NewTaskDialog,
        &[KeyCode::Char('x'), KeyCode::Backspace],
    ),
    k(
        "down / enter",
        "Title and Labels: down moves into the suggestion list, up leaves it, Enter (Tab under Labels) picks; a picked label is inserted with a trailing space",
        NewTaskDialog,
        &[],
    ),
    k(
        "ctrl+d",
        "edit form only: delete the task (asks y/n; the Delete task line + Enter does the same; not undoable)",
        NewTaskDialog,
        &[],
    ),
    k(
        "enter",
        "create the task (a title held by a one-off is reused); in the edit form: save what changed",
        NewTaskDialog,
        &[KeyCode::Enter],
    ),
    k(
        "esc",
        "cancel, nothing is written (in the date picker: back)",
        NewTaskDialog,
        &[KeyCode::Esc],
    ),
    k(
        "tab / shift-tab",
        "next / previous field (up down also move, except on Days)",
        NewHabitDialog,
        &[KeyCode::Tab, KeyCode::BackTab, KeyCode::Down, KeyCode::Up],
    ),
    k(
        "left right",
        "Type: Check / Target / Limit;  Days: 1-7 (up down too)",
        NewHabitDialog,
        &[KeyCode::Left, KeyCode::Right],
    ),
    k(
        "type / backspace",
        "edit Title, Goal (digits and .) or Unit; Goal and Unit are hidden for Check",
        NewHabitDialog,
        &[KeyCode::Char('x'), KeyCode::Backspace],
    ),
    k(
        "ctrl+d",
        "edit form only: delete the habit (asks y/n; the Delete habit line + Enter does the same; not undoable)",
        NewHabitDialog,
        &[],
    ),
    k(
        "enter",
        "create the habit (Target and Limit need a goal above 0); in the edit form: save what changed",
        NewHabitDialog,
        &[KeyCode::Enter],
    ),
    k(
        "esc",
        "cancel, nothing is written",
        NewHabitDialog,
        &[KeyCode::Esc],
    ),
    k(
        "type / backspace",
        "filter the list (+x only projects, @x only contexts)",
        LabelsDialog,
        &[KeyCode::Char('x'), KeyCode::Backspace],
    ),
    k(
        "up down",
        "choose a label",
        LabelsDialog,
        &[KeyCode::Up, KeyCode::Down],
    ),
    k(
        "enter",
        "filter Today to rows with that label (Esc on Today clears)",
        LabelsDialog,
        &[KeyCode::Enter],
    ),
    k("esc", "close the popup", LabelsDialog, &[KeyCode::Esc]),
];
