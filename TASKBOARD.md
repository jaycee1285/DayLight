# day-tui TASKBOARD

Terminal client for the DayLight vault. Parts A and B done 2026-11-28; committed on `day-tui-v1` (not pushed).

## Caret editing and nix package (2026-12-01)

- Text fields (task Title/Labels, habit Title/Unit, context `c`) have a movable caret: ←/→, Home/End, Backspace, Delete, typing inserts at the caret. `src/field.rs`; the char under the caret is highlighted, `_` marks the end. Caret resets to the end on any focus change or suggestion pick. 7 new tests (70 total).
- `nix build path:/home/john/repos/daylight-tui` builds `result/bin/day-tui` (tests run in the build). The flake input `daylight` is `git+file:///home/john/repos/DayLight` (committed files only, HEAD), copied next to this repo so the `../DayLight/crates` path dependencies resolve. After new crate commits: `nix flake update daylight`. Pattern from `~/repos/config/tauri.nix` (`rustPlatform.buildRustPackage` + `cargoLock.lockFile`).
- John, 2026-12-01: "Smoke clears." Then added: the focused field label is underlined (task and habit forms; the log dialog underlines Minutes and Day), 71 tests. Word-jump (Ctrl+←/→) is nice-to-have, not required.
- John declined (2026-12-01): notes on logged time; due/time/priority fields ("set for" covers due). Planner not needed for now.

## Edit, delete, suggestions (2026-12-01)
- Tests: 61 pass (50 old + 11 new: rule parser round trip + custom rules, prefill and untouched save, only-changed-field with unknown YAML key kept, repeat removal sends null + `u`, custom rule unchanged, rename conflict then rename + edit on the new id, delete y/n/Esc, habit edit keeps `habit_entries`, title suggestions + reuse hint, label autocomplete, `#` filter + Esc). Clippy `-D warnings`, fmt, release clean.
- `e` on Today / Habits opens the same form as add (`src/create.rs`: `TaskForm::from_row`, `HabitForm::from_row`), titled `Edit "X"`. Enter sends only differences, in order: `rename` (id changes; later calls use the new id; title conflict shown inline, nothing else sent), `apply edit` (`scheduled`/`floating` only if When changed; `tags`/`projects`/`contexts` each only if that list changed, role tag never sent), `apply set_recurrence` (rule or null, `day` = today, only if Repeat changed). Habits: `rename`, then one `apply edit_habit` (`habit_kind`, `goal`, `unit`, `target_days_per_week`). Nothing changed = `No changes, nothing written`.
- Repeat parsing: `parse_rrule` reads the `build_rrule` dialect and then rebuilds; if the rebuilt string differs from the stored one (UNTIL, ordinals, INTERVAL=1, other order) the rule is `custom`: Repeat shows `(custom rule, unchanged)`, is skipped by Tab, and no `set_recurrence` is ever sent. An edit form keeps the rule's own DTSTART until When is changed (so an untouched save rebuilds the same string).
- Delete: `Ctrl+D` or the `Delete task` / `Delete habit` line + Enter asks `Delete "X"? y/n`; `y` sends `delete` (status `Deleted "X" (not undoable)`), `n`/Esc keeps it. `u` after a delete or rename says nothing to undo (`last_write` cleared); after a save `u` undoes only the last `apply` (the last field change).
- Suggestions: `src/suggest.rs` `Catalog` is built from `today.rows()` + habit rows (no protocol op). Title: up to 6 case-insensitive matches, alphabetical (no activity date in the rows), Down enters the list, Enter picks; hint `exists: will be reused (history kept)` / `taken by a repeating task/habit` when the title equals an existing one (edit form: `taken: another task already has this title (rename is refused)`). Labels: word under the cursor `+`/`@`/bare/empty lists projects/contexts/tags/all with counts; Down enters, Enter or Tab inserts word + space. `#` on Today opens `Known labels` (type to filter, `+x`/`@x` restricts kind); Enter sets `TodayState.filter`, Today shows `filter: +House  (Esc clears)`, group counts follow the filter.
- Deferred: recency ordering of suggestions (rows carry no last-activity date); the repeat is dropped when When is cycled through Someday (as in add); suggestions only know rows in the viewed day's snapshot; not run against the live vault.

