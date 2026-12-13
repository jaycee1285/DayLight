//! End-to-end tests over a synthetic vault in a temp dir, rendered through
//! ratatui's `TestBackend`. The live vault is never touched.
use crate::app::{App, RELOAD_DEBOUNCE, StatusKind};
use crate::engine::Clock;
use crate::today::Item;
use chrono::NaiveDate;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use std::fs;
use std::path::Path;
use std::time::Instant;
use tempfile::TempDir;

const REPORT: &str = "---\ntags: [task, work]\nstatus: open\nscheduled: 2026-11-26\ndateModified: 2026-11-20T09:00:00.000Z\n---\nBody text\n";
const STRETCH: &str =
    "---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n";
const WATER: &str = "---\ntags: [habit]\nstatus: open\nhabit_type: target\nhabit_goal: 8\nhabit_unit: glasses\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n";
const DONE: &str = "---\ntags: [task]\nstatus: done\nscheduled: 2026-11-20\n---\n";
const LATE: &str = "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-24\n---\n";

struct Fixture {
    _dir: TempDir,
    vault: String,
    cache: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Tasks");
        fs::create_dir(&vault).unwrap();
        for (name, body) in [
            ("Write report.md", REPORT),
            ("Stretch daily.md", STRETCH),
            ("Drink Water.md", WATER),
            ("Old chore.md", DONE),
            ("Late errand.md", LATE),
        ] {
            fs::write(vault.join(name), body).unwrap();
        }
        Fixture {
            cache: dir.path().join("cache"),
            vault: vault.to_string_lossy().into_owned(),
            _dir: dir,
        }
    }
    fn app(&self) -> App {
        App::new(self.vault.clone(), self.cache.clone(), clock())
    }
    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(Path::new(&self.vault).join(name)).unwrap()
    }
    fn all_bytes(&self) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = fs::read_dir(&self.vault)
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().path().is_file())
            .map(|entry| {
                let path = entry.unwrap().path();
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    fs::read(&path).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }
}

fn clock() -> Clock {
    Clock::Fixed {
        today: NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(),
        timestamp: "2026-11-26T12:00:00-05:00".into(),
    }
}

fn render(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn keys(app: &mut App, text: &str) {
    for ch in text.chars() {
        press(app, KeyCode::Char(ch));
    }
}

/// Move the cursor onto the row with this title (expanding nothing).
fn select(app: &mut App, title: &str) {
    let position = app
        .today
        .items()
        .iter()
        .position(
            |item| matches!(item, Item::Row(index) if app.today.rows()[*index].title == title),
        )
        .unwrap_or_else(|| panic!("row {title} not visible:\n{}", render(app)));
    app.today.cursor = position;
}

#[test]
fn today_renders_engine_groups_and_hides_habits() {
    let fx = Fixture::new();
    let before = fx.all_bytes();
    let mut app = fx.app();
    app.connect();
    let screen = render(&app);
    // The current day reads "Today", not its date (John, 2026-11-29).
    assert!(
        screen.contains(" Today ") && !screen.contains("Thu Nov 26"),
        "{screen}"
    );
    assert!(screen.contains("NOW (2)"), "{screen}");
    assert!(screen.contains("Write report"), "{screen}");
    assert!(screen.contains("Stretch daily"), "{screen}");
    assert!(screen.contains("work"), "tags except task: {screen}");
    assert!(
        screen.contains("PAST (1)") && screen.contains("Late errand"),
        "{screen}"
    );
    assert!(
        screen.contains("Tue Nov 24"),
        "past row shows its date: {screen}"
    );
    assert!(screen.contains("UPCOMING (0)"), "{screen}");
    assert!(screen.contains("WRAPPED (1) ▸"), "{screen}");
    assert!(
        !screen.contains("Old chore"),
        "wrapped starts collapsed: {screen}"
    );
    assert!(!screen.contains("Drink Water"), "habits hidden: {screen}");
    assert!(!screen.contains("cached"), "{screen}");
    // Engine order puts Now before Past before Upcoming before Wrapped.
    assert!(screen.find("NOW").unwrap() < screen.find("PAST").unwrap());
    assert!(screen.find("PAST").unwrap() < screen.find("WRAPPED").unwrap());
    // Expanding Wrapped shows the done task.
    select_header(&mut app, "WRAPPED");
    press(&mut app, KeyCode::Enter);
    assert!(render(&app).contains("Old chore"));
    // Opening and viewing never writes (no maintain_today).
    assert_eq!(before, fx.all_bytes());
}

fn select_header(app: &mut App, label: &str) {
    let position = app
        .today
        .items()
        .iter()
        .position(|item| matches!(item, Item::Header(group) if group.label() == label))
        .unwrap();
    app.today.cursor = position;
}

#[test]
fn space_then_undo_round_trips_bytes_exactly() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    for (title, file) in [
        ("Write report", "Write report.md"),
        ("Stretch daily", "Stretch daily.md"),
    ] {
        let original = fx.read(file);
        select(&mut app, title);
        press(&mut app, KeyCode::Char(' '));
        assert_ne!(original, fx.read(file), "{title} should change on disk");
        assert!(
            app.status.as_ref().unwrap().text.starts_with("✓ Completed"),
            "{:?}",
            app.status
        );
        press(&mut app, KeyCode::Char('u'));
        assert_eq!(original, fx.read(file), "{title} bytes after undo");
        assert!(
            app.status.as_ref().unwrap().text.starts_with("Undid"),
            "{:?}",
            app.status
        );
        assert!(render(&app).contains(title));
    }
}

#[test]
fn completed_one_off_moves_to_wrapped_and_can_be_reopened() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Char(' '));
    assert!(
        String::from_utf8(fx.read("Write report.md"))
            .unwrap()
            .contains("2026-11-26")
    );
    let screen = render(&app);
    assert!(
        screen.contains("NOW (1)") && screen.contains("WRAPPED (2)"),
        "{screen}"
    );
    // Reopen it from the expanded Wrapped group with the same key.
    select_header(&mut app, "WRAPPED");
    press(&mut app, KeyCode::Enter);
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Char(' '));
    assert!(
        app.status.as_ref().unwrap().text.starts_with("✓ Reopened"),
        "{:?}",
        app.status
    );
    assert!(render(&app).contains("NOW (2)"));
}

#[test]
fn move_dialog_t_m_move_one_off_and_recurring_and_undo() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let report = fx.read("Write report.md");
    select(&mut app, "Write report");
    keys(&mut app, "m");
    let screen = render(&app);
    for text in [
        "Move \"Write report\"",
        "t  Today (Today)",
        "m  Tomorrow (Fri Nov 27)",
        "d  Date Picker…",
        "Esc  Cancel",
    ] {
        assert!(screen.contains(text), "{text}\n{screen}");
    }
    keys(&mut app, "m");
    let moved = String::from_utf8(fx.read("Write report.md")).unwrap();
    assert!(moved.contains("2026-11-27"), "{moved}");
    assert_eq!(
        app.status.as_ref().unwrap().text,
        "✓ Moved \"Write report\" to Fri Nov 27 — u to undo"
    );
    let screen = render(&app);
    assert!(
        screen.contains("NOW (1)") && screen.contains("UPCOMING (1)"),
        "{screen}"
    );
    keys(&mut app, "u");
    assert_eq!(report, fx.read("Write report.md"));

    // `t` moves to today (the row is Past-dated, so this changes the file).
    keys(&mut app, "mt");
    let moved = String::from_utf8(fx.read("Write report.md")).unwrap();
    assert!(moved.contains("2026-11-26"), "{moved}");
    keys(&mut app, "u");

    // Arrows + Enter: Down once is Tomorrow.
    select(&mut app, "Write report");
    keys(&mut app, "m");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(
        String::from_utf8(fx.read("Write report.md"))
            .unwrap()
            .contains("2026-11-27")
    );
    keys(&mut app, "u");

    // Recurring rows move their instance.
    let stretch = fx.read("Stretch daily.md");
    select(&mut app, "Stretch daily");
    keys(&mut app, "mm");
    let moved = String::from_utf8(fx.read("Stretch daily.md")).unwrap();
    assert!(
        moved.contains("rescheduled_instances") && moved.contains("2026-11-27"),
        "{moved}"
    );
    keys(&mut app, "u");
    assert_eq!(stretch, fx.read("Stretch daily.md"));
}

#[test]
fn move_dialog_date_picker_types_digits_and_keeps_an_explicit_year() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let report = fx.read("Write report.md");
    select(&mut app, "Write report");
    keys(&mut app, "md");
    let screen = render(&app);
    assert!(
        screen.contains("Month") && screen.contains("Day"),
        "{screen}"
    );
    keys(&mut app, "1130");
    let screen = render(&app);
    assert!(screen.contains("→ Mon Nov 30, 2026"), "{screen}");
    press(&mut app, KeyCode::Enter);
    let moved = String::from_utf8(fx.read("Write report.md")).unwrap();
    assert!(moved.contains("2026-11-30"), "{moved}");
    assert_eq!(
        app.status.as_ref().unwrap().text,
        "✓ Moved \"Write report\" to Mon Nov 30 — u to undo"
    );
    keys(&mut app, "u");
    assert_eq!(report, fx.read("Write report.md"));

    // Nov 20 is past: preserve the explicit year so past scheduling works.
    select(&mut app, "Write report");
    keys(&mut app, "md1120");
    assert!(render(&app).contains("→ Fri Nov 20, 2026"));
    press(&mut app, KeyCode::Enter);
    assert!(
        String::from_utf8(fx.read("Write report.md"))
            .unwrap()
            .contains("2026-11-20")
    );
    keys(&mut app, "u");

    // Arrows and clamping: Feb 31 -> Feb 28 (2026).
    select(&mut app, "Write report");
    keys(&mut app, "md");
    press(&mut app, KeyCode::Down); // month 11 -> 10
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Left);
    keys(&mut app, "02");
    keys(&mut app, "31");
    assert!(
        render(&app).contains("→ Sat Feb 28, 2026"),
        "{}",
        render(&app)
    );
    // Esc goes back to the options, Esc again cancels; nothing written.
    press(&mut app, KeyCode::Esc);
    assert!(render(&app).contains("Date Picker…"));
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_none());
    assert_eq!(report, fx.read("Write report.md"));
}

#[test]
fn esc_in_the_move_dialog_writes_nothing() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    select(&mut app, "Write report");
    keys(&mut app, "m");
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_none());
    keys(&mut app, "md");
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_none());
    assert_eq!(before, fx.all_bytes());
    // The old `r` sequence is gone.
    keys(&mut app, "rT");
    assert_eq!(before, fx.all_bytes());
}

