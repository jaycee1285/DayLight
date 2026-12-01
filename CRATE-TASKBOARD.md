# Shared DayLight crate, DayGUI, and DayMob

Created 2026-11-23. Architecture/evidence: [shared-crate-11-23.md](shared-crate-11-23.md).

Deliver the existing day/time and habits loop through one Rust implementation, an EGui desktop client, and a Kotlin/Compose Android client. Markdown/YAML files remain authoritative and Syncthing moves them between devices. The rich Markdown editor stays outside this acceptance slice.

Status: **DayMob 0.2 daily-flow presentation accepted, 2026-11-26**, following the first phone bridge smoke on 2026-11-24. John reports “Smokes clear” for the delivered DayMob build and its install/load, complete/undo, repeated-log and recorded-zero handoff. The shared engine/JNI/SAF loop has a human receipt. Deferred features and the detailed stress/accessibility/performance matrix remain visible below; DayGUI remains planned.

Human smoke cadence (John, 2026-11-23): batch roughly two or three useful slices into one runnable client check. Pure backend slices use automated verification and continue without waiting for human acceptance. Keep phone/desktop interaction checks pending until there is something useful to experience; terminal examples are optional diagnostics. The first useful human batch is the day/time and habits loop in a client, with theming alongside it when available.

| Location | Responsibility | Status |
| --- | --- | --- |
| `~/repos/DayLight/crates/daylight-core/` | Canonical Rust rules, fixtures, commands, persistence, projections and themes | Engine/capture/maintenance plus active/YAML theme roles implemented; 196 Rust tests pass. Paired JNI bridge lives at `crates/daylight-android/`. |
| `~/repos/DayGUI/` | EGui desktop app; direct crate dependency; filesystem adapter and desktop integration | Planned |
| `~/repos/DayMob/` | Kotlin/Compose shell, paired JNI transport, SAF adapter and lifecycle | **Paused 2026-11-28**: Tauri DayLight is the Android client via option B. First arm64 APK delivered at `~/syncthing/DayMob/DayMob.apk`; 15 real JVM/JNI tests plus 4 gesture/display tests pass in v3 candidate; v2 presentation accepted (2026-11-26); current backend has 6 Rust protocol tests. |

Keep one crate source here. During local development DayGUI can use a Cargo path dependency on `../DayLight/crates/daylight-core`; DayMob's native build can target that same manifest. Distributable builds must record the exact core revision and package their own binaries. Do not vendor separate editable copies of the rules. The existing root EGui prototype and Svelte/Tauri app remain available while these clients are built.

**Build references and execution contract**

- The existing **EGui build chain is in `~/repos/ferritor`**. Read its [flake.nix](/home/john/repos/ferritor/flake.nix), [Cargo.toml](/home/john/repos/ferritor/Cargo.toml), and [release.sh](/home/john/repos/ferritor/release.sh). Its Nix shell supplies Rust and declared EGui runtime libraries; its package wraps the runtime library path. Reuse the build shape for DayGUI, with DayGUI's own dependencies and outputs. Do not run ferritor's release/upload script as a build check.
- The existing **Android build chain is in `~/repos/dayshade`**. Read its [flake.nix](/home/john/repos/dayshade/flake.nix), [root Gradle configuration](/home/john/repos/dayshade/build.gradle.kts), and [app Gradle configuration](/home/john/repos/dayshade/app/build.gradle.kts). It provides the shared SDK through the config flake, JDK 17, native-library packaging, and the phone ABI/page-size setup. Reuse that environment/build pattern for DayMob; its speech/model dependencies and direct-storage permissions are not DayMob requirements.
- Use `nix develop path:<repo> -c …` for builds and tests. Keep the same environment, architecture, build profile and artifact paths in subsequent verification. Do not compose another Android SDK or copy a reference's complete dependency set.
- Core checks use ferritor's existing Rust shell on this Linux host: `nix develop path:/home/john/repos/ferritor -c cargo test --manifest-path /home/john/repos/DayLight/crates/daylight-core/Cargo.toml --offline --locked --features filesystem`. This includes the native temporary-filesystem tests. The default core has no platform-storage dependency; check it separately with `cargo check --no-default-features` using the same manifest/environment.
- DayGUI delivery must end with one command that launches the actual built app. DayMob delivery must end with a built, signature-checked APK copied to `~/syncthing/DayMob/DayMob.apk`, with phone-only checks recorded beside it. No ADB/logcat loop.
- `~/.agents/skills/page/SKILL.md` was read at John's request. **Page was not invoked; no worker was launched.** Future delegation is a separate action, and must retain this board's scope, build references and existing dirty work.

**Rules shared by all three workstreams**

- Share the final day/habit projections and semantic commands, not just filesystem calls. Clients render snapshots and send commands; they do not independently calculate grouping, completion, statistics or mutation patches.
- Keep Rust independent of Tauri, EGui, Compose, GTK and Android runtime APIs. Platform adapters provide storage primitives and lifecycle triggers. A small Android bindings crate may live beside the core when needed.
- Preserve unknown YAML fields, untouched source spans and Markdown bodies. Distinguish Keep, Set and Remove. Clearing an optional value removes its key; a numeric zero remains data.
- One-off re-adds and moves preserve completion/time/habit history. Moving a resolved recurring occurrence explicitly reopens only that occurrence, retaining every other completion/skip and its rule. Undo restores the condition the operation removed, under a freshness check, without overwriting unrelated edits.
- Opening, refreshing or navigating a view does not write task documents. Disposable caches may update separately. Recurrence maintenance must have an explicit contract; do not materialize a historical backlog as a side effect of viewing it.
- Keep original occurrence date, moved display date, selected date, local today and entry timestamp distinct. No UTC-midnight conversion for calendar dates.
- Keep one process-local mutation queue, content-based freshness checks, recoverable writes, verified readback and visible errors. A local save does not certify Syncthing delivery or cross-process atomicity.
- Recency affects load priority, never visibility. Existing conflict copies remain excluded and recoverable through the hygiene workflow; no CRDT or automatic conflict merge is required.
- Follow `themes/active.json` and the reverse-J/IBM Plex baseline. Clients consume the selection; Fokus is the publisher. (base16changer stopped writing it 2026-11-26: desktop and phone keep separate modes on purpose, desktop often light for office hours, phone often dark. So a laptop DayLight following active.json follows the phone, not the desktop theme.) Do not add a new view/button merely to expose implementation machinery.
- Use disposable fixtures/copies for mutation testing. Live-vault inspection remains read-only until the complete round trip has passed and John chooses to use it.

**Android shell and design sources — clarified 2026-11-24**

John identified the existing all-Kotlin client at `~/repos/day-kot` as the shell source. DayMob remains the intended Rust-backed Android destination; do not rebuild its platform plumbing from scratch or carry over a second implementation of the domain rules. The current Day-Kot design is not the acceptance standard.

