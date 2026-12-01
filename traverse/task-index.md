---
id: task-index
kind: persistence-boundary
authority:
  - load-order
  - task-index-cache
mutates:
  - filesystem (<data>/.daylight/tasks-index.json only)
observes:
  - filesystem (<data>/Tasks/*.md)
persists_to:
  - filesystem (~/syncthing/DayLight/.daylight/tasks-index.json; phone: /storage/emulated/0/syncthing/syncthing/DayLight/.daylight/tasks-index.json)
depends_on:
  - markdown-store
staleness_risks:
  - none for correctness — every row is validated by content hash on every load
  - index syncs via Syncthing; a sync-conflict copy of it is ignored (only the exact filename is read)
entrypoints:
  - src-tauri/src/task_index.rs
  - src-tauri/src/tasks.rs
---

# Task Index

> **Superseded 2026-11-28 (C8).** This page describes the old Tauri index:
> `src-tauri/src/task_index.rs`, `tasks.rs` / `load_grouped_tasks` and the
> day-snapshot JSON. All three have been removed. Loading is now the engine's
> `maintain_today` followed by `documents`, through `core_call`.
>
> First paint is now the protocol's `first_paint_save` / `first_paint_load`
> (`crates/daylight-protocol`). The cache is `first-paint.json` in the app's local
> data dir, holding the engine's day snapshot plus the raw files behind its
> working rows. It is keyed by local date and vault, and the stateless load
> answers before the engine opens.
>
> Any client (DayGUI, day-tui) gets the same instant start by passing its own
> `cache_dir`. TypeScript grouping is gone; groups come only from the engine. The
> old `.daylight/tasks-index.json` in the vault is no longer read or written and
> can be deleted. History below is kept for reference.

Added 2026-11-13 (Claude session with John). Design decisions and their reasons live in
`~/.claude/skills/daylight-system-draft/REGISTER.md` → "Index engine".

## Purpose
Replace "parse everything, every launch, in arbitrary order" with a time-bucketed index
so the files John actually uses load first, and unchanged files are not re-parsed.
The Markdown files stay the database. The index is a disposable cache.

## How it works
1. `load_grouped_tasks` (Tauri command, `tasks.rs`) reads every `Tasks/*.md` and hashes it
   (FNV-1a 64). The whole vault is ~786 KB, so reading + hashing is cheap.
2. If the index has a row with the same hash and the file is non-recurring, the row is used
   as-is (`cached`). Otherwise the YAML is parsed and the row rebuilt (`reparsed`).
   Recurring files are always re-parsed: their grouping depends on instance lists.
3. Each file gets a **recency** = days between today and the in-file date closest to today:
   - open dates: `scheduled`, `due`, `active_instances`, `rescheduled_instances` targets
   - activity dates: last `complete_instances`, last `timeEntries` date, last `habit_entries` key
4. Recency maps to a bucket: `1d / 7d / 30d / 90d / 180d / older / undated`.
5. Groups (Now/Past/Upcoming/Wrapped) are computed exactly as before. Wrapped is split:
   `wrapped` = hot (recency ≤ 30 days, or recurring, or habit), `wrapped_cold` = the rest.
   Within each group, files are ordered closest-to-today first.
6. The index is written only when a row changed (temp file + rename). An unchanged vault
   never rewrites it.

## Rules that must hold
- **No file mtime, anywhere in this engine.** mtime belongs to the copy, not the data — a
  laptop migration resets it. Recency comes from dates inside the file.
- **`dateModified` / `dateCreated` are ignored.** No view in DayLight, day-kot, or dayshade
  reads them; they are write-only stamps.
- **Recency decides load order, never visibility.** A file untouched for months but
  scheduled next week still lands in Upcoming.
- **Bare keys are fine.** Facts are read from a loose YAML value: `active_instances:` (null)
  is an empty list, not a rejected file.

## Frontend contract
`GroupedTaskFilesResult` (`src/lib/storage/markdown-storage.ts`) gained optional
`wrapped_cold` and `index` fields. `initializeMarkdownStore` parses Now → Past → Upcoming →
hot Wrapped → cold Wrapped, publishing `taskFiles` after each, and logs one line:
`[task-index] N files: X cached, Y reparsed, Z hot, written=…`.
Why hot-before-cold matters: `addTask` reuses an existing file only if it is already in
`taskFiles`. The reused one-off "repertoire" lives in Wrapped; before this change it was
parsed last with ~1000 other files, so a quick re-add could fork `Title (1).md`.

## Verification
- `cd src-tauri && nix develop -c cargo test --lib` — unit tests (bare keys, hash, buckets,
  index round-trip, second load serves from cache, no rewrite when unchanged).
- `DAYLIGHT_TASKS_DIR=~/syncthing/DayLight/Tasks nix develop -c cargo test --lib -- --ignored --nocapture`
  — read-only against the real vault: cached grouping == original grouping for every
  non-recurring file (1087/1087 on 2026-11-13), plus a bucket profile with sample titles.

- Human smoke test (John, 2026-11-15, laptop `tauri dev`): passed. Old tasks with
  multiple entries surface near-instantly on re-add. Phone APK not yet tested.

## Day snapshot and load-once (2026-11-27)
John: "the list should never delay." Two changes in `markdown-store.svelte.ts` ("Load
lifecycle" comment) plus `src-tauri/src/day_snapshot.rs`:
- **Load once per session.** Every route used to call `initializeMarkdownStore()` on mount
  and re-read the whole vault, briefly shrinking `taskFiles` to the Now group. That was the
  habits-on-switch delay. Now later calls are no-ops; `{ force: true }` (pull-to-refresh,
  app foreground after ≥15 s, in `+layout.svelte`) reloads in the background and swaps once.
- **First-paint snapshot.** `day-snapshot.json` in the app *local data dir* (device-local,
  never synced, so phone and desktop don't conflict). It holds parsed `taskFiles` minus
  Rust's `wrapped_cold`, stamped with local date + tasks dir. On launch it renders at once
  if both match; otherwise normal cold load. Rewritten 400 ms after any `taskFiles` change.
- **Staleness rule:** every exported mutation awaits `ready()`, so taps during the
  background load wait for fresh data instead of saving over a Syncthing-updated file.
- Long-term home is the crate's persistent first-paint cache (CRATE-TASKBOARD C8/G6).
- Human receipt, 2026-11-27, phone APK `DayLight-11-27b.apk` (sha256 `5fb5ffc6…4512`). John: "The load is a huge … difference … it survives adding tasks and moving them." Not reported: the Syncthing-edit-on-foreground and post-midnight paths.

## Not done yet
- The TS store still parses every file's content (the index saves Rust-side YAML parsing
  and fixes load order; it does not yet let the frontend skip cold files).
- The editor's search index (`~/syncthing/.daylight/search-index.json`) is separate and
  unchanged.

## Links
- [Markdown Store](markdown-store.md)
- [Authority Index](authority-index.md)