#[test]
fn left_right_fold_groups_and_move_between_header_and_rows() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let past_rows = app.today.count(crate::engine::Group::Past);
    assert!(past_rows > 0);
    select(&mut app, "Late errand");
    press(&mut app, KeyCode::Left);
    assert!(
        matches!(app.today.items()[app.today.cursor], Item::Header(g) if g.label() == "PAST"),
        "{}",
        render(&app)
    );
    assert!(!app.today.is_expanded(crate::engine::Group::Past));
    assert!(!render(&app).contains("Late errand"));
    // Right expands the collapsed header, then moves into its first row.
    press(&mut app, KeyCode::Right);
    assert!(app.today.is_expanded(crate::engine::Group::Past));
    assert!(matches!(
        app.today.items()[app.today.cursor],
        Item::Header(_)
    ));
    press(&mut app, KeyCode::Right);
    assert!(app.today.selected_row().is_some());
    // Left on a header collapses it; Enter still toggles.
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Left);
    assert!(!app.today.is_expanded(crate::engine::Group::Past));
    press(&mut app, KeyCode::Enter);
    assert!(app.today.is_expanded(crate::engine::Group::Past));
    // Down crosses from header to row to the next header.
    press(&mut app, KeyCode::Down);
    assert!(app.today.selected_row().is_some());
}

#[test]
fn f1_h_and_question_mark_open_help() {
    for code in [KeyCode::F(1), KeyCode::Char('h'), KeyCode::Char('?')] {
        let fx = Fixture::new();
        let mut app = fx.app();
        app.connect();
        press(&mut app, code);
        assert!(render(&app).contains("Help: all keys"), "{code:?}");
        press(&mut app, KeyCode::F(1));
        assert!(app.help.is_none());
    }
}

const CONTEXT: &str = "intro line\n\n## 2026-11-25\nQuiet one\n\n## 2026-11-20\nOlder\n";

fn context_path(fx: &Fixture) -> std::path::PathBuf {
    Path::new(&fx.vault).parent().unwrap().join("context.md")
}

#[test]
fn c_saves_only_the_days_section_and_empty_removes_it() {
    let fx = Fixture::new();
    fs::write(context_path(&fx), CONTEXT).unwrap();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "c");
    let screen = render(&app);
    assert!(screen.contains("Context for Today"), "{screen}");
    keys(&mut app, "Hello there");
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none());
    assert_eq!(app.status.as_ref().unwrap().text, "Saved context for Today");
    let text = fs::read_to_string(context_path(&fx)).unwrap();
    assert!(text.contains("## 2026-11-26\nHello ther"), "{text:?}");
    // Every other byte survives: the new section is the only addition.
    assert_eq!(text.replace("## 2026-11-26\nHello ther\n\n", ""), CONTEXT);
    assert!(render(&app).contains("Hello ther"));
    // Pre-filled on reopen; Esc writes nothing.
    keys(&mut app, "c");
    assert!(render(&app).contains("Hello ther_"));
    let before = fs::read(context_path(&fx)).unwrap();
    keys(&mut app, "zz");
    press(&mut app, KeyCode::Esc);
    assert_eq!(before, fs::read(context_path(&fx)).unwrap());
    // Empty value on Enter removes the entry; the rest is byte-identical.
    keys(&mut app, "c");
    for _ in 0..40 {
        press(&mut app, KeyCode::Backspace);
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(context_path(&fx)).unwrap(), CONTEXT);
    // `u` does not undo context saves.
    keys(&mut app, "u");
    assert_eq!(fs::read_to_string(context_path(&fx)).unwrap(), CONTEXT);
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

#[test]
fn context_save_creates_a_missing_file_and_c_still_toggles_in_the_log_dialog() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    assert!(!context_path(&fx).exists());
    keys(&mut app, "cFirst");
    press(&mut app, KeyCode::Enter);
    let text = fs::read_to_string(context_path(&fx)).unwrap();
    assert!(text.contains("## 2026-11-26\nFirst"), "{text:?}");
    select(&mut app, "Write report");
    keys(&mut app, "lc");
    assert!(render(&app).contains("[x] Also mark complete"));
    press(&mut app, KeyCode::Esc);
}

#[test]
fn a_context_file_changed_between_read_and_save_is_reapplied_not_overwritten() {
    let fx = Fixture::new();
    let path = context_path(&fx);
    fs::write(&path, CONTEXT).unwrap();
    let dir = path.parent().unwrap().to_string_lossy().into_owned();
    let mut hits = Vec::new();
    crate::context::save_with(
        &dir,
        d(2026, 11, 26),
        d(2026, 11, 26),
        "Mine",
        &mut |attempt| {
            hits.push(attempt);
            if attempt == 0 {
                // Syncthing delivers a newer file mid-save.
                fs::write(&path, format!("{CONTEXT}\n## 2026-11-24\nFrom the phone\n")).unwrap();
            }
        },
    )
    .unwrap();
    assert_eq!(hits, vec![0, 1], "one re-apply");
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("From the phone") && text.contains("## 2026-11-26\nMine"),
        "{text:?}"
    );
    assert!(text.contains("Quiet one") && text.contains("intro line"));
}

#[test]
fn day_navigation_and_total() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "]");
    let screen = render(&app);
    assert!(
        screen.contains("Fri Nov 27") && !screen.contains("tomorrow"),
        "{screen}"
    );
    keys(&mut app, "[");
    keys(&mut app, "[");
    assert!(
        render(&app).contains(" Yesterday "),
        "the day before reads Yesterday"
    );
    keys(&mut app, "[");
    assert!(
        render(&app).contains("Tue Nov 24"),
        "older days read as dates"
    );
    keys(&mut app, "t");
    assert!(render(&app).contains(" Today "));
    keys(&mut app, "[");
    assert!(render(&app).contains(" Yesterday "));
    assert!(render(&app).contains("0m logged"));
}

#[test]
fn first_paint_renders_from_cache_before_the_engine_refresh() {
    let fx = Fixture::new();
    let mut first = fx.app();
    first.connect();
    first.save_first_paint();
    assert!(fx.cache.join("first-paint.json").exists());

    let mut app = fx.app();
    app.first_paint();
    assert!(app.client.is_none() && !app.loaded, "no engine yet");
    let screen = render(&app);
    assert!(
        screen.contains("Write report") && screen.contains("Stretch daily"),
        "{screen}"
    );
    assert!(screen.contains("cached"), "{screen}");
    // Writes are refused until the vault is read, and say so.
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.status.as_ref().unwrap().kind, StatusKind::Error);
    assert!(
        String::from_utf8(fx.read("Write report.md"))
            .unwrap()
            .contains("status: open")
    );
    app.connect();
    assert!(app.loaded && !render(&app).contains("cached"));
}

#[test]
fn no_cache_means_no_first_paint() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.first_paint();
    assert!(app.today.snapshot().is_none());
    assert!(render(&app).contains("loading"));
}

#[test]
fn external_edit_is_picked_up_after_the_debounce() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    fs::write(
        Path::new(&fx.vault).join("Brand new.md"),
        "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\n---\n",
    )
    .unwrap();
    let now = Instant::now();
    app.request_reload(now);
    app.tick(now);
    assert!(!render(&app).contains("Brand new"), "debounced");
    app.tick(now + RELOAD_DEBOUNCE);
    assert!(render(&app).contains("Brand new"));
    // `R` forces it too.
    fs::remove_file(Path::new(&fx.vault).join("Brand new.md")).unwrap();
    press(&mut app, KeyCode::Char('R'));
    assert!(!render(&app).contains("Brand new"));
}

#[test]
fn protocol_errors_show_in_the_status_line_without_panicking() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    fs::remove_file(Path::new(&fx.vault).join("Write report.md")).unwrap();
    press(&mut app, KeyCode::Char(' '));
    let status = app.status.clone().expect("an error is reported");
    assert_eq!(status.kind, StatusKind::Error, "{status:?}");
    assert!(render(&app).contains(&status.text.chars().take(20).collect::<String>()));
}

#[test]
fn missing_vault_is_reported_not_fatal() {
    let mut app = App::new(
        "/nonexistent/day-tui-test".into(),
        "/nonexistent/cache".into(),
        clock(),
    );
    app.first_paint();
    app.connect();
    assert_eq!(app.status.as_ref().unwrap().kind, StatusKind::Error);
    assert!(render(&app).contains("cannot open vault"));
    keys(&mut app, "q");
    assert!(app.should_quit);
}

// ---- part B: habits, time logging, badges, context, colors ----

const CIGS: &str = "---\ntags: [habit]\nstatus: open\nhabit_type: limit\nhabit_goal: 4\nhabit_unit: cigs\nhabit_entries: {2026-11-26: 3}\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n";
const MORNING: &str = "---\ntags: [habit]\nstatus: open\nhabit_type: check\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\n";
const MULTI: &str = "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\ntimeEntries:\n  - date: 2026-11-25\n    minutes: 45\n  - date: 2026-11-26\n    minutes: 10\n---\n";
const DUE: &str = "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\ndue: 2026-11-30\n---\n";

fn habit_fixture() -> Fixture {
    let fx = Fixture::new();
    for (name, body) in [("Cigs.md", CIGS), ("Morning Stretch.md", MORNING)] {
        fs::write(Path::new(&fx.vault).join(name), body).unwrap();
    }
    fx
}

fn file_text(fx: &Fixture, name: &str) -> String {
    String::from_utf8(fx.read(name)).unwrap()
}

fn select_habit(app: &mut App, title: &str) {
    app.habits.cursor = app
        .habits
        .rows
        .iter()
        .position(|row| row.title == title)
        .unwrap_or_else(|| panic!("habit {title} missing:\n{}", render(app)));
}

fn habits_app(fx: &Fixture) -> App {
    let mut app = fx.app();
    app.connect();
    press(&mut app, KeyCode::Tab);
    app
}

