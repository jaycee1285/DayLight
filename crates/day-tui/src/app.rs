//! App state and the event loop. Views live in their own modules and are
//! selected by `View` (Today, Habits; `Tab` switches).
use crate::engine::{Client, Clock, DaySnapshot, WriteReceipt, first_paint_load};
use crate::habits::{self, HabitsState};
use crate::prompt::{self, Prompt};
use crate::today::{self, TodayState};
use chrono::NaiveDate;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use ratatui::{DefaultTerminal, Frame};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Today,
    Habits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Error,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub text: String,
    pub kind: StatusKind,
}

/// External-change debounce (Syncthing writes arrive in bursts).
pub const RELOAD_DEBOUNCE: Duration = Duration::from_millis(300);
/// The first-paint cache is saved this long after the last change.
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(800);

pub struct App {
    pub vault: String,
    pub cache_dir: PathBuf,
    pub clock: Clock,
    pub client: Option<Client>,
    pub view: View,
    pub today: TodayState,
    pub habits: HabitsState,
    /// An open modal prompt (log stepper, habit number) owns every key.
    pub prompt: Option<Prompt>,
    /// The help popup, when open: its scroll offset.
    pub help: Option<u16>,
    pub status: Option<Status>,
    /// The viewed day's entry from `<vault>/../context.md` (empty: show nothing).
    pub context: String,
    /// The last successful write: what `u` undoes, and its label.
    pub last_write: Option<(WriteReceipt, String)>,
    /// False until the engine has produced a snapshot (screen shows the cache).
    pub loaded: bool,
    pub should_quit: bool,
    reload_at: Option<Instant>,
    save_at: Option<Instant>,
    watch_rx: Option<Receiver<()>>,
    _watcher: Option<RecommendedWatcher>,
}

impl App {
    pub fn new(vault: String, cache_dir: PathBuf, clock: Clock) -> App {
        let today = TodayState::new(clock.today());
        App {
            vault,
            cache_dir,
            clock,
            client: None,
            view: View::Today,
            today,
            habits: HabitsState::new(),
            prompt: None,
            help: None,
            status: None,
            context: String::new(),
            last_write: None,
            loaded: false,
            should_quit: false,
            reload_at: None,
            save_at: None,
            watch_rx: None,
            _watcher: None,
        }
    }

    pub fn info(&mut self, text: &str) {
        self.status = Some(Status {
            text: text.to_owned(),
            kind: StatusKind::Info,
        });
    }

    pub fn error(&mut self, text: &str) {
        self.status = Some(Status {
            text: text.to_owned(),
            kind: StatusKind::Error,
        });
    }

    pub fn issue_count(&self) -> usize {
        self.today.snapshot().map_or(0, |s| s.issues.len())
    }

    /// Step 1: paint the saved cache before the vault is touched.
    pub fn first_paint(&mut self) {
        if let Some(snapshot) = first_paint_load(&self.vault, &self.cache_dir, &self.clock)
            && self.today.day == self.clock.today()
        {
            self.install(snapshot);
        }
    }

    /// Hand one snapshot to both views and refresh the context line.
    fn install(&mut self, snapshot: DaySnapshot) {
        self.habits.set(&snapshot);
        self.today.set_snapshot(snapshot);
        self.load_context();
    }

