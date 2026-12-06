---
id: markdown-store
kind: persistence-boundary
authority:
  - task-file-state
  - task-crud
mutates:
  - filesystem (only via the Rust engine, core_call; since 2026-11-28)
observes: []
persists_to:
  - filesystem (~/Sync/JMC/TaskNotes/Tasks/*.md)
depends_on:
  - frontmatter-parser
staleness_risks:
  - in-memory Map vs on-disk files (no file watcher)
  - Svelte 5 Map reactivity (must create new Map on mutation)
entrypoints:
  - src/lib/stores/markdown-store.svelte.ts
---

# Markdown Store

## Native worker boundary (2026-12-04)

`src-tauri/src/engine_bridge.rs` must send each complete core/context request
through `tauri::async_runtime::spawn_blocking`. The domain engine, filesystem
adapter, registry lock, and document lock are synchronous. A synchronous
function marked `#[tauri::command(async)]` still executes on an async worker;
concurrent calls waiting on the same `std::Mutex` can occupy the executor and
delay unrelated IPC. The registry is a shared `Arc<Mutex<...>>` so moving a
request onto the blocking pool retains the same engine and session authority.
Protocol inputs, outputs, storage rules, and the domain operation bodies do not
change at this boundary.

Regression evidence: on the app's Tokio 1.49.0 with two async workers, two real
`Engine::refresh` calls and a controlled 750 ms storage wait, an independent
25 ms heartbeat took 776 ms under direct synchronous dispatch and 26 ms with
`spawn_blocking`. A read-only check of the synced 1,119-file vault took about
80 ms for refresh, 21 ms for snapshot, and 18 ms for documents on desktop.
These establish the scheduling defect and a working desktop baseline; the
reported Android freeze still requires the phone loop to confirm its cause.

> **2026-11-28: writes and projections moved to the Rust engine (option B).** This
> section supersedes conflicting text below.
> - **Writes.** Every task/habit mutation calls `$lib/core/client.ts`. That goes through the Tauri `core_call`, then `daylight-protocol`, then `daylight-core`.
>   - The engine makes targeted YAML patches that keep unknown keys, comments and body bytes.
>   - Saves are exact-byte fresh, with a verified backup in `Tasks/.daylight-recovery` (pruned after 7 days) and a readback.
>   - Semantic commands re-apply once on newer bytes after an external edit. Editor saves (`saveTaskRaw` → `replace_raw`) never overwrite a newer file.
>   - After a save the store parses the returned bytes for display only. TypeScript never serializes or writes a task file.
> - **Recurrence.** `maintain_today` runs on load and at midnight, and replaces the old write-every-changed-file pass. It covers today only, with no backlog, and never touches done/cancelled/float work.
> - **Projections.** `groupedView`, the habit states/stats (`habitProjection`) and `dayTotalMinutes` come from the engine `snapshot`. TypeScript grouping is a first-paint fallback only.
> - **Errors.** Failed saves set `markdownStore.saveError`, which the layout shows as a dismissible banner.
> - **Removed APIs.** `updateTask`/`updateTaskWithBody` are gone. Use `editTaskDetails`, `scheduleTask`, `editHabitSettings` or `saveTaskRaw`. `skipTaskInstance` is gone too; it had no UI.
> - **context.md** goes through the Tauri `context_call` command, backed by `daylight_core::context`.

## Purpose
Central persistence store for task markdown files. Reads/writes YAML-frontmattered `.md` files. Provides reactive `$state` Map of all task files. Used by today-bases, calendar, habits, and editor (for task-file saves).

## Scope of Touch
Safe to edit:
- Adding new query/filter functions
- Extending frontmatter fields (with backwards compat)

Risky to edit:
- `taskFiles` Map mutation pattern — must create new Map for Svelte 5 reactivity
- `addTask` duplicate detection — matches by filename, reschedules instead of creating duplicates
- `markTaskComplete` — adds to `complete_instances`, clears `scheduled`; core activity-ledger behavior
- File write path — all writes go through Tauri's `writeTextFile`; changing paths affects Syncthing sync

## Authority Notes
- **Task state**: this store is the single authority for in-memory task state. Editor-page delegates task saves here via `updateTaskWithBody()`.
- **File content**: authoritative in-memory, but can drift from disk (no watcher). Reload on app restart.
- **Non-task files**: the store has no awareness of non-task `.md` files. Editor-page handles those directly.

## Links
- [Editor Page](editor-page.md)
- [Layout Shell](layout-shell.md)