#[test]
fn habits_render_values_states_and_rates() {
    let fx = habit_fixture();
    fs::write(
        Path::new(&fx.vault).join("Drink Water.md"),
        WATER.replacen(
            "recurrence:",
            "habit_entries: {2026-11-26: 5}\nrecurrence:",
            1,
        ),
    )
    .unwrap();
    let mut app = habits_app(&fx);
    let screen = render(&app);
    assert!(screen.contains("Today (1/3)"), "{screen}");
    assert!(screen.contains("5/8 glasses"), "{screen}");
    assert!(screen.contains("3/4 cigs"), "{screen}");
    assert!(
        screen.contains("Morning Stretch") && screen.contains("[ ] Morning Stretch"),
        "{screen}"
    );
    assert!(
        screen.contains("[x] Cigs"),
        "limit within goal is done: {screen}"
    );
    assert!(
        screen.contains('█') && screen.contains('░'),
        "meter: {screen}"
    );
    assert!(!screen.contains("Write report"), "tasks stay out: {screen}");
    // Stats come from the engine: `s` shows the week rate, `s` again the month.
    press(&mut app, KeyCode::Char('s'));
    let screen = render(&app);
    assert!(screen.contains("week") && screen.contains('%'), "{screen}");
    press(&mut app, KeyCode::Char('s'));
    assert!(render(&app).contains("month"));
    press(&mut app, KeyCode::Char('s'));
    assert!(render(&app).contains("all time"));
    press(&mut app, KeyCode::Char('s'));
    assert!(!render(&app).contains("all time"));
    // `y` switches the logging day; Cigs has no entry yesterday.
    press(&mut app, KeyCode::Char('y'));
    let screen = render(&app);
    assert!(screen.contains("Yesterday (0/3)"), "{screen}");
    assert!(screen.contains("-/4 cigs"), "{screen}");
    // Tab goes back to Today.
    press(&mut app, KeyCode::Tab);
    assert!(render(&app).contains("NOW ("));
}

#[test]
fn plus_plus_minus_leaves_one_in_the_file() {
    let fx = habit_fixture();
    let mut app = habits_app(&fx);
    select_habit(&mut app, "Drink Water");
    keys(&mut app, "++");
    assert!(file_text(&fx, "Drink Water.md").contains("2026-11-26: 2"));
    keys(&mut app, "-");
    let text = file_text(&fx, "Drink Water.md");
    assert!(
        text.contains("habit_entries") && text.contains("2026-11-26: 1"),
        "{text}"
    );
    assert!(render(&app).contains("1/8 glasses"));
    // Floor 0: a recorded zero is written, never negative.
    keys(&mut app, "--");
    let text = file_text(&fx, "Drink Water.md");
    assert!(
        text.contains("2026-11-26: 0") && !text.contains(": -"),
        "{text}"
    );
    // Yesterday gets its own key.
    keys(&mut app, "y+");
    assert!(file_text(&fx, "Drink Water.md").contains("2026-11-25: 1"));
}

#[test]
fn equals_zero_keeps_a_zero_and_empty_clears() {
    let fx = habit_fixture();
    let mut app = habits_app(&fx);
    select_habit(&mut app, "Cigs");
    keys(&mut app, "=0");
    assert!(render(&app).contains("0_"), "prompt shows the input");
    press(&mut app, KeyCode::Enter);
    let text = file_text(&fx, "Cigs.md");
    assert!(text.contains("2026-11-26: 0"), "zero is data: {text}");
    assert!(render(&app).contains("0/4 cigs"));
    keys(&mut app, "=");
    press(&mut app, KeyCode::Enter);
    let text = file_text(&fx, "Cigs.md");
    assert!(!text.contains("2026-11-26:"), "absent, not zero: {text}");
    assert!(render(&app).contains("-/4 cigs"));
    // A bad number is refused with a message, and esc cancels without writing.
    keys(&mut app, "=7");
    press(&mut app, KeyCode::Esc);
    assert!(!file_text(&fx, "Cigs.md").contains("2026-11-26:"));
    keys(&mut app, "=2.5");
    press(&mut app, KeyCode::Enter);
    assert!(file_text(&fx, "Cigs.md").contains("2026-11-26: 2.5"));
}

#[test]
fn space_toggles_a_check_habit_and_refuses_numeric() {
    let fx = habit_fixture();
    let mut app = habits_app(&fx);
    select_habit(&mut app, "Morning Stretch");
    keys(&mut app, " ");
    assert!(
        file_text(&fx, "Morning Stretch.md").contains("2026-11-26"),
        "{}",
        file_text(&fx, "Morning Stretch.md")
    );
    let screen = render(&app);
    assert!(screen.contains("[x] Morning Stretch"), "{screen}");
    keys(&mut app, " ");
    assert!(!file_text(&fx, "Morning Stretch.md").contains("complete_instances: [2026-11-26"));
    assert!(render(&app).contains("[ ] Morning Stretch"));
    // Numeric habits are not toggled by space; `+` on a check habit is refused.
    let water = fx.read("Drink Water.md");
    select_habit(&mut app, "Drink Water");
    keys(&mut app, " ");
    assert_eq!(water, fx.read("Drink Water.md"));
    select_habit(&mut app, "Morning Stretch");
    let stretch = fx.read("Morning Stretch.md");
    keys(&mut app, "+");
    assert_eq!(stretch, fx.read("Morning Stretch.md"));
}

#[test]
fn l_stepper_logs_to_the_viewed_day_and_again_adds_a_session() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "[");
    select(&mut app, "Late errand");
    keys(&mut app, "l");
    assert!(app.prompt.is_some());
    assert!(render(&app).contains("Minutes: 15"), "{}", render(&app));
    keys(&mut app, "L");
    assert!(render(&app).contains("Minutes: 30"));
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none());
    let text = file_text(&fx, "Late errand.md");
    assert!(
        text.contains("date: 2026-11-25") && text.contains("minutes: 30"),
        "{text}"
    );
    let screen = render(&app);
    assert!(screen.contains("30m"), "{screen}");
    // Again: a separate session, not a merge.
    select(&mut app, "Late errand");
    keys(&mut app, "lL");
    press(&mut app, KeyCode::Enter);
    let text = file_text(&fx, "Late errand.md");
    assert_eq!(text.matches("minutes: 30").count(), 2, "{text}");
    assert!(render(&app).contains("1h logged"), "{}", render(&app));
    // Cancel writes nothing.
    let before = fx.read("Late errand.md");
    select(&mut app, "Late errand");
    keys(&mut app, "lL");
    press(&mut app, KeyCode::Esc);
    assert_eq!(before, fx.read("Late errand.md"));
}

#[test]
fn stepper_clamps_and_cannot_log_in_the_future() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "]");
    select_any_row(&mut app);
    keys(&mut app, "l");
    let Some(crate::prompt::Prompt::Log(log)) = app.prompt.clone() else {
        panic!("log prompt expected");
    };
    assert_eq!(log.log_day, clock().today(), "viewing tomorrow logs today");
    keys(&mut app, &"H".repeat(10));
    assert_eq!(min_of(&app), 5);
    keys(&mut app, &"L".repeat(40));
    assert_eq!(min_of(&app), 480);
    keys(&mut app, "]]");
    let Some(crate::prompt::Prompt::Log(log)) = app.prompt.clone() else {
        panic!("log prompt expected");
    };
    assert_eq!(log.log_day, clock().today());
    keys(&mut app, "y");
    let Some(crate::prompt::Prompt::Log(log)) = app.prompt.clone() else {
        panic!();
    };
    assert_eq!(log.log_day, clock().today().pred_opt().unwrap());
}

fn min_of(app: &App) -> u32 {
    match &app.prompt {
        Some(crate::prompt::Prompt::Log(log)) => log.minutes,
        other => panic!("{other:?}"),
    }
}

fn select_any_row(app: &mut App) {
    app.today.cursor = app
        .today
        .items()
        .iter()
        .position(|item| matches!(item, Item::Row(_)))
        .expect("a visible row");
}

#[test]
fn log_and_finish_logs_and_completes() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    keys(&mut app, "L");
    assert!(
        render(&app).contains("[x] Also mark complete"),
        "{}",
        render(&app)
    );
    keys(&mut app, "L");
    press(&mut app, KeyCode::Enter);
    let text = file_text(&fx, "Write report.md");
    assert!(text.contains("minutes: 30"), "{text}");
    assert!(text.contains("2026-11-26"), "{text}");
    let screen = render(&app);
    assert!(
        screen.contains("NOW (1)") && screen.contains("WRAPPED (2)"),
        "{screen}"
    );
    // `c` inside the stepper turns the completion off: only time is logged.
    select(&mut app, "Stretch daily");
    keys(&mut app, "lc");
    assert!(
        render(&app).contains("[x] Also mark complete"),
        "{}",
        render(&app)
    );
    keys(&mut app, "c");
    press(&mut app, KeyCode::Enter);
    assert!(render(&app).contains("NOW (1)"), "{}", render(&app));
    // One undo removes the whole logged session.
    keys(&mut app, "u");
    assert!(!file_text(&fx, "Stretch daily.md").contains("minutes"));
}

#[test]
fn badge_shows_only_the_viewed_days_minutes() {
    let fx = Fixture::new();
    fs::write(Path::new(&fx.vault).join("Multi.md"), MULTI).unwrap();
    let mut app = fx.app();
    app.connect();
    let screen = render(&app);
    let line = screen.lines().find(|l| l.contains("Multi")).expect("row");
    assert!(line.contains("Multi 10m"), "{line}");
    assert!(!line.contains('('), "{line}");
    assert_eq!(line.matches("10m").count(), 1, "{line}");
    assert!(!line.contains("55m") && !line.contains("45m"), "{line}");
    assert!(screen.contains("10m logged"), "{screen}");
    keys(&mut app, "[");
    let screen = render(&app);
    assert!(screen.contains("45m logged"), "{screen}");
}

#[test]
fn due_marker_shows_by_mm_dd() {
    let fx = Fixture::new();
    fs::write(Path::new(&fx.vault).join("Deadline.md"), DUE).unwrap();
    let mut app = fx.app();
    app.connect();
    let screen = render(&app);
    let line = screen
        .lines()
        .find(|l| l.contains("Deadline"))
        .expect("row");
    assert!(line.contains("by Mon Nov 30"), "{line}");
}

#[test]
fn context_line_renders_the_viewed_days_entry() {
    let fx = Fixture::new();
    let context = Path::new(&fx.vault).parent().unwrap().join("context.md");
    fs::write(
        &context,
        "## 2026-11-26\nGot arrested\n\n## 2026-11-25\nQuiet one\n",
    )
    .unwrap();
    let before = fs::read(&context).unwrap();
    let mut app = fx.app();
    app.first_paint();
    app.connect();
    let screen = render(&app);
    assert!(screen.contains("Got arrested"), "{screen}");
    assert!(!screen.contains("Quiet one"), "{screen}");
    keys(&mut app, "[");
    let screen = render(&app);
    assert!(screen.contains("Quiet one") && !screen.contains("Got arrested"));
    keys(&mut app, "[");
    assert!(!render(&app).contains("Quiet one"));
    assert_eq!(before, fs::read(&context).unwrap(), "read-only");
    // A missing file shows nothing.
    fs::remove_file(&context).unwrap();
    keys(&mut app, "t");
    assert!(!render(&app).contains("Got arrested"));
}

fn colors_of(app: &App) -> Vec<ratatui::style::Color> {
    let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .flat_map(|cell| [cell.fg, cell.bg, cell.underline_color])
        .collect()
}

