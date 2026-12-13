# DayLight terminal UI and headless CLI

This binary uses the shared `daylight-core`/`daylight-protocol` engine. It stores
one task per Markdown file, including subtasks. It does not serialize YAML itself.

Run the interactive view from this directory:

```sh
nix develop -c cargo run
```

In the containing DayLight repository, use:

```sh
nix develop path:/home/john/repos/DayLight -c cargo run --manifest-path crates/day-tui/Cargo.toml
```

`f` opens Floats; Right/Left expands/collapses task children. Subtasks start
collapsed. `A` adds a subtask under the selected task. `+` on a task row opens its parent
chooser; `+` at a word boundary in add/edit Title or Labels opens the same chooser.
Search any words in a parent title, choose with Up/Down and Enter, then Enter in the
form saves. Choose **No parent** to detach. Esc backs out without saving. The chooser
excludes habits, the task itself and its descendants. Recent/frequent parent choices
rank first using a disposable per-vault cache; current completion/time activity seeds
the first-use order. `+parent` replaces interactive `+project` capture; existing project
metadata remains editable/preserved and CLI project flags still work. `C++` inside a
word stays literal. Habits keep `+` as increment. The scheduling choices are
Today, Tomorrow, Date Picker, Float, Yesterday. Arbitrary past dates are valid.
`--float-panel` starts the interactive UI with the float drawer open.

Task groups and Floats show only matching task occurrences and their ancestors.
A child scheduled today stays reachable in Now even when its parent is scheduled
later. Expanding that parent shows only the children in the current group or pool.
Recurring children attach to the matching parent occurrence when available;
other occurrences stay reachable under the first available parent. Disclosure
and cursor position are independent for each section and occurrence. `A` inherits
the selected parent's effective date, float status, projects and contexts.

## Headless use by agents

### Current parity with manual use

Dedicated flags cover day/document reads, task and subtask creation, metadata/body
edits, rename, parent assignment/detachment, floating, day/instance moves, time
logging, completion and reopening. Recurrence has a creation flag.

Delete, changing/removing an existing recurrence, habit creation/configuration/
values/statistics, calendar range queries, and exact raw-Markdown replacement
are available through `--request` but have no dedicated flags yet. App settings,
calendar account/feed setup and editor tools have no equivalent in this CLI.
Undo belongs to the engine session and does not survive separate invocations.

### Output and invocation

Any headless action exits without opening a terminal UI. Successful commands
write one JSON protocol envelope to stdout and exit zero. Parse `result` only
after checking `ok`. Invalid flags, bad dates, missing documents and engine save
failures go to stderr and exit nonzero; they do not produce success JSON on
stdout. `--json` is accepted for explicitness; headless output is always JSON.
`--help` lists all flags without accessing the vault.

The vault is selected by `--vault DIR`, then `DAYLIGHT_TASKS_DIR`, then
`~/syncthing/DayLight/Tasks`. Quote titles and IDs with spaces. IDs returned by
`result.rows[].id` or `result.document.id` are document filenames including `.md`,
not titles or list positions. New subtasks use `parentId: Parent task.md` in their
own files. Parent/child completion, scheduling and time remain independent.
Renaming a parent updates its children's references.

In the examples below `day-tui` means the built binary. From a source checkout,
`nix develop -c cargo run -- --list` is the equivalent of `day-tui --list`.

### Read a day, floats, or a whole document

```sh
day-tui --list --day 2026-12-10
day-tui --day 2026-12-09
day-tui --list --float
day-tui --float
day-tui --document 'Codex task.md'
```

`--list` returns the engine's grouped day snapshot: `rows` include `group`
(`Now`, `Past`, `Upcoming`, `Wrapped`), `parent_id`, occurrence `instance_date`,
`floating`, `completed` and logged `minutes`. It also contains habits, issues and
`total_minutes`. These reads never run recurrence maintenance or edit task
Markdown. `--document` returns the raw Markdown and body.

The response shape is:

```json
{"version":1,"ok":true,"result":{"day":"2026-12-10","rows":[{"id":"Codex task.md","parent_id":null,"group":"Now","floating":false}]}}
```

That example abbreviates the snapshot; real rows include the other engine fields.

### Add tasks and subtasks

```sh
day-tui --add 'Codex task' --day 2026-12-10
day-tui --add 'codex subtask a' --parent 'Codex task.md' --day 2026-12-10
day-tui --add 'Later' --float --body 'Notes for later' --project Home
```

Add defaults `scheduled` to `--day`, or today when omitted. `--scheduled DATE`
overrides that default. `--float` adds a float without a default scheduled date;
explicitly supplied scheduled/due dates remain stored. The engine reuses an
existing one-off with the same title rather than creating a duplicate, preserving
its history/body and merging labels. Recurring/habit title conflicts fail.
Use `--recurrence RRULE` to create a recurring task.

A capture returns its outcome and identity:

```json
{"version":1,"ok":true,"result":{"outcome":"Created","document":{"id":"Codex task.md","filename":"Codex task.md"}}}
```

The actual result also includes revision, receipt and publication status.

### Log time, complete, reopen

```sh
day-tui --log-time 'codex subtask a.md' --minutes 25 --day 2026-12-09 --note 'Review'
day-tui --complete 'codex subtask a.md' --day 2026-12-09
day-tui --incomplete 'codex subtask a.md' --day 2026-12-09
```

Minutes must be positive whole numbers. `--day` defaults to today. For recurring
completion, supply the occurrence's original `instance_date`. Logging and
completion are separate actions so logging alone does not finish a task.

### Edit supplied fields or move a task

```sh
day-tui --edit 'codex subtask a.md' --body 'Revised notes' --priority high
day-tui --edit 'codex subtask a.md' --title 'Review changes'
day-tui --edit 'Review changes.md' --parent 'Codex task.md' --due 2026-12-12
day-tui --move 'Review changes.md' --to 2026-12-08
day-tui --move 'Review changes.md' --float
day-tui --move 'Weekly review.md' --instance 2026-12-10 --to 2026-12-09
```

`--move --to` explicitly assigns a day and reopens float/done/cancelled work.
For recurring work, `--instance` moves that occurrence; omit it for the engine's
series scheduling operation. `--move --float` floats the entire task and retains
its dates; it cannot be combined with `--instance`.

`--edit` changes only supplied fields. In particular, `--edit --scheduled DATE`
retains float status unless `--open` is also given. Editable fields are
`--scheduled`, `--due`, `--parent`, `--float`/`--open`, `--body`, `--priority`,
`--title`, and the label flags below. `--scheduled none`, `--due none`, and
`--parent none` clear those fields. An empty quoted body clears body text.

Repeat `--tag`, `--project`, and `--context` for multiple values; an edited label
list replaces only that list. `--labels 'tag +project @context'` replaces all three
label lists together on edit, including empty groups. Creation merges supplied
labels. The engine retains the `task`/`habit` role tag.

A combined rename plus edit performs two verified writes. If the later edit
fails, stderr identifies the new filename; the completed rename remains. Dates,
flags and priority are validated before writing. Other engine failures may have
a verified receipt or `write_may_have_occurred` details; read the document before
retrying a non-idempotent action such as appending time.

### Direct protocol escape hatch

```sh
day-tui --request '{"op":"apply","id":"Review changes.md","command":{"kind":"edit","projects":[]}}'
```

`--request` accepts one JSON object with `op`. Version, today's date and timestamp
are supplied unless explicitly present. The engine's existing protocol remains
authoritative for validation, unknown-field preservation, fresh-byte checks,
verified recovery copies and semantic retries. It is not a shell evaluator.