- Placement/type/theme authority: the restored [reverse-j-ui/SKILL.md](/home/john/.agents/skills/reverse-j-ui/SKILL.md), read 2026-11-24. [flownoter/DESIGN.md](/home/john/repos/flownoter/DESIGN.md) is its worked example; the [flownotes-scanner handoff](/home/john/repos/flownotes-scanner/HANDOFF-2026-11-17-seams-and-theme.md:288) is historical context. The restored skill supersedes the interim reconstruction. Treat flownoter's graph-specific composition as its own surface, not a DayMob screen template.
- Phone placement: top approximately **25.5% of the viewport is read-only**; no tappable header/date/menu above that line. Primary controls belong in the **right third, centered vertically**, following the reverse-J thumb path. The bottom-right hook is the palm pivot, not the action target; the same right-middle placement serves two-handed use. Keep empty space when it serves reach; do not fill it to make the screen conventional. Check system bars/insets and font scaling on the phone rather than turning the 234/916 reference into a fixed pixel spacer.
- Desktop reference: read-only band approximately **12.75%**, with controls below it and right-aligned. App shortcuts supplement the placement rules.
- Bundle **IBM Plex Sans for UI, Serif for prose, Mono for numbers/code**. Follow synced `themes/active.json`, with explicit accent then base0D; display theme identity as text. Light/dark follows **`mode`**, not inferred palette luminance or system dark. The proposed `~/.config/theme-device.toml` is not an implemented dependency. A local theme picker is not the synced-theme implementation. Do not import flownoter's graph vocabulary into the tracker.
- Before adding controls, verify both below-line and right-middle placement. Follow the skill's shortcut/John-review rule for exceptions, and show proposed new views/buttons on a canvas or screenshots before adding them. The current shell is reuse evidence, not blanket approval of its controls or placement.

Inspected source seams (code, not only the older README/taskboard):

| Day-Kot source | Carry forward | Replace/adapt for DayMob |
| --- | --- | --- |
| `MainActivity.kt` | Persisted folder picker/grants, safe-drawing insets, background I/O, foreground/date hooks, on-screen diagnostic presentation | Render Rust snapshots and send typed commands; move header actions below the touch line; use engine-owned operations instead of activity-scoped save authority. Existing optimistic previews must remain visibly pending until verified. |
| `Sheets.kt` and detail/habit composables | Task/habit/recurrence forms, log-date controls, move/restore and right-edge sheet mechanics | Forms submit core commands/drafts rather than Kotlin-produced YAML/field patches; align all interactive surfaces to the restored reverse-J contract. Accepted interactions are references; current geometry is not acceptance. |
| `Vault.kt` | SAF listing/read/write primitives, persisted URI handling, backup verification, provider-aware identity and visible errors | Implement the Rust storage callback contract. Retain partial creates instead of delete-on-failure; honor returned URI/name after provider renames; keep possible-write/recovery details. Remove recurrence writes from `load()` and route maintenance through an explicit engine operation. |
| `Themes.kt`, `Palette.kt` | Native system-bar/window treatment and mapping palette roles onto Compose surfaces | Feed shared resolved theme roles, synced selection and bundled Plex typography; retain no independent theme interpretation. |
| `Domain.kt`, `Document.kt`, `Create.kt`, `VaultIndex.kt` | Behavior fixtures and regression evidence | Rust owns parsing, recurrence, projection, semantic patches, naming and indexing. Metadata-only caching currently misses same-size/unchanged-mtime edits; do not carry that assumption into the shared index. |

Day-Kot's taskboard records both accepted CRUD feedback and later unresolved phone visibility/layout regressions. Preserve those cases as regression evidence; do not call the whole shell human-accepted. Its release script is an additional working Kotlin build/signature-check reference; dayshade remains the native-library packaging/build reference.

**C — Shared crate and tests**

- [x] C0: Establish the intended crate/client locations, source references, build references and acceptance boundary in this board.
- [x] C1: Create a standalone `daylight-core` library under `crates/`, with a documented native test command, small non-personal fixtures and no GUI dependency. Keep it independent of the existing root Cargo package initially. Delivered with its own lockfile, integration tests and read-only example.
- [x] C2: Extract pure habit daily state and statistics with tests: check/target/limit, absent versus zero, numeric entries as truth, backfill dates, DTSTART clipping, week/month/all-time ranges, weekly target scaling, aggregate mean and semantic thresholds. Preserve the current Svelte denominator policy. Implemented in `src/habits.rs`; document-backed habit snapshots now use `src/day.rs` and the shared recurrence parser. Client integration remains pending.
- [x] C3: Establish the shared document representation and targeted patcher. Implemented in `src/document.rs` with 17 tests for unknown fields, comments outside edited spans, body bytes, BOM/CRLF, bare keys, quoted dates/keys, block scalars, Unicode and Remove semantics. Uses the locally available `yaml-rust2` 0.8.1 backend; reparses and compares intended values. Flow/indented root mappings are read-only for field changes; unsafe alias edits fail, with no whole-document serialization fallback. This is an in-memory representation, not a filesystem commit.
- [x] C4: Resolve backend implementation disagreements in fixtures. Delivered history-preserving one-off reuse/moves, exact inverse undo, float/date retention, original occurrence identity, override-target duplicate suppression, skipped-start-day behavior, explicit requested-day materialization and independent log/completion dates. Up to 32 user actions per document have ordered session-only verified undo; changed bytes/identity or invalidation clear it. `maintain_today` defines the lifecycle contract: caller supplies current local day on open/resume/date rollover, each file commits independently, no missed-day backlog is invented, failures are retryable. Maintenance changes clear strict undo; no-op maintenance preserves it. See [BEHAVIOR.md](crates/daylight-core/BEHAVIOR.md). Client hook wiring and John's interaction acceptance remain pending; fixtures do not substitute for that feedback.
- [x] C5: Extract recurrence and day projection. Implemented `src/recurrence.rs` and `src/day.rs`: the existing daily/weekly/monthly/yearly dialect, calendar arithmetic, read-only selected-day projection, stable row/completion identity, all attention groups, complete Wrapped repertoire, deterministic ordering, unique-document totals and isolated issues. Existing unresolved dates stay; only the selected day is projected. Explicit recurrence windows have no silent 5,000-day truncation. Covered by 11 recurrence tests, 21 day/habit-snapshot tests and integrated workflow regressions. Engine loading is now implemented; persistent indexing/load priority and clients remain pending.
- [x] C6: Implement semantic preparation needed by these surfaces. Delivered task/habit builders, typed Keep/Set/Clear metadata/body edits, habit settings, recurrence changes, complete/undo, reuse, time append, numeric backfill, move/restore, combined Log & Finish and explicit `MaterializeDay`. One undo token covers combined log/finish; its two calendar dates are explicit. Covered by 14 command, 12 workflow and 13 creation/edit tests. Numeric backfill retains compatibility ledgers; edits retain source/body data through the patcher. Preparation is pure; engine orchestrates verified updates/undo, full-repertoire create-or-reuse and habit creation. Explicit rename remains pending.
- [ ] C7: Define storage capabilities and verified commit policy. **Backend implemented:** `src/storage.rs` sequences exact-byte freshness, backup/readback verification, replacement and final readback; structured receipts/errors retain timings, fingerprints, recovery handles and possible-write state. `filesystem` enables native private recovery copies, exclusive creation, staged replacement, permission preservation and syncing. Engine serializes refresh/commands/undo/capture/maintenance/queries and publishes command content after verification. Stale/uncertain sources require reload. Creation uses actual logical/storage IDs and filename; later listings must agree. A verified create with a publication collision returns its committed receipt plus warning, never a misleading failed-save result. Partial creates stay retained; duplicate retries are blocked until exact reconciliation or confirmed removal through the opaque ID, including extensionless objects absent from normal listings. Covered by 14 storage-policy, 37 engine and 8 real filesystem tests. **Android callbacks are now implemented/compiled in DayMob; the first real phone round trip is now accepted; the detailed provider stress matrix remains open. Remaining:** persistent recovery UI/retention and cache-failure handling when a persistent cache is added. No cross-process CAS or Syncthing-delivery guarantee.
- [ ] C8: Extract content-hash indexing and cache invalidation. **In-memory baseline implemented:** refresh reads eligible file contents and reuses parsed trees only on exact bytes/identity; no mtime/size shortcuts. Tests cover same-size edits, conflict copies, duplicate identities, rename/delete and malformed/unreadable inputs. Cold/missing/unavailable capture matches refresh the complete repertoire before allocation; known ready one-offs reuse the loaded repertoire and verify exact bytes at commit, closing cold-load/case-only reuse gaps without a vault scan on every known capture. Non-one-off, ambiguous or unreadable collisions are explicit errors, with no automatic suffix forks. Session provider-name aliases prevent repeated requests from duplicating a renamed creation; clients must adopt returned names across restart. Old future-scheduled documents remain visible. **Remaining:** persistent disposable index, in-file-recency load priority and malformed-cache recovery.
- [x] C9: Share theme decoding/resolution for active JSON and supported YAML. **Core complete 2026-11-26:** pure `decode_active` / `decode_yaml` palettes and `resolve_active` / `resolve_yaml` roles support nested/classic Base16 and Gogh, mixed slot case, exact scalar hex spelling, declared/fallback explicit mode, exact accent, retained ANSI brights, CIELAB-derived Gogh slots with gamut clamping, and readable green/orange roles/paired text. Existing active-v1 callers and valid legacy ANSI-only palettes remain supported; malformed present colors fail. 23 new core fixtures/tests and three Rust JNI-protocol tests cover the contract. Stateless protocol-1 `theme` supports optional `format: yaml`, label and caller mode without a vault. All 156 top-level synced YAML themes pass a read-only probe with an explicit fallback mode. See [THEMES.md](crates/daylight-core/THEMES.md). **The 0.3 phone candidate now packages this backend. Client import controls and consuming additive status roles remain follow-up work; accepted 0.2 remains a historical baseline.**
- [ ] C10: Expose snapshots, revisions and structured diagnostics. **Partial:** engine snapshots retain global/per-document revisions, readiness/undo, load/projection/creation issues, publication warnings, read/reuse/parse/recovery counters and timings. JNI exposes these plus command receipts, phase failures, hashes, actual IDs/recovery locations and a `source-sha256:` core/bridge identity. DayMob shows status/failures and copies the full report, including startup failures. Finer parse/project timing, core subscriptions and phone performance/observability acceptance remain pending.
- [x] C11: Prove the Kotlin boundary. **Implemented and first phone smoke accepted:** selected smaller JNI transport at `crates/daylight-android`, paired with DayMob protocol 1 (`open`, `call`, `close`), pinned jni 0.21.1 and exact native-source fingerprint. Metadata/errors use explicit JSON; file bytes use Base64. Arc-backed handles retain in-flight operations after close; callback local/global reference and worker lifetime are documented. Eight real JVM/JNI tests cover load → command → verified save → snapshot/undo, stale/partial writes, provider names, Unicode, Java exceptions, handle closure, theme and numeric absence/zero. John’s “Smokes clear” closes the initial phone round-trip proof. The detailed provider/lifecycle stress matrix remains M3/M7 work.