    /// `<vault>/../context.md`, the viewed day's entry. Read-only; a missing file
    /// or an empty entry shows nothing.
    pub fn load_context(&mut self) {
        let path = Path::new(&self.vault)
            .parent()
            .map(|dir| dir.join("context.md"));
        self.context = path
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|raw| daylight_core::context::read_entry(&raw, self.today.day, self.clock.today()))
            .unwrap_or_default();
    }

    /// `<vault>/..`, where `context.md` lives.
    fn data_dir(&self) -> Option<PathBuf> {
        Path::new(&self.vault).parent().map(Path::to_path_buf)
    }

    /// Save one day's context entry (empty removes it). Not undoable with `u`.
    pub fn save_context(&mut self, day: NaiveDate, entry: &str) {
        let Some(dir) = self.data_dir() else {
            self.error("no data directory for context.md");
            return;
        };
        let today = self.clock.today();
        match crate::context::save(&dir.to_string_lossy(), day, today, entry) {
            Ok(()) => {
                self.load_context();
                self.info(&format!(
                    "Saved context for {}",
                    crate::dates::day_name(day, today)
                ));
            }
            Err(message) => self.error(&message),
        }
    }

    /// The day the engine reports habits for (`habit_day` in the snapshot).
    pub fn habit_day(&self) -> NaiveDate {
        self.habits.day(self.clock.today())
    }

    /// Step 2: open the engine, read the vault once, show the real snapshot,
    /// start watching. Failures land in the status line; the app keeps running.
    pub fn connect(&mut self) {
        match Client::open(&self.vault, self.cache_dir.clone(), self.clock.clone()) {
            Ok(client) => self.client = Some(client),
            Err(message) => {
                self.error(&message);
                return;
            }
        }
        self.refresh_and_snapshot();
        self.start_watcher();
    }

    fn start_watcher(&mut self) {
        let (tx, rx) = mpsc::channel();
        let handler = move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            let relevant = event.paths.iter().any(|path| {
                path.extension().is_some_and(|ext| ext == "md")
                    && !path
                        .components()
                        .any(|part| part.as_os_str() == ".daylight-recovery")
            });
            if relevant {
                let _ = tx.send(());
            }
        };
        match notify::recommended_watcher(handler) {
            Ok(mut watcher) => {
                match watcher.watch(Path::new(&self.vault), RecursiveMode::NonRecursive) {
                    Ok(()) => {
                        self._watcher = Some(watcher);
                        self.watch_rx = Some(rx);
                    }
                    Err(error) => self.error(&format!("file watch failed: {error}")),
                }
            }
            Err(error) => self.error(&format!("file watch failed: {error}")),
        }
    }

    /// `refresh` then `snapshot` for the viewed day (the `R` key and the
    /// debounced watcher path). Schedules a cache save on success.
    pub fn refresh_and_snapshot(&mut self) {
        let Some(client) = &self.client else {
            self.error("vault not open");
            return;
        };
        let (day, habit_day, range) = (self.today.day, self.habit_day(), self.habits.range);
        let result = client
            .refresh()
            .and_then(|()| client.snapshot(day, habit_day, range));
        self.apply_snapshot(result);
    }

    /// `snapshot` only: after our own writes the engine already holds the bytes.
    pub fn resnapshot(&mut self) {
        let Some(client) = &self.client else { return };
        let result = client.snapshot(self.today.day, self.habit_day(), self.habits.range);
        self.apply_snapshot(result);
    }

    fn apply_snapshot(&mut self, result: Result<DaySnapshot, String>) {
        match result {
            Ok(snapshot) => {
                self.install(snapshot);
                self.loaded = true;
                self.save_at = Some(Instant::now() + SAVE_DEBOUNCE);
            }
            Err(message) => self.error(&message),
        }
    }

    pub fn show_day(&mut self, day: NaiveDate) {
        self.today.day = day;
        self.today.collapse_tasks();
        self.today.cursor = 0;
        if self.client.is_some() {
            self.resnapshot();
        } else {
            self.today.clear_snapshot();
            self.load_context();
        }
    }

    /// A watcher event (or a test) says the vault changed under us.
    pub fn request_reload(&mut self, now: Instant) {
        if self.reload_at.is_none() {
            self.reload_at = Some(now + RELOAD_DEBOUNCE);
        }
    }

    /// Run one engine write, then re-snapshot. Errors are shown, never dropped.
    pub fn write(&mut self, id: &str, command: Value, label: &str) {
        let _ = self.write_result(id, command, label);
    }

    /// `write` that also hands the error back, for dialogs that keep it inline.
    pub fn write_result(&mut self, id: &str, command: Value, label: &str) -> Result<(), String> {
        let Some(client) = &self.client else {
            let message = "still loading: writes are disabled until the vault is read".to_owned();
            self.error(&message);
            return Err(message);
        };
        match client.apply(id, command) {
            Ok(receipt) => {
                self.last_write = Some((receipt, label.to_owned()));
                self.resnapshot();
                self.info(&format!("✓ {label} — u to undo"));
                Ok(())
            }
            Err(message) => {
                self.error(&message);
                Err(message)
            }
        }
    }

    /// Protocol `rename`. The file gets a new id, so the old undo receipt is
    /// dropped (a rename is not undoable). Returns the new id.
    pub fn rename_document(&mut self, id: &str, title: &str) -> Result<String, String> {
        let Some(client) = &self.client else {
            let message = "still loading: writes are disabled until the vault is read".to_owned();
            self.error(&message);
            return Err(message);
        };
        match client.rename(id, title) {
            Ok(new_id) => {
                self.last_write = None;
                self.resnapshot();
                Ok(new_id)
            }
            Err(message) => {
                self.error(&message);
                Err(message)
            }
        }
    }

    /// Protocol `delete`: the file is removed outright (Syncthing keeps its
    /// versions). Not undoable.
    pub fn delete_document(&mut self, id: &str, title: &str) -> Result<(), String> {
        let Some(client) = &self.client else {
            let message = "still loading: writes are disabled until the vault is read".to_owned();
            self.error(&message);
            return Err(message);
        };
        match client.delete(id) {
            Ok(()) => {
                self.last_write = None;
                self.resnapshot();
                self.info(&format!("Deleted \"{title}\" (not undoable)"));
                Ok(())
            }
            Err(message) => {
                self.error(&message);
                Err(message)
            }
        }
    }

    /// Known titles and labels for suggestions, from the current snapshot.
    pub fn catalog(&self) -> crate::suggest::Catalog {
        crate::suggest::Catalog::build(self.today.rows(), &self.habits.rows)
    }

    /// `add_task` / `add_habit` through the engine. Success sets the undo
    /// receipt and the status; an error is returned (and shown) so the dialog
    /// can keep it inline.
    pub fn add(&mut self, op: &str, fields: Value, title: &str, habit: bool) -> Result<(), String> {
        let Some(client) = &self.client else {
            let message = "still loading: writes are disabled until the vault is read".to_owned();
            self.error(&message);
            return Err(message);
        };
        match client.add(op, fields) {
            Ok(capture) => {
                let label = if capture.reused {
                    format!("Reused \"{title}\" (history kept)")
                } else if habit {
                    format!("Added habit \"{title}\"")
                } else {
                    format!("Added \"{title}\"")
                };
                self.last_write = Some((capture.receipt, label.clone()));
                self.resnapshot();
                self.info(&format!("{label} — u to undo"));
                Ok(())
            }
            Err(message) => {
                self.error(&message);
                Err(message)
            }
        }
    }

    pub fn undo(&mut self) {
        let Some((receipt, label)) = self.last_write.clone() else {
            self.info("nothing to undo");
            return;
        };
        let Some(client) = &self.client else {
            self.error("still loading: writes are disabled until the vault is read");
            return;
        };
        match client.undo(&receipt) {
            Ok(_) => {
                self.last_write = None;
                self.resnapshot();
                self.info(&format!("Undid: {label}"));
            }
            Err(message) => self.error(&message),
        }
    }

    /// Route one key; true when something claimed it (the key table test relies
    /// on this).
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if self.prompt.is_some() {
            return prompt::handle_key(self, key);
        }
        if let Some(scroll) = self.help {
            let page = 10;
            match key.code {
                KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('?' | 'h' | 'q') => self.help = None,
                KeyCode::Char('j') | KeyCode::Down => self.help = Some(scroll.saturating_add(1)),
                KeyCode::Char('k') | KeyCode::Up => self.help = Some(scroll.saturating_sub(1)),
                KeyCode::PageDown => self.help = Some(scroll.saturating_add(page)),
                KeyCode::PageUp => self.help = Some(scroll.saturating_sub(page)),
                KeyCode::Char('g') | KeyCode::Home => self.help = Some(0),
                KeyCode::Char('G') | KeyCode::End => self.help = Some(u16::MAX),
                _ => return false,
            }
            return true;
        }
        let handled = if self.today.float_open {
            today::handle_key(self, key)
        } else {
            match self.view {
                View::Today => today::handle_key(self, key),
                View::Habits => habits::handle_key(self, key),
            }
        };
        if handled {
            return true;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Tab => {
                if self.today.float_open {
                    self.today.toggle_floats();
                }
                self.today.collapse_tasks();
                self.view = match self.view {
                    View::Today => View::Habits,
                    View::Habits => View::Today,
                };
            }
            KeyCode::Char('c') if ctrl => self.should_quit = true,
            KeyCode::Char('q') => self.should_quit = true,
            // `h` too (John, 2026-11-29: easier while learning the keys). Inside
            // the log dialog `h` stays −5 minutes, because dialogs see keys first.
            KeyCode::F(1) | KeyCode::Char('?' | 'h') => self.help = Some(0),
            KeyCode::Char('R') => {
                self.refresh_and_snapshot();
                if self.loaded {
                    self.info("reloaded");
                }
            }
            KeyCode::Char('u') => self.undo(),
            KeyCode::Char('f' | 'F') => self.today.toggle_floats(),
            _ => return false,
        }
        true
    }

    /// Timers: debounced reload from the watcher, debounced cache save.
    pub fn tick(&mut self, now: Instant) {
        if let Some(rx) = &self.watch_rx {
            let mut changed = false;
            while rx.try_recv().is_ok() {
                changed = true;
            }
            if changed {
                self.request_reload(now);
            }
        }
        if self.reload_at.is_some_and(|due| due <= now) {
            self.reload_at = None;
            self.refresh_and_snapshot();
        }
        if self.save_at.is_some_and(|due| due <= now) {
            self.save_at = None;
            self.save_first_paint();
        }
    }

    /// Persist the first-paint cache now; failures are reported, not fatal.
    pub fn save_first_paint(&mut self) {
        if let Some(client) = &self.client
            && let Err(message) = client.first_paint_save()
        {
            self.error(&format!("first paint cache: {message}"));
        }
    }

    pub fn draw(&self, frame: &mut Frame) {
        crate::ui::draw(frame, self);
    }

    pub fn run(&mut self, terminal: &mut DefaultTerminal) -> std::io::Result<()> {
        terminal.draw(|frame| self.draw(frame))?;
        self.connect();
        while !self.should_quit {
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(Duration::from_millis(100))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                self.handle_key(key);
            }
            self.tick(Instant::now());
        }
        if self.save_at.take().is_some() {
            self.save_first_paint();
        }
        Ok(())
    }
}
