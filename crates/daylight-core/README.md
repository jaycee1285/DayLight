# daylight-core

Canonical shared domain crate for DayGUI (EGui) and DayMob (Kotlin/Compose).
Track implementation and client acceptance in [CRATE-TASKBOARD.md](../../CRATE-TASKBOARD.md).

The crate projects day/habit snapshots, parses source-preserving documents,
prepares semantic edits and verifies storage commits through a serialized engine.
The default build has no
platform storage, GUI or FFI dependency. Enable `filesystem` for the desktop
adapter; DayMob implements the same storage primitives through SAF callbacks.
Business dates and document timestamps are explicit inputs. Monotonic commit
timings and native recovery-file naming do not supply domain dates. `Habit` is a
projection input, not a replacement file schema.
The engine returns owned snapshots. The paired JNI transport lives in
[daylight-android](../daylight-android/README.md), with the Kotlin/SAF client at
`~/repos/DayMob`. John accepted its first phone smoke batch on 2026-11-24 (“Smokes clear”).
John accepted DayMob 0.2's daily-flow presentation on 2026-11-26 (“It looks much
better. No notes”). The detailed device/provider/accessibility matrix remains
follow-up work. Clients must not reproduce these calculations.

`themes::decode_active` and `decode_yaml` now return normalized owned palettes;
`resolve_active` and `resolve_yaml` return shared rendering roles. Base16/Gogh
imports retain exact accent and ANSI colors, explicit mode, numeric hex spelling,
and readable semantic inks/paired text. See [THEMES.md](THEMES.md) for the API,
fallbacks, fixtures and intentional Lab gamut-clamping difference from references.
This backend is packaged in the subsequent DayMob 0.3 phone candidate; the prior
accepted 0.2 APK retains its recorded native revision.

Behavior comes from `src/lib/services/ViewService.ts` and
`src/routes/habits/+page.svelte`: numeric entries determine target/limit success;
an absent limit entry is different from recorded zero; statistics clip to DTSTART,
count inclusive calendar days, scale by weekly targets and cap at 100%; overall
completion is an unweighted mean. Week starts on Sunday. Backfill day and statistics
range are independent. Non-recurring habits have a zero statistics rate, matching
the source service. Invalid goals, weekly targets, dates and non-finite values
produce errors. The engine isolates unreadable/unparseable files in load issues;
day/habit projections isolate invalid recognized fields in projection issues.

`Document` retains the original source and patches requested top-level field spans,
following day-kot's existing approach. The YAML backend is the locally available
`yaml-rust2` 0.8.1, with encoding support disabled because input is already UTF-8.
Its parser/emitter is isolated in the document/command layer and characterized by
the crate's fixtures. Parser character markers are converted to UTF-8 byte offsets.
Unchanged fields, surrounding comments, body text, BOM and line endings survive.
Edited fields are re-emitted; comments inside an edited field are not guaranteed
to survive. The result is reparsed and checked against the intended field tree.
Flow-style or indented root mappings remain readable but field edits are refused;
there is no lossy fallback. Duplicate keys, unsafe alias changes and malformed
frontmatter return errors.

`day::project_day` returns Now/Past/Upcoming/Wrapped rows with stable occurrence
identities and unique-document time totals. `day::project_habits` reads retained
frontmatter into the shared habit calculations, including backfill and independent
statistics ranges. Invalid documents are isolated in snapshot issues. Neither
query writes generated dates. The recurrence parser follows day-kot's dialect
with calendar arithmetic and explicit inputs; see [BEHAVIOR.md](BEHAVIOR.md).

`creation::task` and `creation::habit` prepare new documents with explicit dates,
timestamps, role tags and validated configuration. Filename allocation is separate
from canonical task lookup. The engine refreshes the complete repertoire before
capture and reuses existing one-offs. Creation never overwrites an existing object.

`commands::prepare` supports metadata/body edits, habit configuration, recurrence
changes, completion, restart-safe check-habit toggles, one-off repertoire reuse, time append, numeric backfill/clear,
move/restore, combined Log & Finish and explicit `MaterializeDay`.
Empty fields disappear; reuse keeps history and omitted dates; numeric values
update `habit_entries` without rewriting compatibility ledgers. Clearing restores
absence; it never records zero. Check uncompletion removes only the chosen
completion and restores that recurring date to active instances. Log & Finish takes
separate log/completion dates and returns one undo token. Materialization only
prepares the requested day; the explicit `maintain_today` engine operation commits
it so pending work survives across days. Successful preparation is not a file-save receipt.
Undo has a strict
whole-document precondition and restores the exact original bytes; newer edits,
including unrelated edits, block the token. The engine retains session-only undo
stacks; reopening an engine starts without undo tokens.

`storage::commit_update` checks exact source bytes, writes and verifies a recovery
copy, rechecks freshness, replaces the source and verifies exact readback before
returning a receipt. The same policy applies to an undo. `commit_create` returns the
actual provider identity/name after exclusive creation and verified readback.
Structured failures retain phase timings, fingerprints, recovery location and
whether a write may have occurred. Fingerprints are diagnostic; guards compare
full bytes. Failed creation retains any allocated object for recovery.

`storage::filesystem::FilesystemStorage` opens an existing configured directory,
uses private `.daylight-recovery/` backups and same-directory staged replacements,
preserves file permissions and syncs writes (directories too on Unix). It supports
flat Markdown filenames and refuses symlink documents/recovery directories. A
race remains between its final source check and rename: this is not cross-process
compare-and-swap or proof of Syncthing delivery. Recovery retention/cleanup is still
pending; backups are currently retained.