Source seams: `src/lib/storage/frontmatter.ts`, `src/lib/stores/markdown-store.svelte.ts`, `src/lib/services/{ViewService,RecurringInstanceService}.ts`, `src-tauri/src/{tasks,task_index}.rs`, `src/lib/base16-theme.ts`, and day-kot's `Document.kt`, `Domain.kt`, `Vault.kt`, `VaultIndex.kt`. The root `src/task_store.rs` is useful reference code but lacks current float/null/numeric-goal compatibility and is not the canonical new model.

**G — DayGUI at `~/repos/DayGUI`**

- [ ] G1: Create the EGui app using ferritor's build/runtime-library pattern and a direct dependency on the core. Set DayGUI's own manifest, lockfile, Nix inputs, local run command and package output. Reuse relevant pieces of DayLight's prototype, not its placeholder behavior or old TaskNotes default path.
- [ ] G2: Integrate the tested core `filesystem` adapter and explicit vault/theme-root configuration. Load off the UI thread, deliver immutable snapshots and request repaint when a result arrives. View rendering must never issue repeated writes. Native primitives are implemented; desktop engine/UI integration remains pending.
- [ ] G3: Deliver day view with reachable full groups, selected-date navigation, create/reuse, complete/undo and move. Row keys retain original occurrence identity. No grouping calculations live in the GUI.
- [ ] G4: Deliver the time loop: radial ClockDrag, five-minute gesture increments, chosen log day, repeated sessions, Log & Finish and shared day totals. Preserve the cheap capture interaction.
- [ ] G5: Deliver habits with Today/Yesterday/backfill, numeric/check interactions, shared statistics and range selection. Render core results rather than porting formulas again.
- [ ] G6: Map shared theme roles to EGui, bundle IBM Plex roles, follow synced theme on foreground, preserve first-paint cache and reverse-J placement. Verify light/dark, scaling, keyboard focus, clipboard/IME and accessibility on the actual desktop.
- [ ] G7: Deliver a launchable local build and record John's smoke results: complete/undo, move/restore, log twice/backdate, numeric zero, habit stats, external-edit refresh and theme change. A build is ready for review; accepted requires his response.

**M — DayMob at `~/repos/DayMob`**