#[test]
fn only_reset_and_ansi_colors_are_emitted() {
    use ratatui::style::Color;
    let fx = habit_fixture();
    fs::write(Path::new(&fx.vault).join("Deadline.md"), DUE).unwrap();
    let mut app = fx.app();
    app.connect();
    let mut seen = colors_of(&app);
    keys(&mut app, "l");
    seen.extend(colors_of(&app));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Tab);
    seen.extend(colors_of(&app));
    keys(&mut app, "s");
    seen.extend(colors_of(&app));
    assert!(
        seen.iter()
            .all(|c| matches!(c, Color::Reset | Color::Indexed(0..=15))),
        "{seen:?}"
    );
    assert!(seen.iter().any(|c| matches!(c, Color::Indexed(_))));
    assert!(!seen.contains(&Color::Indexed(4)), "no blue accent");
}

#[test]
fn no_color_drops_every_color() {
    use ratatui::style::Color;
    let fx = habit_fixture();
    let mut app = fx.app();
    app.connect();
    crate::theme::set_no_color(true);
    let mut seen = colors_of(&app);
    press(&mut app, KeyCode::Tab);
    seen.extend(colors_of(&app));
    crate::theme::set_no_color(false);
    assert!(seen.iter().all(|c| *c == Color::Reset), "{seen:?}");
}

// ---- dialogs, status line, help ----

fn count(text: &str, needle: &str) -> usize {
    text.matches(needle).count()
}

#[test]
fn log_dialog_renders_toggles_and_enter_writes_exactly_once() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    keys(&mut app, "l");
    let screen = render(&app);
    for needle in [
        "Log time: Write report",
        "Minutes: 15",
        "[←/h −5  →/l +5  H −15  L +15]",
        "Day: Today   ",
        "[t today · y yesterday · [ ] step]",
        "[ ] Also mark complete",
        "[c toggle]",
        "Enter  Log",
        "Esc  Cancel",
        "Write report",
    ] {
        assert!(screen.contains(needle), "missing {needle}:\n{screen}");
    }
    assert!(!screen.contains("Log & complete"), "{screen}");
    // The list stays visible behind the dialog.
    assert!(screen.contains("NOW (2)"), "{screen}");
    keys(&mut app, "l");
    assert!(render(&app).contains("Minutes: 20"));
    keys(&mut app, "c");
    let screen = render(&app);
    assert!(screen.contains("[x] Also mark complete"), "{screen}");
    assert!(screen.contains("Enter  Log & complete"), "{screen}");
    keys(&mut app, "c");
    // `]` never goes into the future.
    keys(&mut app, "]");
    assert!(render(&app).contains("Day: Today"));
    keys(&mut app, "y");
    assert!(render(&app).contains("Day: Yesterday   "));
    let before = file_text(&fx, "Write report.md");
    assert_eq!(count(&before, "minutes:"), 0);
    press(&mut app, KeyCode::Enter);
    let after = file_text(&fx, "Write report.md");
    assert_eq!(count(&after, "minutes: 20"), 1, "{after}");
    assert_eq!(count(&after, "minutes:"), 1, "{after}");
    assert!(app.prompt.is_none());
    let status = app.status.as_ref().unwrap().text.clone();
    assert!(
        status.contains("Logged 20m on \"Write report\"") && status.contains("u to undo"),
        "{status}"
    );
    // A second Enter is a fold key now, not another write.
    press(&mut app, KeyCode::Enter);
    assert_eq!(file_text(&fx, "Write report.md"), after);
}

#[test]
fn capital_l_opens_with_complete_on_and_log_and_finish_writes() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    keys(&mut app, "L");
    assert!(render(&app).contains("[x] Also mark complete"));
    press(&mut app, KeyCode::Enter);
    let text = file_text(&fx, "Write report.md");
    assert!(
        text.contains("minutes: 15") && text.contains("2026-11-26"),
        "{text}"
    );
    assert!(app.status.as_ref().unwrap().text.contains("u to undo"));
}

#[test]
fn esc_closes_every_dialog_and_writes_nothing() {
    let fx = habit_fixture();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    select(&mut app, "Write report");
    keys(&mut app, "lllc");
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_none());
    assert_eq!(before, fx.all_bytes());
    press(&mut app, KeyCode::Tab);
    select_habit(&mut app, "Cigs");
    keys(&mut app, "=12");
    assert!(render(&app).contains("Value for Cigs (limit 4 cigs): 12_"));
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_none());
    assert_eq!(before, fx.all_bytes());
}

#[test]
fn number_dialog_renders_its_labels_and_footer() {
    let fx = habit_fixture();
    let mut app = habits_app(&fx);
    select_habit(&mut app, "Cigs");
    keys(&mut app, "=");
    let screen = render(&app);
    for needle in [
        "Value for Cigs (limit 4 cigs): ___",
        "Enter  Save",
        "Empty + Enter  Clear (no entry)",
        "0 = recorded zero",
        "Esc  Cancel",
    ] {
        assert!(screen.contains(needle), "missing {needle}:\n{screen}");
    }
}

#[test]
fn space_status_says_how_to_undo_and_u_reports_it() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    keys(&mut app, " ");
    let status = app.status.as_ref().unwrap().text.clone();
    assert_eq!(status, "✓ Completed \"Write report\" — u to undo");
    assert!(render(&app).contains("u to undo"));
    keys(&mut app, "u");
    assert!(app.status.as_ref().unwrap().text.starts_with("Undid"));
    select(&mut app, "Write report");
    keys(&mut app, "mt");
    assert!(app.status.as_ref().unwrap().text.contains("u to undo"));
}

#[test]
fn question_mark_renders_help_from_the_key_table() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    assert!(render(&app).contains("h help"));
    keys(&mut app, "?");
    let screen = render(&app);
    assert!(
        screen.contains("space") && screen.contains("Tab"),
        "{screen}"
    );
    assert!(screen.contains("Help: all keys") && screen.contains("Global"));
    // Scrolling reaches the dialog sections.
    press(&mut app, KeyCode::End);
    let screen = render(&app);
    assert!(screen.contains("New habit dialog"), "{screen}");
    keys(&mut app, "?");
    assert!(app.help.is_none());
    assert!(!render(&app).contains("Help: all keys"));
}

#[test]
fn h_opens_help_but_stays_minus_five_inside_the_log_dialog() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "h");
    assert!(render(&app).contains("Help: all keys"));
    keys(&mut app, "h");
    assert!(app.help.is_none());
    // In the log dialog, h is −5 minutes, not help.
    select(&mut app, "Write report");
    keys(&mut app, "l");
    assert!(render(&app).contains("Minutes: 15"));
    let before = render(&app);
    keys(&mut app, "h");
    let after = render(&app);
    assert!(app.help.is_none(), "h must not open help inside the dialog");
    assert_ne!(before, after, "h changed the minutes");
    assert!(after.contains("Minutes: 10"), "{after}");
    press(&mut app, KeyCode::Esc);
}

#[test]
fn every_key_in_the_table_is_handled() {
    use crate::keys::{KEYS, Section};
    for key in KEYS {
        for code in key.probe {
            // A fresh vault per probe: earlier probes complete and log things.
            let fx = habit_fixture();
            let mut app = fx.app();
            app.connect();
            select(&mut app, "Write report");
            match key.section {
                Section::Global => {}
                Section::Today => {}
                Section::Habits => {
                    app.view = crate::app::View::Habits;
                    select_habit(&mut app, "Cigs");
                }
                Section::LogDialog => keys(&mut app, "l"),
                Section::MoveDialog => keys(&mut app, "m"),
                Section::DatePicker => keys(&mut app, "md"),
                Section::ContextDialog => keys(&mut app, "c"),
                Section::NewTaskDialog => keys(&mut app, "a"),
                Section::LabelsDialog => keys(&mut app, "#"),
                Section::NewHabitDialog => {
                    app.view = crate::app::View::Habits;
                    keys(&mut app, "a");
                }
                Section::NumberDialog => {
                    app.view = crate::app::View::Habits;
                    select_habit(&mut app, "Cigs");
                    keys(&mut app, "=");
                }
            }
            if !matches!(
                key.section,
                Section::Global | Section::Today | Section::Habits
            ) {
                assert!(app.prompt.is_some(), "{} did not open a dialog", key.keys);
            }
            let handled = app.handle_key(KeyEvent::new(*code, KeyModifiers::NONE));
            assert!(
                handled,
                "{:?} ({}) in {:?} is in the table but not handled",
                code, key.keys, key.section
            );
        }
    }
}

// ---- New task / New habit dialogs -----------------------------------------

fn status_text(app: &App) -> String {
    app.status
        .as_ref()
        .map(|s| s.text.clone())
        .unwrap_or_default()
}

fn tab(app: &mut App, times: usize) {
    for _ in 0..times {
        press(app, KeyCode::Tab);
    }
}

/// Open New task on Today and type a title.
fn new_task(app: &mut App, title: &str) {
    keys(app, "a");
    assert!(app.prompt.is_some(), "a did not open the dialog");
    keys(app, title);
}

#[test]
fn new_task_dialog_weekly_creates_file_with_recurrence_and_labels() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    new_task(&mut app, "Ship it");
    // When is Today; Repeat: None -> Daily -> Weekly.
    tab(&mut app, 2);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    tab(&mut app, 1);
    press(&mut app, KeyCode::Up); // Every 2
    tab(&mut app, 1);
    keys(&mut app, "hmw"); // Thursday off (the default), Monday and Wednesday on
    let screen = render(&app);
    assert!(screen.contains("New task"), "{screen}");
    assert!(
        screen.contains("→ Repeats every 2 weeks on Mon, Wed starting Today"),
        "{screen}"
    );
    assert!(
        screen.contains("[Mo]") && screen.contains("[We]"),
        "{screen}"
    );
    tab(&mut app, 1);
    keys(&mut app, "chores House @home");
    assert!(
        !Path::new(&fx.vault).join("Ship it.md").exists(),
        "nothing is written before Enter"
    );
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none(), "{}", render(&app));
    let file = file_text(&fx, "Ship it.md");
    assert!(
        file.contains("DTSTART:20261126;FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE"),
        "{file}"
    );
    assert!(
        file.contains("chores") && file.contains("House") && file.contains("home"),
        "{file}"
    );
    assert_eq!(status_text(&app), "Added \"Ship it\" — u to undo");
}

#[test]
fn new_task_when_choices_and_someday() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    new_task(&mut app, "Someday thing");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Left); // Today -> Yesterday (wraps)
    press(&mut app, KeyCode::Left); // Yesterday -> Float
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right); // refused: Someday cannot repeat
    let screen = render(&app);
    assert!(screen.contains("Float tasks cannot repeat"), "{screen}");
    press(&mut app, KeyCode::Enter);
    let file = file_text(&fx, "Someday thing.md");
    assert!(file.contains("float"), "{file}");
    assert!(
        !file.contains("scheduled:") && !file.contains("recurrence"),
        "{file}"
    );
}