## Add task / add habit (2026-12-01)
- Tests: 50 pass (38 before, plus 3 RRULE-builder tests that run every string through `Rule::parse`, and 9 dialog tests: weekly file, Someday float, pick-date + viewed-day default, reuse + undo bytes, habit/recurring title clash, Esc/empty title, undo deletes / keeps an edited file, target habit, check habit hides goal/unit + missing goal blocks Enter). Clippy `-D warnings`, fmt, release clean.
- `src/create.rs`: `build_rrule` (the one place a rule string is made), `TaskForm`/`HabitForm`, key handling, drawing. `a` on Today = `New task`; `a` on Habits = `New habit`. Requests go through `App::add` -> `Client::add` (`add_task` / `add_habit`); the engine parses labels, validates the rule, decides Created/Reused.
- New task keys: Tab/Shift-Tab/Up/Down move fields; Title/Labels type + Backspace; When Left/Right (Today, Tomorrow, Pick date opens the picker from `prompt.rs`, Someday); Repeat Left/Right (None..Yearly; refused for Someday, said in the dialog); Every Up/Down or Left/Right 1-99; weekly days `m t w h f s u` or `1-7` (space toggles under the cursor, Left/Right move it; default = start weekday); Enter creates, Esc cancels (in the picker Esc goes back). Monthly = BYMONTHDAY of the start date. Live preview line under the fields.
- New habit keys: Title; Type Left/Right (Check/Target/Limit, one-line explanation); Goal digits and `.`; Unit text (Goal/Unit hidden for Check); Days Up/Down or Left/Right 1-7; Enter creates (missing goal = inline error, nothing written), Esc cancels. A refused request keeps the dialog open with the engine error inline and in the status line.
- Undo: `WriteReceipt.created`. A created file is undone with the protocol `delete`; `Client::delete_created` first refreshes and compares the document revision with the creation receipt, so a file edited since is kept with an error. The protocol `delete` alone retries on newer bytes (refresh + retry), so it would not have refused. A reused one-off uses normal `undo`.
- Status: `Added "X" — u to undo`, `Reused "X" (history kept) — u to undo`, `Added habit "X" — u to undo`; undo says `Undid: <label>`.
- Deferred then; edit dialogs and caret editing since done. Due/time/priority declined by John 2026-12-01.

## Move, fold, context, inline time (2026-11-29, John: MS-DOS habits; arrows/Enter/Esc/letters, no Vim modes)
- Tests: 38 pass (31 before; the old `r` test became the `m` test, plus picker, Esc, fold, F1/h/?, context save, context create, stale re-apply). Clippy `-D warnings`, fmt, release clean.
- Today row: `Title 30m` inline (accent color, no parentheses, nothing at 0); the old right-aligned badge is gone.
- `m` Move dialog (`src/prompt.rs`, `Prompt::Move`): `t Today`, `m Tomorrow`, `d Pick a date…`, each with its real date; Up/Down + Enter also choose; Esc cancels. `d` opens the Month/Day picker: Left/Right/Tab switch field, Up/Down change (wrap), digits type (`11` then `30`; month jumps to Day after two digits or a first digit that cannot grow), preview `→ Mon Nov 30, 2026`; year = this year unless the month/day is already past, then next; day clamped to the month; Enter moves, Esc back to options. Same `move` command and status/undo as the old `r` flow (`today::move_task`). `r` + `t/T/3/7` and `pending_move` removed.
- Fold: Left on a row folds its group and selects the header; Left on a header folds; Right on a folded header opens it, on an open header steps into the first row; Enter still toggles; Up/Down cross headers and rows. Dialogs take keys first, so Left/Right keep their dialog meaning.
- `c` Context dialog (`Prompt::Context`, `src/context.rs`): single-line field pre-filled from `<vault>/../context.md`; Enter saves, empty removes the day's entry, Esc cancels. Save = `FilesystemStorage::open(vault parent)`, `set_entry`, `commit_text` (expected `None` when the file is absent), one re-apply on `StaleSource` (`context::save_with` has a test hook between read and commit). Not undoable with `u` (said in help). `c` is still "complete" in the log dialog.
- `F1` opens help too (with `h`, `?`).
- Keys now. Global: `F1 h ?` help, `Tab` view, `u` undo, `R` reload, `q`/ctrl-c quit. Today: Up/Down (`j/k`), `g/G` PgUp/PgDn, Left/Right fold, `space` done, `enter` fold, `m` move, `c` context, `l`/`L` log, `[ ] t` day. Move dialog: `t m d`, Up/Down+Enter, Esc. Picker: Left/Right/Tab, Up/Down, digits, Enter, Esc. Context: type, Backspace, Enter, Esc. Habits and log dialog unchanged. The single source is `src/keys.rs` `KEYS` (new sections Move dialog, Date picker, Context dialog).