- [x] M1: Establish DayMob’s own Compose/platform project at `~/repos/DayMob`, adapted from Day-Kot’s interaction/SAF patterns with separate `dev.daymob` identity/settings. Own Nix shell reuses the shared config SDK/JDK and ferritor Rust-overlay shape. IBM Plex, explicit-mode theme mapping, read-only touch line and right-middle controls are implemented. DayMob 0.2 presentation is accepted as shown (2026-11-26); detailed phone checks remain under M6.
- [x] M2: Build/package the canonical Rust bridge for arm64-v8a/API 26, with matched protocol-1 Kotlin source and native source fingerprint. Rust 1.95.0, NDK 27.2, JDK 17, own lockfiles and reproducible `release-apk.sh`. Both packaged libraries (`libdaylight_android.so`, Compose graphics helper) pass 16 KB ELF and uncompressed APK alignment; debug v2 signature and zipalign verified. Actual phone native startup remains M4.
- [ ] M3: **Implemented, phone smoke pending:** separate persisted SAF grants for Tasks/themes; complete document listing, exact-byte reads, recovery copies, final source recheck, recoverable overwrite and provider-aware creation. Returned rename URIs/names are adopted; partial creates are retained. No Kotlin reconciliation writes, YAML patching or domain calculations remain in this client. Real provider/grant revocation/rename/recovery behavior must be checked on the phone.
- [x] M4: Prove the initial real phone binding/storage round trip. **Accepted 2026-11-24:** John reports “Smokes clear” for the delivered phone batch. Status, phase receipts/counters, hashes, source revision, recoveries and copied stack traces are exposed. Desktop load → complete → verified save → exact undo was 17 ms latest (observed 6–33 ms). No phone timings were supplied; performance measurements remain I5.
- [ ] M5: **Version 0.2 presentation accepted 2026-11-26; 0.3 capture additions ready for phone check.** Full list area, tappable 68dp grouped rows, Wrapped completed/quiet repertoire, logging-first compact sheet with ClockDrag (5-minute steps, 0–480), selected-date logged readout, Today/Yesterday/calendar, repeated Log/Log & Finish, completion, arbitrary move/restore and plain notes. Log/completion keep the sheet open; verified move/restore close it. Version 0.3 adds dated/Someday capture, combined tags/+projects/@contexts, visible row labels and capture completion across rotation, with case-only reuse retaining history/body/contexts. Broader task metadata and recurrence-rule editing remain deferred. The first bridge batch remains accepted separately.
- [ ] M6: **Version 0.2 presentation accepted 2026-11-26; detailed ergonomic/accessibility checks remain open.** Inline numeric entry/keyboard Done, explicit blank clear versus zero, check uncompletion across restart, independent habit backfill/task day/stats range, direct Week/Month/All and quick dates, synced active.json/Plex and Compose date picker. Actual light/dark render, keyboard/insets/scaling/TalkBack and repeated right-hand use remain open. Existing bottom navigation is retained from Day-Kot; John accepted the shown presentation without requested changes on 2026-11-26. Version 0.3 adds habit unit and weekly target (1–7) in creation/settings, reached by title tap/long-press; numeric recording stays separate. Edits retain histories and use the pinned draft revision. Direct YAML scheme import remains deferred.
- [ ] M7: **Implemented hooks, device verification pending:** process-owned single worker/native session, activity observer detach/reattach, persisted grants, foreground and queued local-date-rollover maintenance, retained in-flight saves after screen dismissal, labelled theme/cache failure. Process restart reloads source and discards session undo. Version 0.3 pins habit-editor source revisions and process-owned selection, retains fields via saveable state, and token-matches capture/editor completion. Dirty-form process death, sustained lifecycle stress and actual rotation/background behavior remain acceptance work.
- [x] M8: Delivered `~/syncthing/DayMob/DayMob.apk`, six synthetic Tasks, receipt/hash and `DayMob-smoke-tests.md`; staged/project/synced APK hashes match. **John accepted the first phone batch on 2026-11-24: “Smokes clear.”** Smoke records retain that receipt, desktop baselines and unitemized follow-up checks. Future delivery must preserve edits in the synthetic vault.

**Integration and exit criteria**

- [ ] I1: Same non-personal vault, selected day and theme produce equivalent day rows, occurrence IDs, totals, habit states/statistics and palette roles in both clients.
- [ ] I2: Each client writes fixtures the other reads without unrelated byte/field loss. Exercise history-preserving reuse, inverse undo, backdated sessions, moved occurrences and absent/zero limit habits.
- [ ] I3: External edits from an editor/dayshade invalidate snapshots; stale saves fail visibly and preserve recoverable data. Do not treat simultaneous two-device use as solved by a process-local queue.
- [ ] I4: Retain the existing editor/external-editor path during this slice. Managed task saves must adopt the preservation boundary before new fields can safely depend on it. Calendar/planner/report/search rewrites are deferred; their data must survive writes.
- [ ] I5: Capture desktop and phone cold/warm load, date navigation and one-file save timings. Report measured build/device/profile/core revision rather than promises about Rust performance.
- [ ] I6: Retire duplicate calculations only after their replacement surfaces pass the shared fixtures and John's smoke. Document older APK/dayshade compatibility obligations and the exact core revision in each delivered client.

**B — Tauri DayLight onto the crate (option B; owner: this Claude session, started 2026-11-28)**

John handed over the whole switch. One JSON protocol serves every client (Tauri now, DayMob paused, day-tui later). Resume from the first unchecked item. Each step lands with its tests passing.

- [x] B1 (2026-11-28; 6 protocol tests and Clippy pass; android bridge compiles against it): Extract `crates/daylight-android/src/protocol.rs` into a pure `crates/daylight-protocol` crate (core + serde_json, no JNI). `daylight-android` depends on it unchanged, and its tests still pass.
- [x] B2 (2026-11-28; 201 core and 10 protocol tests, Clippy, no-default-features build): Core additions:
  - `Delete`: a `delete` storage method, default `Unsupported`, implemented for the filesystem. Freshness is checked, and no undo is kept.
  - Durable `Uncomplete`, so a task can be reopened after a restart.
  - Explicit rename.
  - Raw replace for editor saves: the user's own bytes, freshness-checked, must parse.
  - `cancelled` projects to Wrapped.
  - The protocol exposes `set_recurrence`, `edit` (every TaskEdit field), `uncomplete`, `delete`, `rename`, `replace_raw` and the time-entry note.
- [x] B3 (2026-11-28; `src-tauri/src/engine_bridge.rs` and `src/lib/core/client.ts`; recovery copies pruned after 7 days on open): Tauri: path dependency on `daylight-core` (filesystem feature) and `daylight-protocol`. A managed `Engine<FilesystemStorage>` is opened per tasks dir, behind `core_open` and `core_call`. The TypeScript client lives in `src/lib/core/`.
- [x] B4 (2026-11-28; svelte-check clean, 197 TS tests pass):
  - First-launch simulation on a copy of the live vault: refresh 84 ms; `maintain_today` 154 ms over 1,128 documents; it replaced 14 recurring files.
  - Each of those diffs is only `active_instances: + today` and `dateModified`; every other byte is unchanged.
  - Failed saves show a dismissible banner from `markdownStore.saveError`, placed right-middle.
  - Original plan for B4: Every store mutation goes through `core_call`. After success, `taskFiles` is re-read from `document`.raw and parsed for display only. Remove TypeScript writes: `saveTaskFile`, `serializeMarkdown` writes, rename/delete, the editor's task-file save. `processAndSaveRecurring` is replaced by `maintain_today` on load and at midnight.
- [x] B5 Today + Habits (2026-11-28):
  - What moved to the engine: `groupedView`, the habits page states and stats, `HabitRow` completion and the day total now come from the engine `snapshot`. TypeScript grouping is first-paint-only fallback.
  - Live-vault parity on a copy, today: all 1,131 non-habit rows are identical in group and occurrence identity between the engine and the old TypeScript grouping. Order within a group is now the engine's.