#[test]
fn new_task_pick_date_uses_the_picker_and_starts_on_the_viewed_day() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    new_task(&mut app, "Dated");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right); // Tomorrow
    press(&mut app, KeyCode::Right); // Pick date opens the picker
    keys(&mut app, "1203");
    assert!(
        render(&app).contains("→ Thu Dec 3, 2026"),
        "{}",
        render(&app)
    );
    press(&mut app, KeyCode::Enter); // back in the dialog
    assert!(
        render(&app).contains("Pick date (Thu Dec 3)"),
        "{}",
        render(&app)
    );
    press(&mut app, KeyCode::Enter);
    assert!(file_text(&fx, "Dated.md").contains("scheduled: 2026-12-03"));
    // The When choice starts on the viewed day.
    app.show_day(NaiveDate::from_ymd_opt(2026, 11, 27).unwrap());
    keys(&mut app, "a");
    assert!(
        render(&app).contains("→ One-off, Fri Nov 27"),
        "{}",
        render(&app)
    );
}

#[test]
fn new_task_reuse_reports_reused_and_undo_restores_bytes() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let before = fx.read("Write report.md");
    new_task(&mut app, "Write report");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right); // Tomorrow
    tab(&mut app, 2);
    keys(&mut app, "Home");
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        status_text(&app),
        "Reused \"Write report\" (history kept) — u to undo"
    );
    let after = file_text(&fx, "Write report.md");
    assert!(
        after.contains("Body text") && after.contains("scheduled: 2026-11-27"),
        "{after}"
    );
    assert!(after.contains("Home"), "{after}");
    keys(&mut app, "u");
    assert_eq!(fx.read("Write report.md"), before);
}

#[test]
fn new_task_title_held_by_habit_or_recurring_shows_error_and_writes_nothing() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    for title in ["Drink Water", "Stretch daily"] {
        new_task(&mut app, title);
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            app.status.as_ref().map(|s| s.kind),
            Some(StatusKind::Error),
            "{title}"
        );
        assert!(app.prompt.is_some(), "dialog stays open for {title}");
        assert!(
            render(&app).contains("! "),
            "inline error: {}",
            render(&app)
        );
        press(&mut app, KeyCode::Esc);
        assert_eq!(fx.all_bytes(), before, "{title}");
    }
}

#[test]
fn new_task_esc_and_empty_title_write_nothing() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    new_task(&mut app, "Nope");
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_none());
    assert_eq!(status_text(&app), "Cancelled, nothing written");
    keys(&mut app, "a");
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_some() && render(&app).contains("Type a title first"));
    press(&mut app, KeyCode::Esc);
    assert_eq!(fx.all_bytes(), before);
}

#[test]
fn undo_after_add_deletes_the_new_file_but_keeps_an_edited_one() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    new_task(&mut app, "Temp");
    press(&mut app, KeyCode::Enter);
    assert!(Path::new(&fx.vault).join("Temp.md").exists());
    keys(&mut app, "u");
    assert_eq!(fx.all_bytes(), before);
    assert!(
        status_text(&app).starts_with("Undid: Added \"Temp\""),
        "{}",
        status_text(&app)
    );

    new_task(&mut app, "Edited");
    press(&mut app, KeyCode::Enter);
    let path = Path::new(&fx.vault).join("Edited.md");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("\nsomeone typed here\n");
    fs::write(&path, &text).unwrap();
    keys(&mut app, "u");
    assert_eq!(fs::read_to_string(&path).unwrap(), text, "file kept");
    assert_eq!(app.status.as_ref().map(|s| s.kind), Some(StatusKind::Error));
    assert!(status_text(&app).contains("kept"), "{}", status_text(&app));
}

#[test]
fn new_habit_target_with_goal_unit_and_days() {
    let fx = habit_fixture();
    let mut app = habits_app(&fx);
    keys(&mut app, "a");
    keys(&mut app, "Push ups");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right); // Target
    assert!(
        render(&app).contains("Target: reach at least the goal"),
        "{}",
        render(&app)
    );
    tab(&mut app, 1);
    keys(&mut app, "50");
    tab(&mut app, 1);
    keys(&mut app, "reps");
    tab(&mut app, 1);
    for _ in 0..4 {
        press(&mut app, KeyCode::Down); // 7 -> 3
    }
    assert!(render(&app).contains("3 days a week"), "{}", render(&app));
    press(&mut app, KeyCode::Enter);
    assert_eq!(status_text(&app), "Added habit \"Push ups\" — u to undo");
    let file = file_text(&fx, "Push ups.md");
    assert!(
        file.contains("habit_type: target") && file.contains("habit_goal: 50"),
        "{file}"
    );
    assert!(file.contains("habit_unit: reps"), "{file}");
    assert!(file.contains('3'), "{file}");
    select_habit(&mut app, "Push ups");
    keys(&mut app, "u");
    assert!(!Path::new(&fx.vault).join("Push ups.md").exists());
}

#[test]
fn new_habit_check_hides_goal_and_unit_and_target_needs_a_goal() {
    let fx = habit_fixture();
    let mut app = habits_app(&fx);
    keys(&mut app, "a");
    let screen = render(&app);
    assert!(
        screen.contains("New habit") && !screen.contains("Goal") && !screen.contains("Unit"),
        "{screen}"
    );
    keys(&mut app, "Floss");
    press(&mut app, KeyCode::Enter);
    assert!(file_text(&fx, "Floss.md").contains("habit_type: check"));

    let before = fx.all_bytes();
    keys(&mut app, "a");
    keys(&mut app, "Pages");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right); // Target
    let screen = render(&app);
    assert!(
        screen.contains("Goal") && screen.contains("Unit"),
        "{screen}"
    );
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_some(), "Enter is blocked without a goal");
    assert!(
        render(&app).contains("Goal is required"),
        "{}",
        render(&app)
    );
    assert_eq!(fx.all_bytes(), before);
    press(&mut app, KeyCode::Esc);
    assert_eq!(fx.all_bytes(), before);
}

// ---- edit, delete, suggestions, label filter -------------------------------

const DISHES: &str = "---\ntags: [task, home]\nprojects: [House]\ncontexts: [kitchen]\nstatus: open\nscheduled: 2026-11-26\nmystery_key: keep me exactly\ndateModified: 2026-11-20T09:00:00.000Z\n---\nSome body\n";
const BIWEEKLY: &str = "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\nrecurrence: DTSTART:20261126;FREQ=WEEKLY;INTERVAL=2;BYDAY=TH,FR\nmystery_key: weekly\n---\n";
const CUSTOM: &str = "---\ntags: [task, chore]\nstatus: open\nscheduled: 2026-11-26\nrecurrence: DTSTART:20261101;FREQ=DAILY;UNTIL=20271231\n---\n";
const SOMEDAY: &str = "---\ntags: [task]\nstatus: float\nmystery_key: later\n---\n";

fn edit_fixture() -> Fixture {
    let fx = habit_fixture();
    for (name, body) in [
        ("Dishes.md", DISHES),
        ("Biweekly.md", BIWEEKLY),
        ("Custom.md", CUSTOM),
        ("Someday thing.md", SOMEDAY),
    ] {
        fs::write(Path::new(&fx.vault).join(name), body).unwrap();
    }
    fx
}

fn ctrl_d(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
}

/// Lines present in one text and not the other, ignoring `dateModified`.
fn diff_lines(before: &str, after: &str) -> Vec<String> {
    let keep = |line: &&str| !line.starts_with("dateModified");
    let (a, b): (Vec<&str>, Vec<&str>) = (
        before.lines().filter(keep).collect(),
        after.lines().filter(keep).collect(),
    );
    let mut out: Vec<String> = a
        .iter()
        .filter(|line| !b.contains(line))
        .map(|line| format!("-{line}"))
        .collect();
    out.extend(
        b.iter()
            .filter(|line| !a.contains(line))
            .map(|line| format!("+{line}")),
    );
    out
}

/// Open the collapsed Upcoming and Wrapped groups (bottom one first).
fn expand_all(app: &mut App) {
    for group in [
        crate::engine::Group::Wrapped,
        crate::engine::Group::Upcoming,
    ] {
        let at = app
            .today
            .items()
            .iter()
            .position(|item| *item == Item::Header(group))
            .unwrap();
        app.today.cursor = at;
        press(app, KeyCode::Right);
    }
}

fn open_edit(app: &mut App, title: &str) {
    select(app, title);
    keys(app, "e");
    assert!(app.prompt.is_some(), "e did not open for {title}");
}

#[test]
fn rrule_parser_reads_back_exactly_what_the_builder_emits() {
    use crate::create::{Repeat, build_rrule, parse_rrule};
    use chrono::Weekday;
    let day = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
    for (repeat, every, days) in [
        (Repeat::Daily, 1, vec![]),
        (Repeat::Daily, 3, vec![]),
        (Repeat::Weekly, 1, vec![Weekday::Thu]),
        (
            Repeat::Weekly,
            2,
            vec![Weekday::Mon, Weekday::Wed, Weekday::Sun],
        ),
        (Repeat::Monthly, 1, vec![]),
        (Repeat::Monthly, 12, vec![]),
        (Repeat::Yearly, 2, vec![]),
    ] {
        let rule = build_rrule(day, repeat, every, &days, 26).unwrap();
        let parts = parse_rrule(&rule).unwrap_or_else(|| panic!("{rule}"));
        assert_eq!(
            (parts.start, parts.repeat, parts.every),
            (day, repeat, every),
            "{rule}"
        );
        let again = build_rrule(
            parts.start,
            parts.repeat,
            parts.every,
            &parts.days,
            parts.month_day,
        )
        .unwrap();
        assert_eq!(again, rule, "round trip");
    }
    for custom in [
        "DTSTART:20261101;FREQ=DAILY;UNTIL=20271231",
        "DTSTART:20261101;FREQ=MONTHLY;BYDAY=1MO",
        "DTSTART:20261101;FREQ=DAILY;INTERVAL=1",
        "DTSTART:20261101;FREQ=MONTHLY",
        "DTSTART:20261101;FREQ=MONTHLY;BYMONTHDAY=32",
        "DTSTART:20261101;FREQ=DAILY;BYMONTHDAY=5",
        "DTSTART:20261101;FREQ=WEEKLY",
        "FREQ=DAILY;DTSTART:20261101",
        "DTSTART:20261101;FREQ=HOURLY",
    ] {
        assert!(parse_rrule(custom).is_none(), "{custom} must stay custom");
    }
}