## Dialogs and help (2026-11-29, John: the hint-line prompts were confusing for a non-TUI user)
- `src/prompt.rs`: the log-time stepper and habit number prompt are now centered bordered modals (`Clear` + `Block`, list dimmed behind), each with labelled lines and the keys written beside them; Enter label becomes `Log & complete` when complete is on. Esc closes, nothing is written until Enter. Hint line while open: `enter confirm  esc cancel`.
- `space` on Today stays instant (no confirm). Every write (complete, reopen, move, log, habit) now sets `✓ <label> — u to undo` (in `App::write`; labels quote the title).
- `?` toggles a scrollable help popup (`ui::render_help`). It is generated from the one key table, `src/keys.rs` (`KEYS`: keys, description, section, probe codes). Handlers are not table-driven; test `every_key_in_the_table_is_handled` presses each entry's probe codes in context and requires `App::handle_key` (now returns bool) to claim them. Adding a binding: add the handler arm AND a `KEYS` row.
- Tests: 29 pass (22 earlier + 7 new: log dialog, `L`, Esc writes nothing, number dialog, undo status, help, key table). Updated only `starts_with("Completed"/"Reopened")` and the stepper text asserts.


## Part B (done)
- Added: `src/habits.rs` (Habits view + keys), `src/prompt.rs` (log stepper, habit number prompt, hint-line modal), `View::Habits`, `engine::{Range, HabitKind, HabitRow}` and `Row.due`, `Client::snapshot(day, habit_day, range)`, context line, final `theme.rs`, `NO_COLOR`.
- Tests: 22 pass (10 from A, 12 new: habits render, `+ + -`, `=0` / `=` empty, check toggle, stepper log + second session, clamp/no-future, `log_and_finish`, per-day badge, due marker, context line, no RGB, NO_COLOR). Clippy `-D warnings`, `fmt --check`, release build all clean.
- Final keys. Global: `tab` Today/Habits, `u` undo, `R` reload, `q`/ctrl-c quit.
  Today: `j/k g/G PgUp/PgDn`, `space` done, `enter` fold, `m` move dialog (was `r` + `t/T/3/7`), `[ ] t` day, `l` log time, `L` log time + complete.
  Habits: `j/k g/G`, `+`/`-` value +-1 (floor 0), `=` type a number (empty enter clears the key, `0` records zero), `space` toggles a check habit, `y` log day Today/Yesterday, `s` stats cycle week -> month -> all time -> off.
  Log dialog (modal, see above; the stepper wording below is the older hint-line version): `h/l` +-5, `H/L` +-15 (5..480, default 15), `t`/`y`/`[`/`]` log day (never future), `c` toggles "and complete", `enter` logs, `esc` cancels.