- [x] B5b (2026-11-28): Calendar via the crate.
  - Code: `day::project_calendar`, `Engine::calendar` and the protocol `calendar` op, capped at 62 days. Week and month views use it; the planner time grid stays a read-only TypeScript layout.
  - Rules: rule dates from today on. Before today only history shows (completed, materialized, move targets); no invented missed days. Moves show on their target with the original identity. Skips are hidden. The page hides completed entries, as the old calendar did.
  - Live parity, Oct 26 – Dec 6, on a vault copy: past days match the old calendar except where the old code was wrong:
    - Pay Brightspeed 70 on 11-09: that occurrence was moved to 11-10.
    - ferrinode on 11-26: it was already completed.
    - Backup attempt on 11-01: a missed past Sunday the old code showed only because the task had no pending occurrence.
  - Future: the engine adds 75 rule days (CHB, GSC Check and others) that the old code dropped by returning early for any task with a pending occurrence.
  - `getTasksInDateRange`, which has the UTC off-by-one, turned out to be unused.
- Original B5 plan: Projections from the crate:
  - Today groups and order, and day totals, from the protocol `snapshot`.
  - Habits state and stats.
  - The calendar's recurrence days.
  - Remove the duplicate TypeScript calculations once these match.
- [x] B6 (2026-11-28): C12 `context.md` in the crate, plus the one-time migration script.
  - Code: `daylight_core::context` and `storage::commit_text`, served by the Tauri `context_call` command. Core now has 204 tests.
  - Targeted section edits keep the preamble, other headings and line endings.
  - Legacy `## MM-DD` headings are still read by the year rule.
  - The migration script is `examples/migrate_context.rs`. It dry-runs by default. Run on a copy of the live file, it rewrote 11 headings (06-19 → 11-19, all 2026), and every non-heading line stayed byte-identical. The live file is untouched; John runs it with `--write`.
- [x] C8 + B7 (2026-11-28, John directed doing B7 before his smoke test):
  - **First paint moved into the protocol.** `first_paint_save` / `first_paint_load` store the engine's day snapshot plus the raw files its working rows need. The cache is device-local and keyed by date and vault. Load is stateless, and a malformed cache is ignored. Covered by a protocol test, 11 tests total.
  - **The app loads through the engine:** `maintain_today` then `documents`.
  - **Removed, Tauri side:** `task_index.rs`, `tasks.rs` / `load_grouped_tasks` and `day_snapshot.rs`.
  - **Removed, TypeScript side:** the fallback grouping and the habit/day-total fallbacks; `markdown-storage.ts`'s loaders and every disk writer; the unreferenced `migration.ts`; the RecurringInstanceService writers.
  - **Not done:** a persistent parse cache. Every launch re-reads and re-parses all files in the background. That's acceptable while first paint covers it; measure on the phone (I5) before adding one.
- B7 original plan:
- [ ] B7: Remaining work:
  - Delete the unreferenced TypeScript disk writers (`markdown-storage.ts`: saveTask, deleteTask, saveAllTasks, …) and the RecurringInstanceService writers.
  - Retire the TypeScript first-paint grouping only if a crate-backed day snapshot replaces it.
  - Both wait for John's smoke test of the B build, per I6. Nothing references the writers at runtime.
- Original B6–B7 plan:
- [x] B6: C12 `context.md` in the crate, plus the one-time migration script. (Done; live migration 2026-12-01.)
- [ ] B7: Delete dead TypeScript (RecurringInstanceService writers, the serializer write path), update traverse docs, build the APK, run John's smoke test.

Out of scope for B, staying TypeScript for now: the editor's non-task files and `.ferrite` state, the search index, the conflicts page, and calendar/Google cache. Reports stay a read-only TypeScript calculation over `timeEntries`.

**day-tui at `crates/day-tui` (started 2026-11-28 as `~/repos/daylight-tui`, moved in 2026-12-01; see its TASKBOARD.md)**

- Stack: Rust, ratatui 0.30, crossterm 0.29, notify. It has a direct path dependency on `daylight-core` and `daylight-protocol` and calls `dispatch` with protocol-1 JSON, so it shares the app's contract with no domain logic of its own.
- Behaviour:
  - It never calls `maintain_today`, so opening a view never writes.
  - First paint comes from `~/.cache/daylight-tui`.
  - Colors are terminal-ANSI only.
- Part A (Sonnet, 10 tests): shell, Today, complete/move/undo/reload, first paint, file watching.
- Part B (Sonnet, 22 tests total, Clippy and release build clean): Habits, the `l`/`L` time-log stepper, terminal-ANSI theme, context line, `by MM-DD` marker.
  - The scheme accent is deferred: ANSI can't carry it, so `theme::accent()` is the single place to add a truecolor accent from `active.json`.
  - John ran it in a real terminal, 2026-11-29. Feedback: logging time and completing from the same hint line is confusing for a non-TUI user. Centered dialogs and a `?` help popup are in progress. Typed-date move (`r d`) still open.
- **Human receipt, 2026-11-29: John on `DayLight-11-28d.apk` (C8 and B7): "Phone works like a charm."** This build covers B1–B7, C8, B5b and the day-minute badges.
- Vault decisions, 2026-11-29 (John):
  - `put dishes away` merged into `Dishes away`, as one task.
  - The MT tasks keep their own history.
  - day-tui stays ANSI with a bold accent.
- Crate addition for it: rows carry `due`.
- Open items:
  - The flake has no `packages.default` yet, because path dependencies sit outside its source tree.
  - Typed-date reschedule (`r d`) is not built.

**Vault cleanup, 2026-11-28 (John asked; whole `Tasks/` backed up first to `~/DayLight-backup-2026-11-28/`)**

- Merged 11 `(1)` forks with `examples/merge_forks.rs`, following the daylight skill's Procedure A.
  - Jan call pay 300 keeps the monthly-on-the-28th rule, as John asked.
  - Four of the forks were case-only twins, such as `dishes (1)` next to `Dishes`.
- Deleted 22 stale conflict copies; an independent subset check agreed on all 22. Merged 2 unique Backup attempt copies.
- Restored `Incog clear.md`, which existed only as 3 conflict copies, from the 11-24 copy (403 completions, 492 time entries).
- Fixed drift in 7 files (dates in both active and complete).
- Result: 1,118 files, 0 forks, 0 conflict copies, 0 drift. The crate loads 1,118/1,118 with no issues. Completions and time entries never went down.
- Waiting on John:
  - Whether `Bath and Candies 8 (1)` belongs to `…, BR reminder` or `… MT`.
  - Whether `put dishes away` and `Dishes away` are one task.
- Cleanup skill fixes: the sweep now matches names case-insensitively and reports orphan forks.

**Decisions and findings, 2026-11-27 (Svelte vs crate disparity sweep)**

