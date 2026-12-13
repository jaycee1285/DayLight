# daylight-tui — PRD + one-shot handoff

**What:** a Rust + ratatui terminal client for John's DayLight vault, with exactly two views —
**Today** (DayLight's `today-bases`) and **Habits** — colored entirely by the terminal's own
palette, so whatever base16 scheme the terminal runs (via base16changer / `~/syncthing/themes`)
is what DayLight looks like on the laptop.

**Who:** one user (John), NixOS amd64 laptop, keyboard-first. DayLight is used 60–80×/day as an
**accountability layer for a neurodiverse user**: everything he says he'll deal with must be
dealt with (done, or consciously moved to another day). This client must keep that contract.

**Scope of this document:** enough for one session to build v1 end to end without re-deriving
the data model. Written 2026-11-15 from a session that read all three existing clients
(DayLight Svelte/Tauri, day-kot Kotlin, dayshade Kotlin) and the live vault.

---

## Subtasks and floats (2026-12-10)

The shared crate's [behavior register](../daylight-core/BEHAVIOR.md) governs the task model.
A child is its own task file; `parentId` points at the parent's filename including `.md`.
Parents and children keep independent scheduling, completion, recurrence, notes and logged time.
Every task view starts with children collapsed. Right/Enter opens a parent, Left folds it,
and `A` adds a child to the selected task through the ordinary task form.
`+` on a task row or at a word boundary in add/edit Title or Labels opens the parent
chooser. Search multiword titles, Enter selects and a second Enter saves the form;
No parent detaches, and Esc preserves the existing relationship. The chooser excludes
self/descendants/habits and ranks accepted choices with a per-vault frecency cache.

`f`/`F` opens the right-side Floats fly-in from Today or Habits. It uses the editor's
lower-40% drawer footprint, shows parent context for floating children, and starts collapsed.
`a` in the drawer defaults to Float; `m` moves the selected task. Assigning any date, including
a past date, changes a float to open. The add/edit and move options are ordered
**Today | Tomorrow | Date Picker | Float | Yesterday**. The picker has an explicit year;
it no longer silently rolls past dates into next year.

Interactive launch with the drawer open: `day-tui --float-panel`. Headless flags share the
same protocol and never initialize a terminal: `--list --day YYYY-MM-DD`, `--float`, `--add`,
`--edit`, `--move`, `--log-time`, `--complete`, `--incomplete`. `--help` documents fields and IDs.
Opening a view or querying a day still never writes task files.

## 1. Ground rules (non-negotiable)

1. **The Markdown files are the database.** `~/syncthing/DayLight/Tasks/*.md`, YAML frontmatter.
   Filename (minus `.md`) **is** the task's identity and title. There is no `title` field.
2. **Single user, sequential writes. No CRDT, no locking layer.** A cheap hash precondition
   before writing (file unchanged since read) is enough.
3. **Opening a view never writes a file.** Do not materialize today's recurring instance on
   load (DayLight and day-kot currently do; this client must not). Project it in memory.
4. **History only grows.** `complete_instances`, `timeEntries`, `habit_entries` are years of
   John's logged life. Only an explicit undo of that same date may remove an entry.
5. **Patch, don't re-serialize.** Rewrite only the keys you change; keep every other byte,
   key order, unknown keys, tag capitalization, timestamp strings (`-05:00` and `Z` coexist).
6. **Empty value → remove the key** (signed off with real examples). Never write `key: null`
   or `[]`. Bare keys already in a file (`active_instances:`) are left as-is unless you touch them.
7. **Display-if, not display-when.** The first write sets a file's conditions (tags,
   recurrence, habit fields); later writes only update its condition. Undo is a pure inverse
   and never loses an attribute.
8. **Colors follow the terminal.** Use only `Color::Reset` and ANSI indices 0–15. No RGB.

Decision register (source of truth for the above):
`~/.claude/skills/daylight-system-draft/REGISTER.md`. File-format reference:
`~/.claude/skills/daylight/SKILL.md` (read its field table, DTSTART trap, gotchas).

---

## 2. Data contract

### Vault
- Default `~/syncthing/DayLight/Tasks`; override with `--vault <dir>` or `DAYLIGHT_TASKS_DIR`.
- Read direct children `*.md` only. Skip names containing `.sync-conflict-`. Read ` (1).md`
  files normally (they are real, if unfortunate, duplicates).