#[test]
fn edit_prefills_from_the_row_and_an_untouched_save_writes_nothing() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    open_edit(&mut app, "Dishes");
    let screen = render(&app);
    assert!(screen.contains("Edit \"Dishes\""), "{screen}");
    assert!(screen.contains("Dishes_"), "{screen}");
    assert!(
        screen.contains("home +House @kitchen_") || screen.contains("home +House @kitchen"),
        "{screen}"
    );
    assert!(screen.contains("Enter  Save"), "{screen}");
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none());
    assert!(
        status_text(&app).contains("No changes"),
        "{}",
        status_text(&app)
    );
    assert_eq!(fx.all_bytes(), before);

    // Rule -> form -> the same rule: an untouched recurring save writes nothing.
    open_edit(&mut app, "Biweekly");
    let screen = render(&app);
    assert!(
        screen.contains("Every 2 weeks") && screen.contains("[Th]") && screen.contains("[Fr]"),
        "{screen}"
    );
    assert!(!screen.contains("[Mo]"), "{screen}");
    press(&mut app, KeyCode::Enter);
    assert_eq!(fx.all_bytes(), before);

    // Someday prefills When from `floating`.
    expand_all(&mut app);
    open_edit(&mut app, "Someday thing");
    let screen = render(&app);
    assert!(screen.contains("Someday"), "{screen}");
    press(&mut app, KeyCode::Enter);
    assert_eq!(fx.all_bytes(), before);
}

#[test]
fn edit_writes_only_the_changed_field_and_keeps_unknown_keys() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    // When: Today -> Tomorrow touches `scheduled` only.
    let before = file_text(&fx, "Dishes.md");
    open_edit(&mut app, "Dishes");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    let after = file_text(&fx, "Dishes.md");
    assert_eq!(
        diff_lines(&before, &after),
        vec!["-scheduled: 2026-11-26", "+scheduled: 2026-11-27"]
    );
    assert!(after.contains("mystery_key: keep me exactly"));
    assert!(
        status_text(&app).starts_with("Saved \"Dishes\""),
        "{}",
        status_text(&app)
    );

    // Labels: only the projects list changes, tags and contexts stay.
    let before = after;
    app.show_day(NaiveDate::from_ymd_opt(2026, 11, 27).unwrap());
    open_edit(&mut app, "Dishes");
    tab(&mut app, 3); // Title, When, Repeat, Labels
    press(&mut app, KeyCode::Home);
    for _ in 0..11 {
        press(&mut app, KeyCode::Right);
    } // after existing +House
    keys(&mut app, "Chores");
    press(&mut app, KeyCode::Enter);
    let after = file_text(&fx, "Dishes.md");
    let line = |text: &str, key: &str| text.lines().find(|l| l.starts_with(key)).map(str::to_owned);
    for key in ["tags:", "contexts:", "scheduled:", "status:"] {
        assert_eq!(
            line(&before, key),
            line(&after, key),
            "{key} must not change"
        );
    }
    assert_ne!(line(&before, "projects:"), line(&after, "projects:"));
    assert!(after.contains("Chores") && after.contains("House"));
    assert!(after.contains("mystery_key: keep me exactly"));
    // Undo takes back just that write.
    keys(&mut app, "u");
    assert_eq!(
        diff_lines(&before, &file_text(&fx, "Dishes.md")),
        Vec::<String>::new()
    );
}

#[test]
fn removing_the_repeat_sends_null_and_u_undoes_only_the_last_change() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    let before = file_text(&fx, "Stretch daily.md");
    open_edit(&mut app, "Stretch daily");
    tab(&mut app, 4); // Title, When, Repeat, Every, Labels
    keys(&mut app, "fit");
    // Back to Repeat: Shift-Tab twice reaches Every, Repeat.
    press(&mut app, KeyCode::BackTab);
    press(&mut app, KeyCode::BackTab);
    press(&mut app, KeyCode::Left); // Daily -> None
    assert!(render(&app).contains("One-off"), "{}", render(&app));
    press(&mut app, KeyCode::Enter);
    let after = file_text(&fx, "Stretch daily.md");
    assert!(!after.contains("recurrence"), "{after}");
    assert!(after.contains("fit"), "{after}");
    // `u` undoes the repeat change only; the label stays.
    keys(&mut app, "u");
    let undone = file_text(&fx, "Stretch daily.md");
    assert!(
        undone.contains("recurrence: DTSTART:20261101;FREQ=DAILY"),
        "{undone}"
    );
    assert!(undone.contains("fit"), "{undone}");
    assert_ne!(undone, before);
}

#[test]
fn a_custom_rule_is_shown_read_only_and_never_rewritten() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    let before = file_text(&fx, "Custom.md");
    open_edit(&mut app, "Custom");
    let screen = render(&app);
    assert!(screen.contains("(custom rule, unchanged)"), "{screen}");
    assert!(!screen.contains("Daily"), "no repeat choices: {screen}");
    // Another field change must keep the rule line byte for byte.
    tab(&mut app, 2); // Title, When, Labels (Repeat is skipped)
    keys(&mut app, "extra");
    press(&mut app, KeyCode::Enter);
    let after = file_text(&fx, "Custom.md");
    assert!(after.contains("recurrence: DTSTART:20261101;FREQ=DAILY;UNTIL=20271231"));
    assert!(after.contains("extra"));
    assert_eq!(
        diff_lines(&before, &after)
            .iter()
            .filter(|l| l.contains("recurrence"))
            .count(),
        0
    );
    // An untouched custom row saves as "no changes".
    let bytes = fx.all_bytes();
    open_edit(&mut app, "Custom");
    press(&mut app, KeyCode::Enter);
    assert_eq!(fx.all_bytes(), bytes);
}

#[test]
fn rename_conflict_shows_the_engine_error_and_stops() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    open_edit(&mut app, "Dishes");
    for _ in 0..6 {
        press(&mut app, KeyCode::Backspace);
    }
    keys(&mut app, "Write report");
    tab(&mut app, 1);
    press(&mut app, KeyCode::Right); // also changes When: must not be written
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_some(), "dialog stays open");
    let screen = render(&app);
    assert!(
        screen.contains("! ") && screen.contains("Write report"),
        "{screen}"
    );
    assert_eq!(fx.all_bytes(), before, "nothing written after the conflict");

    // A free title renames, then the later fields land on the new file.
    press(&mut app, KeyCode::BackTab);
    for _ in 0..12 {
        press(&mut app, KeyCode::Backspace);
    }
    keys(&mut app, "Wash up");
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none(), "{}", render(&app));
    assert!(!Path::new(&fx.vault).join("Dishes.md").exists());
    let moved = file_text(&fx, "Wash up.md");
    assert!(moved.contains("scheduled: 2026-11-27"), "{moved}");
    assert!(moved.contains("mystery_key: keep me exactly"), "{moved}");
    assert!(status_text(&app).starts_with("Saved \"Wash up\""));
}

#[test]
fn delete_asks_and_only_y_removes_the_file() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    let before = fx.all_bytes();
    open_edit(&mut app, "Dishes");
    ctrl_d(&mut app);
    assert!(
        render(&app).contains("Delete \"Dishes\"? y/n"),
        "{}",
        render(&app)
    );
    keys(&mut app, "n");
    assert!(app.prompt.is_some());
    assert_eq!(fx.all_bytes(), before);
    // The Delete line with Enter asks the same question.
    tab(&mut app, 4); // Title, When, Repeat, Labels, Delete
    press(&mut app, KeyCode::Enter);
    assert!(render(&app).contains("y/n"), "{}", render(&app));
    keys(&mut app, "y");
    assert!(app.prompt.is_none());
    assert!(!Path::new(&fx.vault).join("Dishes.md").exists());
    assert_eq!(status_text(&app), "Deleted \"Dishes\" (not undoable)");
    keys(&mut app, "u");
    assert!(
        status_text(&app).contains("nothing to undo"),
        "{}",
        status_text(&app)
    );
    assert!(!Path::new(&fx.vault).join("Dishes.md").exists());

    // Esc at the question also keeps the file.
    open_edit(&mut app, "Write report");
    ctrl_d(&mut app);
    press(&mut app, KeyCode::Esc);
    assert!(app.prompt.is_some());
    assert!(Path::new(&fx.vault).join("Write report.md").exists());
}

#[test]
fn habit_edit_changes_settings_and_never_touches_entries() {
    let fx = edit_fixture();
    let mut app = habits_app(&fx);
    let before = file_text(&fx, "Cigs.md");
    select_habit(&mut app, "Cigs");
    keys(&mut app, "e");
    let screen = render(&app);
    assert!(screen.contains("Edit habit \"Cigs\""), "{screen}");
    assert!(
        screen.contains("Cigs_") && screen.contains("Goal    4") && screen.contains("Unit    cigs"),
        "{screen}"
    );
    // Goal 4 -> 6, days 7 -> 5.
    tab(&mut app, 2);
    press(&mut app, KeyCode::Backspace);
    keys(&mut app, "6");
    tab(&mut app, 2);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    let after = file_text(&fx, "Cigs.md");
    let entries = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("habit_entries"))
            .map(str::to_owned)
    };
    assert_eq!(entries(&before), entries(&after));
    assert!(after.contains("habit_goal: 6"), "{after}");
    assert!(
        diff_lines(&before, &after)
            .iter()
            .all(|line| !line.contains("habit_entries") && !line.contains("recurrence")),
        "{:?}",
        diff_lines(&before, &after)
    );
    // Rename keeps the entries too, and the habit can then be deleted.
    select_habit(&mut app, "Cigs");
    keys(&mut app, "e");
    keys(&mut app, "s");
    press(&mut app, KeyCode::Enter);
    let renamed = file_text(&fx, "Cigss.md");
    assert_eq!(entries(&renamed), entries(&before));
    assert!(!Path::new(&fx.vault).join("Cigs.md").exists());
    select_habit(&mut app, "Cigss");
    keys(&mut app, "e");
    ctrl_d(&mut app);
    keys(&mut app, "y");
    assert!(!Path::new(&fx.vault).join("Cigss.md").exists());
    assert_eq!(status_text(&app), "Deleted \"Cigss\" (not undoable)");
}