- Unknown YAML keys must survive every client's save, so John can extend the ontology or add fields on the fly. The Svelte serializer currently whitelists fields (`src/lib/storage/frontmatter.ts:172-227`), coerces unknown status to `open` (`:231`), trims bodies, and runs on app open/midnight via `processAndSaveRecurring` (`src/lib/stores/markdown-store.svelte.ts:186`, `src/routes/+layout.svelte:1168`). Until fixed, the Tauri app and DayMob must not share a live vault.
- Agreed: add Delete and a durable task Uncomplete (not session undo) to core commands, and expose the existing `SetRecurrence` through the JNI protocol.
- Agreed: Svelte recurrence moves through the crate (not a second TS fix). Known Svelte divergences the crate already resolves: moves don't reopen resolved occurrences or suppress target-day duplicates; COUNT ignored, unknown FREQ → daily, missing DTSTART → UTC today; weekly-without-BYDAY / monthly-without-day never fire; DST `floor(ms/86400000)` math; UTC parse in `getTasksInDateRange` (`src/lib/services/ViewService.ts:374`).
- `context.md` (daily context entries, `src/lib/storage/context.ts`) lives at the data root, outside `Tasks/`, and is not modelled by the crate. Svelte's handler keys entries by `MM-DD` with no year, drops any text outside `## MM-DD` headings, and rewrites the whole file without a freshness check.
- [x] C12 (added 2026-11-27, John; done, migrated live 2026-12-01): bring `context.md` into the crate. Full `## YYYY-MM-DD` headings; targeted section edits that keep text outside dated sections; same freshness/backup/readback commit as task files; clients send typed commands. Existing data is about a year old, so a one-time deterministic migration script converts `MM-DD` keys to full dates (no permanent legacy reader required). Year rule (John, 2026-11-27): a key on or before today's month-day is this year, otherwise last year. Same-day collisions from more than a year back are already lost and cannot be split.
- First paint (John, 2026-11-27: "the list should never delay"): the day's working set must come from a precomputed JSON keyed by local date, recomputed and rewritten as things change. Implemented in Svelte DayLight as a device-local `day-snapshot.json` plus load-once ([traverse/task-index.md](traverse/task-index.md)). Phone receipt, 2026-11-27 (`DayLight-11-27b.apk`): "huge difference", and it survives adding and moving tasks. John says DayMob now "feels kind of unnecessary".
- **Decided 2026-11-28 (John): DayMob is paused.** The Tauri app becomes the crate's Android client through option B. DayMob's accepted 0.2 build, its bridge, tests and docs stay as they are; M3/M5–M7 are frozen, not cancelled.
- **The crate still matters for two other clients:**
  - DayGUI on the desktop.
  - A planned terminal client at `~/repos/day-tui` for use over SSH. The repo doesn't exist yet, and its limits may differ from the other clients'. John wants it both because it's fun and as practice on TUI work against a non-trivial domain model.
  - Both should consume crate snapshots and commands like any other client, and need the same first-paint cache. This is the same requirement as the crate's persistent disposable index (C8) and DayGUI's first-paint cache (G6), and DayMob needs it too. Keep it device-local, not in the synced vault.
- Decided 2026-11-27 (John):
  - Svelte saves go through the crate via Tauri commands (no interim TypeScript serializer fix). This also replaces `processAndSaveRecurring` with `maintain_today`.
  - Delete removes the file outright, with no trash folder. Syncthing's 7-day versioning is the backup.
  - `cancelled` projects to Wrapped. The crate currently projects it as Open (`crates/daylight-core/src/day.rs:133`), matching Svelte; change both.
- Live-vault load scan, 2026-11-27, read-only. The crate engine was run over a disposable copy of `~/syncthing/DayLight/Tasks`, the live vault (1,164 entries). `~/syncthing/TaskNotes` is a stale copy last changed 2026-11-15; a first scan wrongly used it.
  - Load: 1,129 documents loaded with 0 parse errors. 27 sync-conflict copies were excluded as designed.
  - Recurrence: all 58 rules parse under the crate dialect. No dialect extension or rule migration is needed.
  - Statuses: open 856, done 287, float 5, legacy `todo` 8. The `todo` files still load as open, each with a warning. No `cancelled` or invented statuses exist yet.
  - Non-Markdown entries: `meta.json`, five `.md.bak-*` files and the `conflicts/` and `Tasks/` subfolders. The crate ignores them.

Sequence: complete the small core contracts while G1/M1 establish the two build shells; prove C7/C11/M2–M4 on the phone early; finish day/time, habits and theming across both clients; then run the paired acceptance loop. Do not wait for the rich editor to be rewritten, and do not call an empty shell or passing unit tests a completed app.

Current next action: **phone check of the two v3 additions**: dated/Someday task capture with mixed labels, and habit unit/weekly-target settings preserving recorded data. Keep the accepted daily shell. Source review is ship at bounded source scope; native appearance/keyboard/reach and lifecycle checks remain pending. Placement rationale: these restore existing Day-Kot/DayLight forms without changing daily navigation or logging. No Page worker is involved.

Shortest first-phone path: engine + binding round trip → adapted Day-Kot shell/SAF callbacks in DayMob → day/habit commands with pending/verified/error states and the restored reverse-J placement/font baseline → signature/native-library checks and disposable-vault APK delivery. Full cache optimization and DayGUI do not block this first round trip. Shared theme decoding/synced selection and fuller lifecycle acceptance remain required for the original day/habits/theming target.

Initial foundation verification, 2026-11-23: ferritor's Nix Rust shell, offline dependencies, crate-local lockfile, native test/dev profiles. `cargo test --offline --locked`: **15 passed, 0 failed**. `cargo clippy --offline --locked --all-targets -- -D warnings` and `cargo fmt --check`: **passed**. The `habits` example ran successfully: yesterday's recorded zero meets a limit; today's absent value does not; the inclusive two-day statistics report 50%. No live vault was opened. No desktop/phone acceptance claimed.

Human receipt, 2026-11-23: John ran the example and returned the expected absent/zero states and 50% statistics. Its debug label `Error` described the low completion band; the example now prints `low completion` to distinguish that result from an operation failure. This confirms the example runs on his side; desktop/Android interaction acceptance remains pending.

Backend batch, 2026-11-23: **45 tests passed** (15 habit, 17 document, 13 command) in ferritor's Nix shell with offline/locked dependencies. `cargo fmt --check` and `cargo clippy --offline --locked --all-targets -- -D warnings` also passed. This verifies preparation and round-trip safety on synthetic inputs, not actual file commits, client behavior or live-vault compatibility. No human smoke is requested for this backend batch.

Recurrence/projection/workflow batch, 2026-11-23: **90 tests passed** (15 habit, 17 document, 14 command, 11 recurrence, 21 day/habit snapshot and 12 workflow). Tests include daily move → log/finish → two exact undos, stored target-date collision suppression, preservation of other history when reopening one occurrence, backdated one-off logging with a separate completion date, explicit materialization followed by next-day Past, legacy project reuse, all Wrapped entries, DST and a maximum unsigned recurrence interval. `cargo fmt --check` and `cargo clippy --offline --locked --all-targets -- -D warnings` passed in the same ferritor Nix shell. No live vault reads/writes, client delivery or human smoke occurred.

Create/edit and verified-storage batch, 2026-11-24: **123 tests passed** (previous 90 plus 13 creation/edit, 14 storage-policy and 6 native filesystem). New cases cover exact body/unknown-field preservation, explicit clears, retained habit/recurrence history, real-number/Unicode filenames, long recurrence intervals, stale/deleted source rejection, corrupt backups, partial writes, mismatched/failed readback, actual provider identities, exclusive native creation, persisted exact undo, permissions and symlink refusal. `cargo fmt --check`, `cargo clippy --offline --locked --features filesystem --all-targets -- -D warnings` and the portable `cargo check --offline --locked --no-default-features` passed in ferritor's same Nix shell. No new dependencies, live-vault reads/writes, Page invocation, client delivery or human smoke. Backups currently remain retained; cache/engine integration and real Android callbacks remain pending.