- Theme: only `Color::Reset` and ANSI 0-15, no RGB; `NO_COLOR` strips colors (modifiers stay). The accent is bold terminal foreground, not blue: an ANSI-only palette cannot carry the scheme accent (see top of `theme.rs`). Truecolor accent from gtk.css / active.json is NOT done; `theme::accent()` is the one place to add it.
- Context line: first line of the viewed day's entry in `<vault>/../context.md` (read-only), right of the day total.
- Deferred: `packages.default` (item 6), `r d` typed date, edit-habit UI, notes on log prompts (`note` is always null), multi-line context display, accent from gtk.css / active.json, interactive smoke against the live vault (never run).
- PRD vs crate: `L`-enter in the PRD collides with `L` = +15 inside the stepper, so `L` on Today opens the stepper with completion already on and `c` toggles it. Habit `s` is a cycle (PRD: week/month/all toggle). `Tab` no longer folds groups in Today (`enter` does). The accent rule (truecolor) was dropped per the part B brief (ANSI only).

## Run

```
nix develop path:/home/john/repos/daylight-tui -c cargo run --release --manifest-path /home/john/repos/daylight-tui/Cargo.toml -- --vault <dir>
```
`nix develop` keeps your current directory, so without `--manifest-path` cargo can't find the project (John hit this from `~`, 2026-11-29).
Vault: `--vault`, else `$DAYLIGHT_TASKS_DIR`, else `~/syncthing/DayLight/Tasks`. First-paint cache: `~/.cache/daylight-tui/first-paint.json`
(`$XDG_CACHE_HOME` honoured). Test/lint: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` (all through `nix develop path:...`).
Part A was never run interactively against the live vault; the 10 tests use temp-dir fixtures only.

## State (part A)
- Tests: 10 pass (TestBackend + synthetic vault). Clippy `-D warnings` clean, fmt clean, release build clean.
- Deps: ratatui 0.30.2, crossterm 0.29.0, notify 7.0.0, chrono 0.4.45 (std+clock), serde_json 1.0.154, anyhow 1.0.105, tempfile 3.27.0 (dev); daylight-core / daylight-protocol by path (`../DayLight/crates/...`). Edition 2024 (the crates are 2024). Own `Cargo.lock` and `flake.lock`.
- No `packages.default` in `flake.nix`: the path deps live outside the flake tree, so `buildRustPackage` cannot see them. Devshell only until the crates are vendored or the flake moves.
- Today view: groups Now/Past/Upcoming/Wrapped in engine order with counts, selected-day nav, day total, habits hidden.
  Now and Past start expanded (Past is the accountability debt); Upcoming and Wrapped start collapsed with counts. `enter` folds a group (part B: `tab` now switches views).
- Keys: `j/k` `g/G` PgUp/PgDn move; `space` complete/reopen (header: fold); `r` then `t`/`T`/`3`/`7` move (real today, tomorrow, +3, +7; any other key cancels);
  `[` `]` day, `t` today; `u` undo last write (single level); `R` reload; `q` / ctrl-c quit.
- Start: `first_paint_load` (stateless) paints before the engine opens, then `refresh` + `snapshot`. After each write: `snapshot`, then debounced (800 ms) `first_paint_save`, also flushed on quit. `notify` watcher (non-recursive, `*.md`, ignores `.daylight-recovery`) -> 300 ms debounce -> `refresh` + `snapshot`. `maintain_today` is never called.
- Protocol errors go to the status line (red); the right of the status line shows `cached` before the engine loads and an issue count from `snapshot.issues`. Writes are refused (with a message) while only the cache is showing.

## Module map
- `src/main.rs` args, vault/cache resolution, terminal init. `src/tests.rs` all tests.
- `src/engine.rs` the only protocol caller: `Clock` (System/Fixed for tests), `Client` (`refresh`, `snapshot`, `apply`, `undo`, `first_paint_save`), `first_paint_load`, typed `Row`/`DaySnapshot`/`WriteReceipt`. Every request gets `version`/`today`/`timestamp`.
- `src/app.rs` `App` state, `View` enum, key routing (view first, then globals), timers (`tick`), watcher, `write()`/`undo()`/`show_day()`.
- `src/today.rs` `TodayState` (items, cursor, folds, pending `r`), render, Today keys.
- `src/ui.rs` layout: content / status line / hint line. `src/theme.rs` ANSI-only color functions.

## Seams for part B
- Add `View::Habits` in `app.rs`, a match arm in `ui::draw` and `ui::hint_line`, and in `App::handle_key` (it already routes by view). Add a `habits.rs` beside `today.rs` and a `h`/`tab`-style switch in `app.rs` (do NOT use `h`/`l` as nav keys: `l` is reserved for log time).
- Habit data: `snapshot` already returns `habits` (id, kind, goal, unit, value, completed, rate, ...) and takes `habit_day` and `range`; `engine::parse_snapshot` does NOT parse them yet (extend `Client::snapshot`, add `habit_day`).
- Writes: use `App::write(id, command_json, label)`. It keeps the undo receipt and re-snapshots.
- `theme.rs`: B swaps bodies only; views call `theme::*()`. `accent()` is the one place for truecolor.
- `l` in Today currently shows "not built yet (part B)". `Clock`/`Client::call` already add `today`/`timestamp`.

## Part B checklist
1. Habits view per PRD section 4: all `habits` from the snapshot, Today/Yesterday log day (`y` toggles; pass `habit_day`), header `Today (n/N)`, row title + value/goal + unit + meter, stats toggle `s` (`range` week/month/all; `rate`, `completed_days`, `eligible_days`, `expected_days` come from the engine; do not recompute).
2. `+` / `-` / `=` -> `habit_value` `{kind, date, value}` (floor 0 client-side before sending); clear -> `habit_clear` `{kind, date}`; `space` on check habits -> `habit_check` `{kind, date, completed: bool}`. Numeric habits reject `complete` (engine error `NumericHabitRequiresValue`).
3. Theme per PRD section 6 and `~/repos/base16changer/ACCENT-COLORS.md`: accent from gtk.css `@define-color accent_bg_color`, else `~/syncthing/themes/active.json`, else ANSI 4; re-read on `R`. Smoke on gruvbox-material-dark-hard and catppuccin-latte. Consider the protocol's stateless `theme` op for `active.json`.
4. `l` time-log stepper per PRD section 5: `h`/`l` +-5, `H`/`L` +-15 (inside the stepper only), day defaults to viewed day; `append_time` `{kind, date, minutes, note}` and `log_and_finish` `{kind, log_date, completion_date, minutes, note}` (`L`+enter). `completion_date` = row `completion_date`.
5. Header context line: `daylight_core::context::read_entry(raw, date, today)` on `<vault>/../context.md`; not wired in part A (the Today title line has room on the right).
6. `packages.default` for NixOS install (see flake note above).

## PRD vs crate (crate wins)
- PRD sections 1/2 (own YAML parse, hash precondition, tmp+rename, `dateModified` patching, in-memory byte undo): replaced by the engine (verified storage, recovery copies, revisions, `undo_id`). `u` undoes one write via `undo` {id, revision, undo_id}; undo is single level in the TUI, per document in the engine.
- One-off `r` move: crate sets `scheduled` only. No `rescheduled_instances` ledger entry for one-offs (the PRD wanted one). It also reopens `done`/`cancelled`/`float` status to `open`. Recurring move: `rescheduled_instances[instance]=target`, instance added to `active_instances`, and a completion/skip of that instance is removed (reopened); moving back to the instance date removes the entry.
- One-off `space`: matches PRD (adds date to `complete_instances`, removes `scheduled`). Recurring: completes the `completion_date` occurrence and drops it from `active_instances`.
- `r d` (typed date) is not in part A (the task listed `t`/`T`/`3`/`7`); the `move` command takes any date, so it is a small add.
- `by MM-DD` deadline marker: rows now carry `due`; shown (part B).
- Habit filtering: the engine already excludes `habit`-tagged files from `rows`; the TUI also drops rows tagged `habit`.
- Row visibility, grouping, sort, day total and "(was MM-DD)" (`moved` + `instance_date` vs `effective_date`) are the engine's; the TUI shows the date column only for recurring rows and Past/Upcoming rows.
- Unknown `todo` status etc. is handled by the engine (shown as Wrapped with a warning in `issues`).