- Day context: `~/syncthing/DayLight/context.md` (sibling of `Tasks/`), headings `## MM-DD`
  (no year yet — read `## YYYY-MM-DD` too; a migration is pending), free text below.
- Today = local calendar date (America/New_York on this machine). No custom day boundary.

### Visibility gate
A file is visible only if `tags` contains `task` or `habit`. `habit` → Habits view only;
everything else visible → Today. No `task`/`habit` tag → invisible (don't show, don't touch).

### Fields this client reads
`status` (`open` | `float` | `done` | `cancelled`; vault also has 8 files with `todo` → treat as
open), `priority` (`none|low|normal|high`), `scheduled`, `due` (YYYY-MM-DD), `tags`,
`recurrence` (`DTSTART:YYYYMMDD;FREQ=DAILY|WEEKLY|MONTHLY|YEARLY[;INTERVAL=n][;BYDAY=..][;BYMONTHDAY=n][;UNTIL=YYYYMMDD]`,
monthly nth weekday as `BYDAY=2TU` / `-1FR`), `active_instances`, `complete_instances`,
`skipped_instances`, `rescheduled_instances` (map orig→new), `habit_type`
(`check|target|limit`, null = check), `habit_goal`, `habit_unit`, `habit_target_days` (1–6;
null = daily), `habit_entries` (map date→number), `timeEntries` (`{date, minutes, note, createdAt}`).
Ignore `dateCreated`/`dateModified` for display (no view uses them).

Parse YAML **loosely** (`serde_yaml::Value`): null where a list is expected = empty list; odd
types don't reject a file. A file whose frontmatter doesn't parse is listed in an error footer,
never silently dropped. Reusable code: `~/repos/DayLight/src-tauri/src/task_index.rs`
(`extract_facts`, `content_hash`, `day_number`) — copy it, it already handles bare keys.

### How John actually uses it (from the live vault, 2026-11-13)
- 1134 files, ~70 touched per week, ~900 untouched for 90+ days.
- **Reused one-offs dominate**: 146 non-recurring files completed ≥2× (Walmart 75, Laundry 45,
  Run 30). `scheduled` is the "show me" switch; `complete_instances` is the history.
- Only 26 recurring task files + 4 habits. Habits are all numeric: Drink Water (target 4),
  Job ads (target 16, `habit_target_days: 6`), Cigs (limit 20), Monsters (limit 6).
- Time: ~3,700 entries in 5-minute buckets (10/30/45/60 most common); 7% backdated by a day;
  18% of task-days have several sessions.
- Habit `active_instances` drift into the hundreds (Drink Water ~228). Harmless; never display it.

---

## 3. View: Today (port of `today-bases`)