Engine load/command/undo batch, 2026-11-24: **142 tests passed** (previous 123 plus 18 engine and one native engine round trip). Tests cover logical IDs versus opaque storage URIs, complete read-only refresh, exact-byte parse reuse, same-size external changes, per-file failures, all duplicate identities excluded, labelled failed-refresh cache retention, stale client/source rejection, no-op freshness, backup/partial-write/readback failures, ordered bounded session undo, restart/external-change invalidation, concurrent cloned handles and snapshots blocked until verification. The native engine test runs load → log → save/readback → undo → external edit → rename → delete on owned temporary files, preserving original CRLF/body bytes. Full feature-enabled tests, Clippy with warnings denied and portable no-default-features compilation passed in ferritor's same Nix shell; formatting checked. No new dependencies, live-vault access, Page invocation, Kotlin/GUI changes or human smoke. The engine API is synchronous for worker threads; storage callbacks must not reenter it or wait on a blocked UI.

Engine capture/maintenance batch, 2026-11-24: **162 tests passed** (previous 142 plus 19 engine and one native round trip). Tests cover cold/case-only/concurrent capture reuse, exact inverse undo after reuse, preserved body/history/metadata, non-one-off and unreadable-name conflicts, source/name races without suffix forks, actual provider name/logical-ID/URI publication, session aliases, publication-collision warnings, retained partial/extensionless objects, exclusion and mutation protection for parseable partial creates, and exact retry reconciliation. Maintenance tests cover requested current day only, no missed-day backlog, next-day Past retention, idempotence, resolved/moved/open-status handling, per-file partial success/retry and strict-undo invalidation. Native test covers task/habit creation, case-only reuse, restart, repeated maintenance and source/body preservation on disposable files. Full tests, warnings-denied Clippy and portable compilation passed in the same offline/locked ferritor Nix shell; formatting checked. No new dependencies, live-vault access, Kotlin/GUI changes, Page invocation or human smoke. Android callbacks and client lifecycle wiring remain unproven.

Android bridge/client delivery, 2026-11-24: **165 Rust core tests and 8 actual JVM/JNI tests passed**. Shared active.json resolution adds three Rust fixtures. Native host debug and Android arm64 release libraries come from the same canonical sources; revision `source-sha256:489d002482293ce2d09b2fc33196db58fde41b64da7d48d968f3897d419083e8`. Kotlin recompiled in the final Gradle build; JNI/core Clippy and portable core checks passed. APK package `dev.daymob`, version `0.1-core-roundtrip` (1), min SDK 26/target 35, 11,153,412 bytes, SHA-256 `ee462d92b614344de3a85bf0ac398fa378dec7bbb0ac1aa5067d5539a12d1413`. Debug v2 signature, both native libraries’ 16 KB ELF/ZIP alignment and zipalign pass. Latest desktop JNI load/complete/save/undo: 17 ms. Clean source, APK, receipt and smoke docs are at `~/repos/DayMob`; identical APK, six synthetic Tasks and phone checklist are at `~/syncthing/DayMob`. No live task vault read/written, ADB/device/emulator run, old-client modification, commit/push or Page invocation. Phone startup, SAF, layout/theme/accessibility and lifecycle acceptance remain explicitly pending.

Human receipt, 2026-11-24: **John: “Smokes clear.” First DayMob phone smoke batch accepted.** Applies to `dev.daymob` version `0.1-core-roundtrip` (1), APK SHA-256 `ee462d92b614344de3a85bf0ac398fa378dec7bbb0ac1aa5067d5539a12d1413`, core/bridge `source-sha256:489d002482293ce2d09b2fc33196db58fde41b64da7d48d968f3897d419083e8`. This closes the initial Kotlin/SAF → Rust engine → verified-save/snapshot handoff. No individual phone timings or stress/accessibility observations were supplied; those blanks and deferred functionality remain open. Acceptance records only; no code, APK, source fingerprint or vault data changed.

Try the read-only calculation receipt:

```sh
nix develop path:/home/john/repos/ferritor -c cargo run --manifest-path /home/john/repos/DayLight/crates/daylight-core/Cargo.toml --offline --locked --example habits
```

Daily-flow revision, 2026-11-24: **170 Rust core tests, 12 real JVM/JNI tests and 4 clock/number tests pass.** Adds restart-safe check uncompletion, numeric clear/absence, independent task/habit dates, body/log-day detail and moved-row state. Known one-off capture reuses the complete loaded repertoire without rescanning; cold/missing/unavailable candidates still refresh before allocation, and exact-byte commit guards stay in place. SAF caches the recovery URI and invalidates that cache after allocation failure. Android queues independent document intents, retains failed habit drafts, freezes submitted notes/capture fields, generation-guards query/detail publication and closes, preserves detail selection across rotation, and separates active errors from retained diagnostics. Logging defaults to actual today and blocks future log/backfill picks while allowing future moves.

Built `dev.daymob` **0.2-daily-flow (2)**, 12,563,536 bytes, APK SHA-256 `96d03371cee16cfa91588bb1f49ce4b4637fc6080ae006a351dff902121855c2`; core/bridge `source-sha256:af5bc1abb844b64bfc35f21463baaef8106ee8b8607dfc34df7ed36dc10eaba6`. Kotlin recompiled; v2 signature, both SOs' 16 KB ELF/ZIP checks, Rust formatting, warnings-denied Clippy and portable no-default-feature check pass. Synthetic desktop JVM benchmark: 1,001 documents cold 214 ms, known capture 2 ms with zero folder lists, projection/bridge 72 ms, load/complete/save/undo 3 ms. These are host filesystem/dev-library numbers, not phone SAF timings.

The bounded source review scored five fixes resolved and bottom navigation placement partial/deferred to John's phone judgment (`disposition: fix`, source scope only). No native screenshot or ergonomic approval is claimed; the SVG/PNG is a layout proposal. Updated source/receipt/checklists are delivered at `~/repos/DayMob`; the identical APK, hash/receipt and current/historical smoke records are at `~/syncthing/DayMob`. All 15 existing synthetic Tasks/recovery files are byte-unchanged after delivery. Update signer matches v1, package/version/SDK/ABI and zipalign are verified. Preserve existing synthetic Tasks edits. No live-vault access, ADB/logcat/emulator/device operation, old-client changes, commit/push or Page invocation. The flow and actual presentation remain pending M5/M6/M7; do not turn bridge acceptance into app acceptance.

Human receipt, 2026-11-26: **John: “It looks much better. No notes, let's keep working on either the crate or the mobile UI.”** The delivered DayMob 0.2 daily-flow presentation is accepted as shown, including the retained navigation; no UI changes were requested. This supersedes the pending placement decision in the bounded source review. It does not invent timings, a 90-touch stress run or unreported accessibility/provider results. Keep those detailed checks open. Accepted build: `96d03371cee16cfa91588bb1f49ce4b4637fc6080ae006a351dff902121855c2`, core/bridge `source-sha256:af5bc1abb844b64bfc35f21463baaef8106ee8b8607dfc34df7ed36dc10eaba6`.

