# DayLight Android bridge

JNI transport for the canonical `daylight-core` engine. DayMob's Kotlin source
lives at `/home/john/repos/DayMob`; the core is never copied into that project.

The first spike chose three JNI entry points (`open`, `call`, `close`) and protocol
version 1, packaged with the matching Kotlin source and native binary. There is no
JNA/UniFFI runtime. The boundary is explicit JSON, with Base64 for exact storage
bytes. Kotlin renders Rust results; it contains no recurrence/grouping/habit or
save-verification implementation. This is a paired internal interface, not a
public compatibility commitment.

`NativeCore.open(StorageCallbacks)` retains a JVM global reference to an
application-owned callback. Positive integer handles index an Arc-backed engine
registry. A call clones its engine before releasing the registry lock; closing a
handle blocks future lookup while retaining in-flight operations. Storage calls
attach to the JVM and release local references in bounded frames. Callbacks must
never reenter the engine or wait for the main thread. JNI panics become structured
errors; unexpected Java callback exceptions are cleared/reported so later calls
can proceed. Kotlin's normal callback errors include full stack traces.

All calls run on DayMob's process-owned worker. Activity rotation detaches only a
view observer. Folder changes close the old session on that worker. App/process
termination drops session-only undo, aliases and failed-create guards, as the core
contract states.

Engine operations currently exposed: hello, refresh, snapshot, document, detail, execute
(complete, append time, log-and-finish, numeric habit value/clear, restart-safe
check-habit toggle, plain body edit, move, restore), undo,
basic task/habit capture and explicit current-day maintenance. `theme` is stateless
and resolves active.json through the core before a vault is opened. Its optional
`format: yaml` additionally decodes Base16/Gogh with `label` and optional explicit
`mode: light|dark`; missing format retains the active-v1 behavior. Success/warning
and their paired text roles are additive response fields. Three Rust protocol
tests cover the new import path, option errors, and legacy active requests. See
[the theme contract](../daylight-core/THEMES.md). This new backend is not in the
accepted DayMob 0.2 APK, but it is included in the subsequent 0.3 phone candidate. Rich metadata
and recurrence editors remain deferred; plain notes use the source-preserving body edit.
Snapshot's optional `habit_day` is independent of task `day`; detail accepts
`log_day` and returns its logged minutes plus body/document info. These are
backward-compatible protocol-1 additions, paired with DayMob 0.2.
DayMob 0.3 additionally sends raw capture `labels` (tags, +projects, @contexts),
optional due dates and explicit label arrays; Rust owns splitting and de-duplication.
Creation and `edit_habit` accept unit and a nullable integer weekly target 1–7.
`edit_habit` uses `habit_kind` for check/target/limit and preserves recorded data.
Habit snapshots expose `target_days_per_week`; seven normalizes to daily/null.
Metadata drafts retain their original document revision rather than silently
adopting a later refresh. Capture reuse retains body/contexts/history and merges
supplied tags/projects, as the core contract specifies.

The callback implements list/read/backup/read-backup/replace/create. Its response
distinguishes I/O failure, source change, existing name and partially allocated
creation. Provider-renamed IDs/names are returned to Rust. Permission errors are
never treated as missing files. SAF overwrite remains recoverable rather than
transactional; a local receipt certifies readback rather than Syncthing delivery.

Build, host JNI tests, APK signing and 16 KB checks run together:

```sh
nix develop path:/home/john/repos/DayMob -c bash /home/john/repos/DayMob/release-apk.sh --inside-nix
```

The Nix shell follows ferritor's Rust-overlay shape and dayshade's shared SDK/JDK
pattern. Rust 1.95.0 includes the arm64 Android standard library; the linker is the
shared NDK 27.2 compiler at API 26. Release linking requests 16 KB pages. The
packager verifies every native library, including Compose's transitive helper,
for ELF and uncompressed ZIP 16 KB alignment. Host JNI tests use the same source
revision with the desktop debug library; Android packages the arm64 release library.
Gradle's test inputs include the host native binary, so it cannot reuse a test
result after that binary changes. `source-sha256:` identifies the exact dirty core
and bridge sources/lockfiles without requiring a commit.

Fifteen JVM tests exercise real native calls and storage callbacks: exact
load/complete/save/undo, stale sources, partial writes/recovery, actual provider
names and Unicode requests, version/closed-handle/Java-error handling, in-flight
close, stateless theme resolution, numeric absence/zero/clear, restart-safe check
uncompletion, independent backfill dates, repeated selected-day logs, Unicode
notes preservation, and known capture without rescanning a 1,001-file repertoire. These tests
also cover richer capture/reuse, history-preserving habit settings across restart,
stale revisions and invalid weekly targets refusing all writes. The four separate
clock/display JVM regressions retain gesture and numeric-display coverage. These tests
use disposable filesystem callbacks, not a real Android DocumentsProvider. John accepted the initial phone round-trip batch on 2026-11-24 (“Smokes clear”).
Detailed provider/grant/lifecycle/accessibility checks remain follow-up items in `~/syncthing/DayMob/DayMob-smoke-tests.md`.