### Rows
- **Non-recurring file → one row.** Group by `getTaskDateGroup`, in this order:
  1. `status: done` → Wrapped. 2. `status: float` → Upcoming.
  3. completed today (`today ∈ complete_instances`) → Wrapped, *unless* `scheduled == today`
     (a reused one-off re-activated today stays in Now).
  4. `scheduled == today` or `due == today` → Now.
  5. `scheduled < today` → Wrapped if `scheduled ∈ complete_instances`, else **Past**.
  6. `due < today` → same test with `due`.
  7. `scheduled > today` or `due > today` → Upcoming.
  8. otherwise (no dates) → Wrapped ("quiet backlog" — really John's repertoire).
- **Recurring file → one row per open instance**: for each date in `active_instances` ∪
  {today if the rule fires today and today ∉ complete/skipped} (projected, not written):
  drop if in `complete_instances`/`skipped_instances`; `effective = rescheduled_instances[d] ?? d`;
  drop if `effective > today`; if series `scheduled > today`, keep only instances that have a
  reschedule entry; group Past if `effective < today` else Now. If no row survives, one fallback
  row grouped by rules 1–8.
- Exclude `habit`-tagged files.

### Sort (within a group, descending)
Non-recurring: `priorityWeight + max(0, 10 − daysUntilNext)` where weights high=3, normal=2,
low=1, none=0 and `daysUntilNext` is the earliest of `scheduled`/`due` that is ≥ today.
Recurring instance: `weight + 10 + daysOverdue`. Ties: effective date, then title.

### Layout
```
 Sat Nov 15            2h 40m today          · Got arrested (context line, if any)
 NOW (6)
 [ ] Jobs apply                       career            1h 30m
 [x] Rocketship edit                  rocketship career 10m
 PAST (3) ▸            ← collapsed; count always visible: it is the accountability debt
 UPCOMING (22) ▸
 WRAPPED (48) ▸        ← lazily built when expanded
```
- Header: date, total minutes logged on the viewed day (sum of `timeEntries.minutes` with that
  date across task files), and the day's `context.md` line if present.
- Row: checkbox, title, tags except `task`, minutes logged on the viewed day; for recurring
  instances the instance date, with `(was MM-DD)` when rescheduled; a `by MM-DD` marker when
  `due` is set (deadlines are currently invisible in DayLight — show them here).
- `[`/`]` move the viewed day; grouping is relative to the viewed day.

---

## 4. View: Habits

- All `habit`-tagged files, one row each (dedupe by filename), sorted by title.
- Header `Today (n/N)` — or `Yesterday (n/N)`; `y` toggles the logging day (backfill "last
  night's four cigs"; this exists in DayLight as of 2026-11-15).
- Completion on a date (`isHabitCompletedOnDate`):
  check/null → date ∈ `complete_instances`; target → `habit_entries[date] ≥ habit_goal`;
  limit → entry exists and `≤ habit_goal`.
- Row: title, value/goal + unit, a one-line meter (target fills toward goal; limit drains:
  ≤50% success color, ≤80% warning, ≥100% error).
- Stats (toggle `s`): week (from Sunday) / month / all-time rate per habit and overall mean.
  Rate = completed days / days since `max(range start, DTSTART)`; if `habit_target_days` < 7,
  `min(1, done / (days × target_days / 7))`. ≥85% success, ≥70% warning, else error.
- No streaks (deliberately — they punish the days context explains).

---

## 5. Actions (v1) and exactly what each writes

All writes: re-read file, verify hash unchanged (else show "changed on disk, reloaded" and
abort), patch keys, set `dateModified` to now (`YYYY-MM-DDTHH:MM:SS.mmmZ`), write via temp file +
rename in the same directory. Keep an in-memory undo stack of prior bytes for the session (`u`).

| Key | Action | Writes |
|---|---|---|
| `space` | complete / uncomplete row | **one-off:** add viewed-day to `complete_instances` (sorted, no dup), remove `scheduled` key. Undo: remove that date, restore the prior `scheduled`. **recurring:** add instance date to `complete_instances`, remove it from `active_instances` (remove the key if it empties). Undo: inverse. |
| `r` then `t`/`T`/`3`/`7`/`d` | reschedule to today / tomorrow / +3 / +7 / typed date | **one-off:** set `scheduled`; also record the move in `rescheduled_instances: {old: new}` (move ledger — John's "multi-rescheduled" thorn view depends on it; all clients ignore this map for one-offs). Never clear `complete_instances`. **recurring instance:** `rescheduled_instances[instance] = new`. |
| `l` | log time | minutes stepper (`h`/`l` ±5, `H`/`L` ±15; this is the terminal stand-in for DayLight's circle-swipe dial), day defaults to viewed day; append `{date, minutes, note:, createdAt}` to `timeEntries` (bare `note:`). `L`-enter = log & complete. |
| `+`/`-`/`=` (Habits) | habit value +1 / −1 / set | `habit_entries[logDay] = n` (floor 0). For `check` habits, `space` toggles `logDay` in `complete_instances`. Do **not** touch `complete_instances` for target/limit (habit_entries is the truth). |
| `u` | undo last write | restore prior bytes if the file still equals what we wrote |
| `R` / file change | reload | watch the vault (`notify`); reparse changed files only |

Out of v1: creating tasks (DayLight's quick-add + shortcodes own that), editing tags/recurrence,
delete, skip, calendar, editor.

---

## 6. Colors (terminal-following)

Never set a background (`Color::Reset`). Map roles to ANSI indices so base16 terminal schemes
drive everything: text = Reset, muted/secondary text = 8 (bright black), tags = 5 (magenta),
success/complete = 2 (green), warning = 3 (yellow), error/overdue = 1 (red), deadline marker = 3.
Selection = reversed modifier, not a color. Must look right on a light scheme too.

**The accent is the one role ANSI can't carry.** John's rule (`~/repos/base16changer/ACCENT-COLORS.md`):
accent = the scheme's explicit `accent:`, else `base0D`. ANSI slot 4 is always `base0D`, so a
terminal-only client paints blue where the theme says cream/orange/green. Resolve the accent, in
order, then use it (truecolor `Color::Rgb`) for headers, primary and the cursor row marker:
1. `~/.config/gtk-4.0/gtk.css` → `@define-color accent_bg_color #rrggbb;` — base16changer writes the
   scheme accent there (and `accent_fg_color` = base00 for text on it). This is the laptop's
   source of truth, the same palette John points desktop apps at.
2. `~/syncthing/themes/active.json` → `colors.accent` (published by the Fokus launcher; may be the
   phone's theme, so only if 1 is absent).
3. ANSI 4.
Re-read on `R`/focus. Smoke with a non-blue-accent scheme (e.g. gruvbox-material-dark-hard,
accent `#fbf1c7`) and a light one (catppuccin-latte); if anything renders blue on the first, it's wrong.

---

## 7. Tech

- Rust (edition 2021), `ratatui` + `crossterm`, `serde_yaml` (Value), `notify`, `anyhow`.
  `chrono` optional (DayLight's `day_number` already does civil-day math).
- Nix flake with a devShell; everything runs through `nix develop -c …` (no bare cargo).
  Provide `packages.default` so it installs on NixOS.
- Structure: `vault.rs` (load, facts, hash, patch-write), `rules.rs` (grouping/sort/habit math —
  pure, unit-tested), `ui/today.rs`, `ui/habits.rs`, `main.rs` (event loop).
- Patch-write approach to copy: day-kot `TaskDocument.patch`
  (`~/repos/day-kot/app/src/main/java/dev/daykot/Document.kt:70-89`) — replace a key's span up to
  the next top-level key; append new keys at the end of the frontmatter. Do not round-trip the
  whole YAML through a serializer.

---

## 8. Acceptance (John is the tester; machine checks first)

1. `nix develop -c cargo test`:
   - port the grouping cases from `~/repos/DayLight/src/lib/services/RecurringInstanceService.test.ts`
     and `ViewService.test.ts`;
   - a vault-parity test (ignored by default, `DAYLIGHT_TASKS_DIR` set) asserting the TUI's
     group for every non-recurring file equals DayLight's rules — model it on
     `cached_grouping_matches_full_parse_on_real_vault` in `~/repos/DayLight/src-tauri/src/tasks.rs`;
   - write tests on a temp copy: after each action the file passes
     `nix develop -c bun ~/.claude/skills/daylight/scripts/verify-daylight-task.ts <file>` (run from
     `~/repos/DayLight`), and the diff touches only the intended keys + `dateModified`.
2. Launching and quitting the TUI changes no file (compare a hash of the vault before/after).
3. Human smoke (John): `nix develop -c cargo run`; Today's Now/Past match DayLight on the same
   day; complete + undo a reused one-off (`Run`) and see `scheduled` come back; log 30 min to
   `Jobs apply` and see it in DayLight's header total; set Cigs for Yesterday; switch terminal
   theme and see the TUI follow without restart.

---

## 9. Handoff — read in this order, then build

1. This file. 2. `~/.claude/skills/daylight/SKILL.md` (format, DTSTART trap, gotchas).
3. `~/.claude/skills/daylight-system-draft/REGISTER.md` (decisions; design intent).
4. `~/repos/DayLight/src/lib/services/RecurringInstanceService.ts` (`getTaskDateGroup`,
   `calculateUrgencyScore`) and `ViewService.ts` (`createViewTasks`, `isHabitCompletedOnDate`,
   `getHabitCompletionRate`) — the behavior to match. 5. `~/repos/DayLight/src-tauri/src/task_index.rs`
   and `tasks.rs` (Rust facts/grouping already written and parity-tested — start from these).

Pitfalls: never move `DTSTART` earlier; never sort keys or lowercase tags; never collapse
same-date `timeEntries`; `note:` stays bare; the 228 stale habit instances are normal; a
`(1).md` file is a fork to show, not to merge (merging is the cleanup skill's job); don't add
notifications, streaks, or auto-expiry of Past — Past is the point.

Where to put it: `~/repos/daylight-tui/` (this directory; now `crates/day-tui` in DayLight). Record what you built in a
`traverse/` note here and add a line to the REGISTER under "Also shipped".