#[test]
fn title_suggestions_list_matches_and_picking_shows_the_reuse_hint() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "a");
    keys(&mut app, "DISH");
    let screen = render(&app);
    assert!(
        screen.contains("Dishes"),
        "case-insensitive contains: {screen}"
    );
    assert!(!screen.contains("exists:"), "{screen}");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let screen = render(&app);
    assert!(screen.contains("Title   Dishes_"), "{screen}");
    assert!(
        screen.contains("exists: will be reused (history kept)"),
        "{screen}"
    );
    assert!(
        app.prompt.is_some(),
        "Enter in the list picks, it does not create"
    );

    // A repeating task and a habit are taken.
    for _ in 0..6 {
        press(&mut app, KeyCode::Backspace);
    }
    keys(&mut app, "stretch d");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(
        render(&app).contains("taken by a repeating task/habit"),
        "{}",
        render(&app)
    );
    for _ in 0..13 {
        press(&mut app, KeyCode::Backspace);
    }
    keys(&mut app, "cig");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(
        render(&app).contains("taken by a repeating task/habit"),
        "{}",
        render(&app)
    );

    // At most six, and no match means no list (Down then moves the field).
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    keys(&mut app, "zzzz");
    press(&mut app, KeyCode::Down);
    assert!(render(&app).contains("▸ When"), "{}", render(&app));
}

#[test]
fn label_autocomplete_inserts_the_word_and_a_space() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "a");
    keys(&mut app, "Plan");
    tab(&mut app, 3); // Title, When, Repeat, Labels
    keys(&mut app, "hom");
    let screen = render(&app);
    assert!(
        screen.contains("home") && screen.contains("(1)"),
        "{screen}"
    );
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let screen = render(&app);
    assert!(screen.contains("Labels  home _"), "{screen}");
    // `@` lists contexts, Tab inserts too.
    keys(&mut app, "@");
    assert!(render(&app).contains("@kitchen"), "{}", render(&app));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Tab);
    assert!(render(&app).contains("home @kitchen _"), "{}", render(&app));
    press(&mut app, KeyCode::Enter);
    let created = file_text(&fx, "Plan.md");
    assert!(
        created.contains("home") && created.contains("kitchen"),
        "{created}"
    );
}

#[test]
fn hash_filters_today_to_one_label_and_esc_clears_it() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "#");
    let screen = render(&app);
    assert!(
        screen.contains("Known labels")
            && screen.contains("+House")
            && screen.contains("@kitchen")
            && screen.contains("home"),
        "{screen}"
    );
    keys(&mut app, "+hou");
    assert!(!render(&app).contains("@kitchen"));
    press(&mut app, KeyCode::Enter);
    assert!(app.prompt.is_none());
    let screen = render(&app);
    assert!(screen.contains("filter: +House  (Esc clears)"), "{screen}");
    assert!(screen.contains("Dishes"), "{screen}");
    assert!(
        !screen.contains("Write report") && !screen.contains("Stretch daily"),
        "{screen}"
    );
    press(&mut app, KeyCode::Esc);
    let screen = render(&app);
    assert!(!screen.contains("filter:"), "{screen}");
    assert!(
        screen.contains("Write report") && screen.contains("Dishes"),
        "{screen}"
    );
}

#[test]
fn title_caret_edits_mid_word_and_renames() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    open_edit(&mut app, "Dishes");
    // Home, then type at the front; Right and Delete work mid-field too.
    press(&mut app, KeyCode::Home);
    keys(&mut app, "Do ");
    press(&mut app, KeyCode::End);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Delete); // drops the final "s"
    press(&mut app, KeyCode::Enter);
    assert!(
        Path::new(&fx.vault).join("Do Dishe.md").exists(),
        "{}",
        status_text(&app)
    );
    assert!(!Path::new(&fx.vault).join("Dishes.md").exists());
}

#[test]
fn context_caret_inserts_mid_text() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    keys(&mut app, "c");
    keys(&mut app, "sick day");
    for _ in 0..3 {
        press(&mut app, KeyCode::Left);
    }
    keys(&mut app, "kid ");
    match &app.prompt {
        Some(crate::prompt::Prompt::Context(ctx)) => assert_eq!(ctx.text, "sick kid day"),
        other => panic!("context prompt not open: {other:?}"),
    }
}

/// The underlined cells on screen, as text runs (one string per screen row).
fn underlined(app: &App) -> Vec<String> {
    use ratatui::style::Modifier;
    let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| {
            row.iter()
                .filter(|cell| cell.modifier.contains(Modifier::UNDERLINED))
                .map(|cell| cell.symbol())
                .collect::<String>()
        })
        .filter(|text| !text.is_empty())
        .collect()
}

#[test]
fn focused_field_label_is_underlined_and_follows_tab() {
    let fx = edit_fixture();
    let mut app = fx.app();
    app.connect();
    open_edit(&mut app, "Dishes");
    assert_eq!(underlined(&app), vec!["Title"]);
    press(&mut app, KeyCode::Tab);
    assert_eq!(underlined(&app), vec!["When"]);
}

#[test]
fn subtasks_start_collapsed_expand_and_complete_independently() {
    let fx = Fixture::new();
    fs::write(Path::new(&fx.vault).join("Child.md"), "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\nparentId: Write report.md\nmystery: keep\n---\nChild notes\n").unwrap();
    let mut app = fx.app();
    app.connect();
    assert!(
        !app.today.items().iter().any(
            |item| matches!(item, Item::Row(index) if app.today.rows()[*index].title == "Child")
        )
    );
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Right);
    assert!(render(&app).contains("Child"));
    select(&mut app, "Child");
    press(&mut app, KeyCode::Char(' '));
    let child = String::from_utf8(fx.read("Child.md")).unwrap();
    assert!(
        child.contains("complete_instances:")
            && child.contains("2026-11-26")
            && child.contains("mystery: keep")
            && child.ends_with("Child notes\n"),
        "{child}"
    );
    assert_eq!(fx.read("Write report.md"), REPORT.as_bytes());
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Left);
    assert!(
        !app.today.items().iter().any(
            |item| matches!(item, Item::Row(index) if app.today.rows()[*index].title == "Child")
        )
    );
}

#[test]
fn float_drawer_keeps_parents_and_moves_a_child_to_yesterday() {
    let fx = Fixture::new();
    fs::write(
        Path::new(&fx.vault).join("Floating child.md"),
        "---\ntags: [task]\nstatus: float\nparentId: Write report.md\nmystery: keep\n---\n",
    )
    .unwrap();
    let mut app = fx.app();
    app.connect();
    press(&mut app, KeyCode::Char('f'));
    assert!(app.today.float_open);
    assert_eq!(app.today.float_items().len(), 1);
    assert_eq!(app.today.selected_row().unwrap().title, "Write report");
    press(&mut app, KeyCode::Right);
    assert_eq!(app.today.float_items().len(), 2);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.today.selected_row().unwrap().title, "Floating child");
    keys(&mut app, "my");
    let bytes = String::from_utf8(fx.read("Floating child.md")).unwrap();
    assert!(
        bytes.contains("status: open")
            && bytes.contains("scheduled: 2026-11-25")
            && bytes.contains("mystery: keep"),
        "{bytes}"
    );
    assert!(app.today.float_items().is_empty());
    press(&mut app, KeyCode::Esc);
    assert!(!app.today.float_open);
}

#[test]
fn add_subtask_and_schedule_yesterday_from_the_ordered_choices() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Char('A'));
    keys(&mut app, "Subtask test");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Left); // Today wraps to Yesterday.
    let screen = render(&app);
    assert!(screen.contains("Yesterday"), "{screen}");
    press(&mut app, KeyCode::Enter);
    let bytes = String::from_utf8(fx.read("Subtask test.md")).unwrap();
    assert!(
        bytes.contains("parentId: Write report.md") && bytes.contains("scheduled: 2026-11-25"),
        "{bytes}"
    );
}

#[test]
fn explicit_picker_year_allows_past_dates() {
    let mut picker = crate::prompt::Picker::at(NaiveDate::from_ymd_opt(2026, 11, 26).unwrap());
    picker.month = 2;
    picker.day = 28;
    assert_eq!(picker.date(), NaiveDate::from_ymd_opt(2026, 2, 28).unwrap());
    picker.focus = crate::prompt::Field::Year;
    picker.bump(false);
    assert_eq!(picker.date(), NaiveDate::from_ymd_opt(2025, 2, 28).unwrap());
}

#[test]
fn imported_cyclic_and_orphan_parent_links_stay_visible() {
    let fx = Fixture::new();
    for (name, parent) in [
        ("Cycle a", "Cycle b.md"),
        ("Cycle b", "Cycle a.md"),
        ("Orphan", "Absent.md"),
    ] {
        fs::write(
            Path::new(&fx.vault).join(format!("{name}.md")),
            format!("---\ntags: [task]\nstatus: float\nparentId: {parent}\n---\n"),
        )
        .unwrap();
    }
    let mut app = fx.app();
    app.connect();
    press(&mut app, KeyCode::Char('f'));
    select(&mut app, "Cycle a");
    press(&mut app, KeyCode::Right);
    let titles: Vec<_> = app
        .today
        .float_items()
        .into_iter()
        .filter_map(|item| match item {
            Item::Row(index) => Some(app.today.rows()[index].title.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        titles.contains(&"Cycle a") && titles.contains(&"Cycle b") && titles.contains(&"Orphan"),
        "{titles:?}"
    );
}

#[test]
fn plus_in_title_chooses_a_multiword_parent_without_entering_title_text() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    new_task(&mut app, "Small child ");
    keys(&mut app, "+errand late"); // terms can be in either order
    assert!(render(&app).contains("Choose parent task"));
    press(&mut app, KeyCode::Enter);
    assert!(!Path::new(&fx.vault).join("Small child.md").exists());
    press(&mut app, KeyCode::Enter);
    let raw = file_text(&fx, "Small child.md");
    assert!(raw.contains("parentId: Late errand.md"), "{raw}");
    assert!(
        !Path::new(&fx.vault)
            .join("Small child +errand late.md")
            .exists()
    );
}

#[test]
fn plus_on_row_reparents_only_on_save_and_can_clear_parent() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    let before = fx.read("Write report.md");
    keys(&mut app, "+late errand");
    press(&mut app, KeyCode::Enter); // choose
    assert_eq!(fx.read("Write report.md"), before);
    press(&mut app, KeyCode::Enter); // save
    let raw = file_text(&fx, "Write report.md");
    assert!(
        raw.contains("parentId: Late errand.md") && raw.ends_with("Body text\n"),
        "{raw}"
    );
    let parent = app
        .today
        .rows()
        .iter()
        .find(|row| row.title == "Late errand")
        .unwrap()
        .id
        .clone();
    app.today.open_task_tree(&parent);
    select(&mut app, "Write report");
    keys(&mut app, "+");
    press(&mut app, KeyCode::Up); // first candidate -> No parent
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert!(!file_text(&fx, "Write report.md").contains("parentId:"));
}