`engine::Engine<S>` owns a `VaultStorage + Send` adapter. Cloned handles share one
mutex for loading, commands, undo and snapshot reads. These calls are synchronous:
clients run them on workers. Storage callbacks must not reenter the engine or wait
on the UI while it waits for an engine call. No async runtime or subscription
machinery is imposed on either client.

- `refresh()` obtains a complete listing and reads every eligible document. Exact
  unchanged bytes reuse the parsed tree; mtime/size never decide freshness. Load
  errors are isolated; ambiguous logical IDs, storage IDs or filenames are excluded.
  A failed listing retains a labelled cached view and blocks saves until refresh
  succeeds. Refresh/date navigation never materialize or modify task files.
- `snapshot(ViewQuery)` returns owned day/habit results, document revisions/states,
  load issues and refresh counts/timings. Logical row IDs remain separate from
  opaque storage IDs such as SAF URIs. A snapshot is the last loaded/verified
  state; it is not a live filesystem watch.
- `snapshot_for(ViewQuery, habit_day)` separates task navigation from habit
  backfill while retaining the query's independent statistics end date.
  `details(id, log_day)` returns owned body text, document info and minutes logged
  on that date; clients need no time-entry parser to render the logging sheet.
- `execute(id, document_revision, command, timestamp)` rejects stale client
  revisions and runs preparation plus verified storage as one serialized operation.
  Only verified success changes authoritative content. A stale/unreadable source
  or uncertain write marks that document `NeedsReload`, clears its undo and removes
  its rows from projections until refresh. Recovery/error details remain visible.
  A backup failure before replacement leaves the confirmed document/undo intact.
- `undo(id, document_revision, undo_id)` commits the exact inverse through the same
  storage policy. Each document retains its latest 32 successful actions in order.
  Unchanged refresh/no-op preserves the stack; changed bytes/identity or restart
  discards it. Document revisions change only when that document changes or is
  invalidated, so a save to another document does not stale its client revision.
- `add_task(title, draft, today, timestamp)` matches sanitized filenames using
  Unicode lowercase across the complete loaded repertoire under the same lock.
  Cold, missing, unavailable and unresolved-create matches refresh before
  allocation. A ready known one-off skips a vault scan and uses the exact-byte
  one-file commit. External new duplicates are observed on refresh; the cached
  title index is not a cross-process name lock. No create follows a stale save.
  Existing one-offs reuse supplied dates and merge tags/projects; omitted dates,
  existing body, history, contexts and other metadata survive, following `addTask`.
  Body/priority/context/clock/duration draft fields apply to new files, not re-adds.
  Ambiguous/unreadable matches, habits and recurring-series collisions return a
  title conflict; the engine never silently allocates a suffixed fork. A new
  recurring draft also requires a distinct title when a one-off already exists.
- `add_habit(title, draft, today, timestamp)` verifies exclusive creation. An
  existing matching file produces a conflict; use an explicit edit to change a
  habit rather than reset its entries/configuration.
- Creation publishes the provider's actual logical ID, storage ID and filename.
  `CaptureResult` retains a verified receipt even if a provider identity collision
  prevents publication; this is committed storage with a warning, not a failed save.
  Failed creates retain partial objects and diagnostics. A repeated capture stays
  blocked until refresh verifies the exact intended document or confirms removal
  through the retained opaque ID. Absence from a Markdown-only listing is not proof
  of deletion, especially if the provider dropped `.md`. A parseable partial file
  remains `NeedsReload`, excluded from projections and protected from commands and
  maintenance until reconciliation.
- `maintain_today(today, timestamp)` is called explicitly by a client's open,
  resume or local-date-rollover hook. It refreshes, then commits only today's
  eligible open task/habit occurrences, without generating a missed-day backlog.
  Files commit independently; the report includes load issues and each outcome.
  Repeating it is idempotent. A changed document clears its strict undo stack;
  a no-op preserves it. Refresh, rendering and historical navigation never invoke it.

Requested-to-provider filename aliases and failed-create diagnostics are session
state. Clients must adopt/display the actual returned filename; aliases are not a
persistent title registry. Existing suffixed forks are not automatically merged.
The app lifecycle still needs to call maintenance; the core starts no background
clock or automatic writes on its own.

Global revisions cover content, identities, load issues and freshness transitions;
new timing measurements alone do not advance them. Persistent caches and client
lifecycle wiring remain separate work. A future
cache-persistence failure must remain a diagnostic after a verified document save.

From any working directory on this host:

```sh
nix develop path:/home/john/repos/ferritor -c cargo test --manifest-path /home/john/repos/DayLight/crates/daylight-core/Cargo.toml --offline --locked --features filesystem
```

A small read-only receipt demonstrates the calculation without a live vault:

```sh
nix develop path:/home/john/repos/ferritor -c cargo run --manifest-path /home/john/repos/DayLight/crates/daylight-core/Cargo.toml --offline --locked --example habits
```

Tests use synthetic documents, fault-injected storage and owned temporary
directories. The `filesystem` feature includes the real native I/O tests; the
portable build also checks with `--no-default-features`. Core-only slices proceed
through automated checks; human smokes will be batched around useful client
features. The example is optional and does not require acceptance.

`themes::resolve_active` shares active.json name/mode/accent and readable roles.
DayMob maps these onto Compose, bundles Plex fonts and follows a separately granted
theme folder, retaining a labelled last-valid cache. Direct YAML scheme import and
the full theme acceptance matrix remain pending.

The delivered client wires explicit lifecycle maintenance and verified commands,
and John accepted the first phone smoke batch. Detailed provider edge cases,
ergonomics/accessibility coverage and phone performance measurements remain open. Explicit rename, durable recovery UI/retention, persistent
indexing/load priority, richer editors and DayGUI remain pending.