Shared theme batch, 2026-11-26: **193 core tests and 3 Rust bridge protocol tests pass**, alongside warnings-denied Clippy, formatting and no-default-feature portability. No new dependencies or lockfile changes. Added 23 independent core theme regressions/four synthetic fixtures and a read-only `themes` example. A read-only sweep of the 156 top-level YAML themes in `~/syncthing/themes` passed all files, supplying explicit light fallback only where mode metadata was missing; declarations win. No brightness or cursor inference is imported.

The new source revision is `source-sha256:9eef3e98bd200d71fae6bc09de0f7f8f088158bfd7297e9b80651e70f0547ec8`. The accepted v2 APK remains SHA-256 `96d03371cee16cfa91588bb1f49ce4b4637fc6080ae006a351dff902121855c2` with embedded `af5bc1...` source; it was not rebuilt/relabelled for this backend-only batch. No new actual-JVM/phone acceptance is claimed for the new YAML options. Acceptance amendments were copied beside the existing APK and into DayMob's project docs; data and binaries were not changed.

Neighbor seam: Fokus/base16changer currently allow out-of-gamut Lab channel byte wrapping; saturated red/yellow can become blue. Core clamps derived channels, matches independently checked go-colorful `Clamped().Hex()` goldens, and leaves all declared colors exact. Compatibility difference and source locations are in `crates/daylight-core/THEMES.md`; reference code was not changed.

Build environment finding: ferritor's current Nix shell completed successfully with Rust 1.95.0 after realizing refreshed shell inputs. DayMob's own Nix shell currently fails on a stale local-config input NAR hash; refresh that project's config-input lock before the next Android build, preserving the shared SDK/build-chain shape. No Android SDK was recomposed or build configuration changed for this core batch. No task-vault reads/writes, device operation, commit/push or Page invocation.

Task capture + habit settings batch, 2026-11-26: **196 core tests, 6 Rust bridge tests and 15 real JVM/JNI + 4 gesture/display tests pass.** Restores Day-Kot's date/Someday capture and comma/whitespace labels (ordinary tags, +project, @context). Prefix parsing stays in Rust, preserving real digits/Unicode with stable de-duplication. Existing one-offs reuse their identity; supplied tags/projects merge while omitted dates/body/contexts/history survive. The protocol additionally accepts due dates, though no due-date control was added in this UI slice.

Habit create/settings now include unit and 1–7 weekly target from the existing DayLight/Day-Kot forms. Seven normalizes to daily; the daily recurrence is unchanged. Kind/goal/unit/weekly edits preserve recorded zero, entries, compatibility ledgers, body and unknown fields. Title tap/long-press opens settings; recording remains inline. The editor pins its original document revision, refuses a stale draft after refresh, freezes only its own submitted fields and closes only its matching verified save. Capture completion tokens survive rotation and do not close a newer form. Errors are scoped to the operation; main daily layout/navigation/ClockDrag remain intact. Three new JVM cases prove metadata/reuse, settings preservation/restart/stale revision, and invalid weekly input refusing writes.

Built phone candidate `dev.daymob` **0.3-capture-habits (3)**, 11378955 bytes, SHA-256 `252f8e38193ff4ec45360fc9f251d7e5a7966ef60482e9bb3998aa89decaa2ec`, native `source-sha256:83257cbd48d3bc0310faf10cc97de61a343f19f0fb2062cd9943bfdae690959e`. Kotlin recompiled. Signature matches accepted v2; v2 signing, both native libraries' 16 KB ELF/ZIP alignment, zipalign, format checks, warnings-denied core/bridge Clippy and portable core compilation pass. The stale local-config lock is resolved in DayMob's own lockfile; root nixpkgs/rust-overlay and shared SDK path stay unchanged. No SDK composition or dependency additions. Latest synthetic JVM timings: 1,001 files cold 256 ms, known reuse 3 ms/zero lists, projection 87 ms, load/complete/save/undo 3 ms. These are host numbers; phone blanks remain.

Source review: **ship at bounded source-only scope**, no material source blockers; actual native visual/ergonomic acceptance is pending. The two-sheet SVG/PNG is a proposal, not a native render. Source/receipt/smoke docs and APK are delivered at `~/repos/DayMob` and `~/syncthing/DayMob`; staged/project/synced APK hashes match. All 15 existing synthetic Tasks/recovery files are byte-unchanged after delivery. No live task vault, device/ADB/logcat/emulator, old-client modification, commit/push or Page invocation.

**Vault: `context.md` migrated (C12 closed), 2026-12-01**

John said "Would be useful". Before the live write, a backup was taken at `~/DayLight-backup-2026-11-28/context-12-01/`, and the migration was rehearsed on a copy, where only headings changed. Then it ran live. 11 `## MM-DD` headings became `## 2026-MM-DD`; every date was on or before 12-01, so the year rule gave 2026 to all of them. The live result is byte-identical to the rehearsal. The recovery copy is in `~/syncthing/DayLight/.daylight-recovery/`, pruned after 7 days.

**Rainy day: dependencies and nested tasks (John, 2026-12-01: "hugely useful … I really don't think it's super difficult")**

- What exists: `TASKBOARD-BlockedByTasks.md` (commit `a3e1e11`, 2026-03-01; removed in `5f93ec0`) planned `parentId` + `blockedBy: string[]`, using filenames. Its open design questions:
  - Does completing a parent complete the children?
  - Can recurring tasks have children?
  - Is deleting a parent a cascade, or does it orphan the children?
  - How are cycles prevented?
  - What does a phone picker look like?
- `parentId` is still in the TS `Task` domain and selectors (top-level filters, `subTasksForParent`), but nothing ever wrote it or showed it. 0 vault files have `parentId`, `blockedBy`, or `[[` links. The crate switch did not remove any display. There was nothing to remove.
- The crate already keeps unknown keys, so John can hand-write `parentId:` / `blockedBy:` today without losing them. Nothing reads them yet.
- Cheapest path when picked up:
  1. In the crate, parse both keys into `TaskRow` (`parent`, `blocked_by`) plus `blocked: bool` against today's completions.
  2. Add a protocol `edit` field for each (Keep/Set/Clear).
  3. Svelte: indent the children under the parent row and dim blocked rows. The "Blocked by…" and "Child of…" pickers reuse the existing title-suggestion list.
  4. day-tui gets the same picker for free (`suggest.rs`).
  
  Answer the four design questions with John first.

**Release v0.2.0, 2026-12-01 (John: "Smoke clears"; parity confirmed against both boards)**

- `crate-switch` was fast-forwarded into `main` at `7e9b4d7` and pushed. GitHub release `v0.2.0`: `daylight-v0.2.0-linux-x86_64.tar.xz`, `sha256-4t1e0RgCMCZTFlMIwQFj0UC9T9Tno5xl7C4CuinmuHQ=`.
- `flake.nix` `cargoHash` was refreshed for the crate path dependencies. The release script needs the devShell, which provides `patchelf`: `nix develop -c ./release.sh`.
- In `~/repos/config` (uncommitted, John's to rebuild): `tauri.nix` now points `daylight` at v0.2.0, and `day-tui` is a `git+file` flake input listed in `home/cli-tools.nix`. The Zed toplevel evaluates.
- v0.1.0 stays on GitHub as a fallback. It reads `## MM-DD` context headings, so it no longer sees migrated entries.