#[test]
fn parent_picker_cancel_preserves_form_task_and_usage_cache() {
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    let before = fx.all_bytes();
    keys(&mut app, "+late errand");
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Enter); // unchanged form
    assert_eq!(fx.all_bytes(), before);
    assert!(!fx.cache.exists());
    select(&mut app, "Write report");
    keys(&mut app, "+late errand");
    press(&mut app, KeyCode::Enter); // selected in form only
    press(&mut app, KeyCode::Esc); // whole edit cancelled
    assert_eq!(fx.all_bytes(), before);
    assert!(!fx.cache.exists());
}

#[test]
fn parent_picker_excludes_self_descendants_and_habits() {
    let fx = Fixture::new();
    fs::write(
        Path::new(&fx.vault).join("Child.md"),
        "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\nparentId: Write report.md\n---\n",
    )
    .unwrap();
    fs::write(
        Path::new(&fx.vault).join("Grandchild.md"),
        "---\ntags: [task]\nstatus: float\nparentId: Child.md\n---\n",
    )
    .unwrap();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Write report");
    keys(&mut app, "+");
    let screen = render(&app);
    let picker = match app.prompt.as_ref().unwrap() {
        crate::prompt::Prompt::NewTask(form) => form.parent_picker.as_ref().unwrap(),
        _ => unreachable!(),
    };
    let body: String = picker.lines().iter().map(|line| line.to_string()).collect();
    assert!(
        !body.contains("Write report")
            && !body.contains("Child")
            && !body.contains("Grandchild")
            && !body.contains("Drink Water"),
        "{screen}"
    );
}

#[test]
fn saved_parent_choices_rank_first_and_survive_reopen() {
    let fx = Fixture::new();
    fs::write(Path::new(&fx.vault).join("Z active.md"), "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-26\ntimeEntries: [{date: 2026-11-26, minutes: 25}]\n---\n").unwrap();
    let mut app = fx.app();
    app.connect();
    new_task(&mut app, "First ");
    keys(&mut app, "+");
    let picker = match app.prompt.as_ref().unwrap() {
        crate::prompt::Prompt::NewTask(form) => form.parent_picker.as_ref().unwrap(),
        _ => unreachable!(),
    };
    assert_eq!(
        picker.selected().as_deref(),
        Some("Z active.md"),
        "activity seeds the initial order"
    );
    keys(&mut app, "write report");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    let mut reopened = fx.app();
    reopened.connect();
    new_task(&mut reopened, "Second ");
    keys(&mut reopened, "+");
    let picker = match reopened.prompt.as_ref().unwrap() {
        crate::prompt::Prompt::NewTask(form) => form.parent_picker.as_ref().unwrap(),
        _ => unreachable!(),
    };
    assert_eq!(picker.selected().as_deref(), Some("Write report.md"));
}

#[test]
fn literal_plus_inside_a_word_and_habit_increment_keep_their_meaning() {
    let fx = habit_fixture();
    let mut app = fx.app();
    app.connect();
    new_task(&mut app, "Learn C++");
    press(&mut app, KeyCode::Enter);
    assert!(Path::new(&fx.vault).join("Learn C++.md").exists());
    app.view = crate::app::View::Habits;
    select_habit(&mut app, "Cigs");
    keys(&mut app, "+");
    assert!(app.prompt.is_none());
    assert!(file_text(&fx, "Cigs.md").contains("habit_entries"));
}

#[test]
fn current_child_keeps_future_parent_context_without_future_siblings() {
    let fx = Fixture::new();
    for (name, date, parent) in [
        ("Future parent", "2026-12-01", None),
        ("Current child", "2026-11-26", Some("Future parent.md")),
        ("Future sibling", "2026-12-01", Some("Future parent.md")),
    ] {
        fs::write(
            Path::new(&fx.vault).join(format!("{name}.md")),
            format!(
                "---\ntags: [task]\nstatus: open\nscheduled: {date}\n{}---\n",
                parent.map_or(String::new(), |parent| format!("parentId: {parent}\n"))
            ),
        )
        .unwrap();
    }
    let mut app = fx.app();
    app.connect();
    assert!(!app.today.is_expanded(crate::engine::Group::Upcoming));
    select(&mut app, "Future parent");
    press(&mut app, KeyCode::Right);
    assert!(render(&app).contains("Current child"));
    assert!(!render(&app).contains("Future sibling"));
    select(&mut app, "Current child");
    press(&mut app, KeyCode::Left);
    assert_eq!(app.today.selected_row().unwrap().title, "Future parent");
    press(&mut app, KeyCode::Left); // Collapse the contextual parent.
    press(&mut app, KeyCode::Left); // Fold its visible Now section, not Upcoming.
    assert_eq!(
        app.today.items()[app.today.cursor],
        Item::Header(crate::engine::Group::Now)
    );
    assert!(!app.today.is_expanded(crate::engine::Group::Now));
}

#[test]
fn float_tree_contains_only_floats_and_their_ancestor_context() {
    let fx = Fixture::new();
    for (name, parent, floating) in [
        ("Float child", "Write report.md", true),
        ("Dated sibling", "Write report.md", false),
        ("Dated descendant", "Float child.md", false),
    ] {
        fs::write(
            Path::new(&fx.vault).join(format!("{name}.md")),
            format!(
                "---\ntags: [task]\nstatus: {}\nscheduled: 2026-11-26\nparentId: {parent}\n---\n",
                if floating { "float" } else { "open" }
            ),
        )
        .unwrap();
    }
    let mut app = fx.app();
    app.connect();
    press(&mut app, KeyCode::Char('f'));
    select(&mut app, "Write report");
    press(&mut app, KeyCode::Right);
    select(&mut app, "Float child");
    press(&mut app, KeyCode::Right);
    let titles: Vec<_> = app
        .today
        .float_items()
        .iter()
        .filter_map(|item| match item {
            Item::Row(index) => Some(app.today.rows()[*index].title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["Write report", "Float child"]);
}

#[test]
fn recurring_hierarchy_matches_occurrences_and_keeps_unmatched_children() {
    use crate::engine::{DaySnapshot, Group};
    let fx = Fixture::new();
    let mut app = fx.app();
    app.connect();
    let template = app.today.rows()[0].clone();
    let row = |id: &str, parent: Option<&str>, date: &str, group| {
        let mut row = template.clone();
        row.id = id.into();
        row.title = id.into();
        row.parent_id = parent.map(str::to_owned);
        row.instance_date = Some(date.into());
        row.group = group;
        row
    };
    app.today.set_snapshot(DaySnapshot {
        rows: vec![
            row("Parent", None, "2026-11-26", Group::Now),
            row("Child", Some("Parent"), "2026-11-26", Group::Now),
            row("Parent", None, "2026-11-25", Group::Past),
            row("Child", Some("Parent"), "2026-11-25", Group::Past),
            row("Child", Some("Parent"), "2026-11-24", Group::Past),
        ],
        ..DaySnapshot::default()
    });
    let roots: Vec<_> = app
        .today
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Row(index) => Some(*index),
            _ => None,
        })
        .collect();
    assert_eq!(roots, [0, 0, 2]);
    // Expand every parent context separately; sharing a document does not
    // share disclosure state across occurrences or sections.
    app.today.cursor = 1;
    press(&mut app, KeyCode::Right);
    assert_eq!(
        app.today
            .items()
            .iter()
            .filter(|item| **item == Item::Row(1))
            .count(),
        1
    );
    assert!(!app.today.items().contains(&Item::Row(3)));
    let at = app
        .today
        .items()
        .iter()
        .enumerate()
        .rfind(|(_, item)| **item == Item::Row(0))
        .unwrap()
        .0;
    app.today.cursor = at;
    press(&mut app, KeyCode::Right);
    let at = app
        .today
        .items()
        .iter()
        .position(|item| *item == Item::Row(2))
        .unwrap();
    app.today.cursor = at;
    press(&mut app, KeyCode::Right);
    for child in [1, 3, 4] {
        assert_eq!(
            app.today
                .items()
                .iter()
                .filter(|item| **item == Item::Row(child))
                .count(),
            1
        );
    }
    let at = app
        .today
        .items()
        .iter()
        .enumerate()
        .rfind(|(_, item)| **item == Item::Row(0))
        .unwrap()
        .0;
    app.today.cursor = at;
    app.today
        .set_snapshot(app.today.snapshot().unwrap().clone());
    assert_eq!(
        app.today.cursor, at,
        "refresh preserves the contextual ancestor's visible section"
    );
    let items = app.today.items();
    assert!(
        items.iter().position(|item| *item == Item::Row(4)).unwrap()
            < items.iter().position(|item| *item == Item::Row(2)).unwrap()
    );
}

#[test]
fn subtask_creation_inherits_parent_effective_day_projects_and_contexts() {
    let fx = Fixture::new();
    fs::write(Path::new(&fx.vault).join("Late errand.md"), "---\ntags: [task, personal]\nstatus: open\nscheduled: 2026-11-24\nprojects: [Home repairs]\ncontexts: [at desk]\n---\n").unwrap();
    let mut app = fx.app();
    app.connect();
    select(&mut app, "Late errand");
    press(&mut app, KeyCode::Char('A'));
    keys(&mut app, "Inherited child");
    press(&mut app, KeyCode::Enter);
    let raw = file_text(&fx, "Inherited child.md");
    assert!(
        raw.contains("scheduled: 2026-11-24") && raw.contains("parentId: Late errand.md"),
        "{raw}"
    );
    assert!(
        raw.contains("Home repairs") && raw.contains("at desk") && !raw.contains("personal"),
        "{raw}"
    );
    let child = app
        .today
        .rows()
        .iter()
        .find(|row| row.title == "Inherited child")
        .unwrap();
    assert_eq!(child.projects, ["Home repairs"]);
    assert_eq!(child.contexts, ["at desk"]);
    assert_eq!(child.tags, ["task"]);
}

#[test]
fn cycle_root_ignores_lexically_earlier_descendants() {
    let fx = Fixture::new();
    for (name, parent) in [
        ("Cycle b", "Cycle c.md"),
        ("Cycle c", "Cycle b.md"),
        ("A descendant", "Cycle c.md"),
    ] {
        fs::write(
            Path::new(&fx.vault).join(format!("{name}.md")),
            format!("---\ntags: [task]\nstatus: float\nparentId: {parent}\n---\n"),
        )
        .unwrap();
    }
    let mut app = fx.app();
    app.connect();
    press(&mut app, KeyCode::Char('f'));
    assert_eq!(app.today.float_items().len(), 1);
    select(&mut app, "Cycle b");
    press(&mut app, KeyCode::Right);
    select(&mut app, "Cycle c");
    press(&mut app, KeyCode::Right);
    select(&mut app, "A descendant");
    press(&mut app, KeyCode::Left);
    assert_eq!(app.today.selected_row().unwrap().title, "Cycle c");
}
