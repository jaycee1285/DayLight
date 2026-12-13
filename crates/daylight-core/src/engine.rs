//! Process-local document authority. Cloned handles share one serialized owner.
//! Run these synchronous calls on a worker, never the UI thread. Storage callbacks
//! must not reenter this engine or wait for the UI while it waits for this call.
use crate::commands::{self, Command, CommandError, Reuse, UndoToken};
use crate::creation::{self, HabitDraft, PreparedCreation, TaskDraft};
use crate::day::{self, DaySnapshot, HabitsSnapshot, Source};
use crate::document::Document;
use crate::fields;
use crate::habits::{HabitError, RangePreset};
use crate::storage::{
    self, BackendError, CommitError, CommitReceipt, FailureKind, Fingerprint, ListedDocument,
    Phase, VaultStorage,
};
use chrono::{DateTime, NaiveDate};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

const UNDO_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug)]
pub struct ViewQuery {
    pub day: NaiveDate,
    pub today: NaiveDate,
    pub habit_range: RangePreset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadIssueKind {
    InvalidIdentity,
    DuplicateIdentity,
    ConflictCopy,
    Read,
    Missing,
    Encoding,
    Parse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadIssue {
    pub entry: ListedDocument,
    pub kind: LoadIssueKind,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshReport {
    pub listed: usize,
    pub read: usize,
    pub reused: usize,
    pub parsed: usize,
    /// Reads of known failed-create IDs absent from the eligible-file listing.
    pub recovery_reads: usize,
    pub list_micros: u64,
    pub total_micros: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentState {
    Ready,
    NeedsReload,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentInfo {
    pub logical_id: String,
    pub filename: String,
    pub revision: u64,
    pub state: DocumentState,
    /// Fingerprint of last known bytes, not proof of current storage freshness.
    pub fingerprint: Fingerprint,
    pub undo_id: Option<u64>,
    pub commit_error: Option<CommitError>,
}

#[derive(Clone, Debug)]
pub struct EngineSnapshot {
    pub revision: u64,
    pub loaded: bool,
    /// Listing failed: the retained view is cached, not a successful refresh.
    pub refresh_error: Option<BackendError>,
    /// Failed creations retain allocated identity/recovery diagnostics until a
    /// refresh verifies the intended bytes or confirms the object was removed.
    pub creation_issues: Vec<CommitError>,
    pub publication_warning: Option<String>,
    pub documents: Vec<DocumentInfo>,
    pub load_issues: Vec<LoadIssue>,
    pub refresh: Option<RefreshReport>,
    pub day: DaySnapshot,
    pub habits: HabitsSnapshot,
}

#[derive(Clone, Debug)]
pub struct OperationResult {
    pub revision: u64,
    pub document: DocumentInfo,
    pub receipt: CommitReceipt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentDetails {
    pub document: DocumentInfo,
    pub body: String,
    pub log_day: NaiveDate,
    pub logged_minutes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureOutcome {
    Created,
    Reused,
}

#[derive(Clone, Debug)]
pub struct CaptureResult {
    pub outcome: CaptureOutcome,
    pub revision: u64,
    pub receipt: CommitReceipt,
    /// None only when storage committed but returned colliding identities.
    pub document: Option<DocumentInfo>,
    /// A publication problem never changes verified storage success into a
    /// failed save. Retain the receipt and refresh before further mutations.
    pub publication_warning: Option<String>,
}

#[derive(Clone, Debug)]
pub struct MaintenanceOutcome {
    pub logical_id: String,
    pub result: Result<OperationResult, EngineError>,
}

#[derive(Clone, Debug)]
pub struct MaintenanceReport {
    pub day: NaiveDate,
    pub refresh: RefreshReport,
    pub load_issues: Vec<LoadIssue>,
    pub outcomes: Vec<MaintenanceOutcome>,
    pub skipped: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    Poisoned,
    NotLoaded,
    RefreshRequired,
    RevisionExhausted,
    UnknownDocument(String),
    ReloadRequired(String),
    StaleRevision { expected: u64, actual: u64 },
    UnknownUndo,
    TitleConflict(String),
    UnresolvedCreation(CommitError),
    Backend(BackendError),
    Command(CommandError),
    Habit(HabitError),
    Commit(CommitError),
    InvalidRange(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Poisoned => f.write_str("Engine worker panicked; reopen the engine"),
            Self::NotLoaded => f.write_str("Load the vault before sending commands"),
            Self::RefreshRequired => f.write_str("Vault listing failed; refresh before saving"),
            Self::RevisionExhausted => f.write_str("Engine revision exhausted; reopen the engine"),
            Self::UnknownDocument(id) => write!(f, "Unknown document: {id}"),
            Self::ReloadRequired(id) => write!(f, "Reload required before saving {id}"),
            Self::StaleRevision { expected, actual } => {
                write!(
                    f,
                    "Stale client revision {expected}; current document is {actual}"
                )
            }
            Self::UnknownUndo => {
                f.write_str("Undo is not the latest retained action for this document")
            }
            Self::TitleConflict(filename) => write!(
                f,
                "Title conflicts with existing or unreadable document {filename}; choose a distinct title or open that document"
            ),
            Self::UnresolvedCreation(error) => write!(
                f,
                "Earlier creation needs inspection before retrying: {error}"
            ),
            Self::Backend(error) => error.fmt(f),
            Self::Command(error) => error.fmt(f),
            Self::Habit(error) => error.fmt(f),
            Self::Commit(error) => error.fmt(f),
            Self::InvalidRange(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Backend(error) => Some(error),
            Self::Command(error) => Some(error),
            Self::Habit(error) => Some(error),
            Self::Commit(error) => Some(error),
            Self::UnresolvedCreation(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct UndoEntry {
    id: u64,
    token: UndoToken,
}

#[derive(Clone)]
struct Record {
    entry: ListedDocument,
    document: Document,
    revision: u64,
    error: Option<CommitError>,
    undo: Vec<UndoEntry>,
}

impl Record {
    fn info(&self) -> DocumentInfo {
        DocumentInfo {
            logical_id: self.entry.logical_id.clone(),
            filename: self.entry.filename.clone(),
            revision: self.revision,
            state: if self.error.is_some() {
                DocumentState::NeedsReload
            } else {
                DocumentState::Ready
            },
            fingerprint: Fingerprint::of(self.document.raw().as_bytes()),
            undo_id: self.undo.last().map(|undo| undo.id),
            commit_error: self.error.clone(),
        }
    }
}

struct State<S> {
    storage: S,
    records: BTreeMap<String, Record>,
    revision: u64,
    loaded: bool,
    refresh_error: Option<BackendError>,
    issues: Vec<LoadIssue>,
    refresh: Option<RefreshReport>,
    capture_aliases: BTreeMap<String, String>,
    pending_creations: BTreeMap<String, PendingCreation>,
    publication_warning: Option<String>,
}

struct PendingCreation {
    expected: Document,
    error: CommitError,
}

enum CommitMode {
    User(Option<UndoToken>),
    Undo,
    Maintenance,
}

/// Synchronous serialized authority, portable to desktop workers and Kotlin
/// bindings. No background runtime, UI lifecycle or persistent cache is assumed.
pub struct Engine<S: VaultStorage + Send> {
    inner: Arc<Mutex<State<S>>>,
}

impl<S: VaultStorage + Send> Clone for Engine<S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<S: VaultStorage + Send> Engine<S> {
    pub fn new(storage: S) -> Self {
        Self {
            inner: Arc::new(Mutex::new(State {
                storage,
                records: BTreeMap::new(),
                revision: 0,
                loaded: false,
                refresh_error: None,
                issues: Vec::new(),
                refresh: None,
                capture_aliases: BTreeMap::new(),
                pending_creations: BTreeMap::new(),
                publication_warning: None,
            })),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, State<S>>, EngineError> {
        self.inner.lock().map_err(|_| EngineError::Poisoned)
    }

    /// Reads every eligible file; exact unchanged bytes reuse the parsed tree.
    /// A failed listing retains the previous view and blocks mutations until a
    /// successful refresh. Individual file failures are isolated as load issues.
    pub fn refresh(&self) -> Result<RefreshReport, EngineError> {
        self.lock()?.refresh()
    }

    /// Owned immutable results may cross thread/binding boundaries. Documents
    /// requiring reload stay in diagnostics but cannot contribute stale rows.
    pub fn snapshot(&self, query: ViewQuery) -> Result<EngineSnapshot, EngineError> {
        self.snapshot_for(query, query.day)
    }

    /// Task navigation and habit backfill are independent client selections.
    /// Read-only calendar over `start..=end` (at most `day::CALENDAR_MAX_DAYS`).
    pub fn calendar(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        today: NaiveDate,
    ) -> Result<Vec<day::CalendarDay>, EngineError> {
        let state = self.lock()?;
        if !state.loaded {
            return Err(EngineError::NotLoaded);
        }
        let sources: Vec<_> = state
            .records
            .values()
            .filter(|record| record.error.is_none() && state.pending_error(record).is_none())
            .map(|record| Source {
                id: &record.entry.logical_id,
                filename: &record.entry.filename,
                document: &record.document,
            })
            .collect();
        day::project_calendar(&sources, start, end, today).map_err(EngineError::InvalidRange)
    }

    pub fn snapshot_for(
        &self,
        query: ViewQuery,
        habit_day: NaiveDate,
    ) -> Result<EngineSnapshot, EngineError> {
        let state = self.lock()?;
        let sources: Vec<_> = state
            .records
            .values()
            .filter(|record| record.error.is_none() && state.pending_error(record).is_none())
            .map(|record| Source {
                id: &record.entry.logical_id,
                filename: &record.entry.filename,
                document: &record.document,
            })
            .collect();
        Ok(EngineSnapshot {
            revision: state.revision,
            loaded: state.loaded,
            refresh_error: state.refresh_error.clone(),
            creation_issues: state
                .pending_creations
                .values()
                .map(|pending| pending.error.clone())
                .collect(),
            publication_warning: state.publication_warning.clone(),
            documents: state
                .records
                .values()
                .map(|record| state.record_info(record))
                .collect(),
            load_issues: state.issues.clone(),
            refresh: state.refresh.clone(),
            day: day::project_day(&sources, query.day),
            habits: day::project_habits(&sources, habit_day, query.today, query.habit_range)
                .map_err(EngineError::Habit)?,
        })
    }

    /// Body/editor access is an owned copy; caller cannot mutate engine state.
    pub fn document(&self, id: &str) -> Result<(DocumentInfo, Document), EngineError> {
        let state = self.lock()?;
        let record = state
            .records
            .get(id)
            .ok_or_else(|| EngineError::UnknownDocument(id.into()))?;
        Ok((state.record_info(record), record.document.clone()))
    }

    pub fn details(&self, id: &str, log_day: NaiveDate) -> Result<DocumentDetails, EngineError> {
        let state = self.lock()?;
        let record = state
            .records
            .get(id)
            .ok_or_else(|| EngineError::UnknownDocument(id.into()))?;
        let logged_minutes = day::time_on_day(&record.document, log_day)
            .map_err(|error| EngineError::Command(error.into()))?;
        Ok(DocumentDetails {
            document: state.record_info(record),
            body: record.document.body().into(),
            log_day,
            logged_minutes,
        })
    }

    pub fn execute(
        &self,
        id: &str,
        expected_revision: u64,
        command: &Command,
        timestamp: &str,
    ) -> Result<OperationResult, EngineError> {
        let mut state = self.lock()?;
        let record = state.checked_record(id, expected_revision)?;
        if let Command::Edit(edit) = command
            && let commands::Change::Set(parent) = &edit.parent_id
        {
            state.validate_parent(id, parent)?;
        }
        let prepared = commands::prepare(&record.document, command, timestamp)
            .map_err(EngineError::Command)?;
        state.commit(record, prepared.document, CommitMode::User(prepared.undo))
    }

    /// Latest action per document, up to 32 retained successful actions. Handles
    /// are session-local; a reload with changed bytes/identity discards its stack.
    pub fn undo(
        &self,
        id: &str,
        expected_revision: u64,
        undo_id: u64,
    ) -> Result<OperationResult, EngineError> {
        let mut state = self.lock()?;
        let record = state.checked_record(id, expected_revision)?;
        let undo = record
            .undo
            .last()
            .filter(|undo| undo.id == undo_id)
            .ok_or(EngineError::UnknownUndo)?;
        let restored = undo
            .token
            .apply(&record.document)
            .map_err(EngineError::Command)?;
        state.commit(record, restored, CommitMode::Undo)
    }

    /// Cold/missing/unavailable title matches refresh before allocation. A loaded,
    /// ready one-off uses the complete cached repertoire and an exact-byte commit.
    /// One-off reuse follows the existing addTask contract: supplied dates and
    /// merged tags/projects, retaining history/body/other metadata.
    pub fn add_task(
        &self,
        title: &str,
        draft: &TaskDraft,
        today: NaiveDate,
        timestamp: &str,
    ) -> Result<CaptureResult, EngineError> {
        let creation =
            creation::task(title, draft, today, timestamp).map_err(EngineError::Command)?;
        let mut state = self.lock()?;
        let key = title_key(&creation.filename);
        if let Some(record) = state.prepare_capture(&key)? {
            let tags = fields::strings(&record.document, "tags")
                .map_err(|_| EngineError::TitleConflict(record.entry.filename.clone()))?;
            let recurrence = fields::text(&record.document, "recurrence")
                .map_err(|_| EngineError::TitleConflict(record.entry.filename.clone()))?;
            if !tags.iter().any(|tag| tag == "task")
                || tags.iter().any(|tag| tag == "habit")
                || recurrence.is_some_and(|rule| !rule.is_empty())
                || draft.recurrence.is_some()
            {
                return Err(EngineError::TitleConflict(record.entry.filename));
            }
            if let Some(parent) = &draft.parent_id {
                state.validate_parent(&record.entry.logical_id, parent)?;
                let existing_parent = fields::text(&record.document, "parentId")
                    .map_err(|error| EngineError::Command(error.into()))?;
                if existing_parent
                    .and_then(|id| state.parent_record(id))
                    .map(|record| &record.entry.logical_id)
                    != state
                        .parent_record(parent)
                        .map(|record| &record.entry.logical_id)
                {
                    return Err(EngineError::TitleConflict(record.entry.filename));
                }
            }
            let command = Command::Reuse(Reuse {
                scheduled: draft.scheduled,
                due: draft.due,
                floating: draft.floating,
                tags: draft.tags.clone(),
                projects: draft.projects.clone(),
            });
            let prepared = commands::prepare(&record.document, &command, timestamp)
                .map_err(EngineError::Command)?;
            let result =
                state.commit(record, prepared.document, CommitMode::User(prepared.undo))?;
            return Ok(CaptureResult {
                outcome: CaptureOutcome::Reused,
                revision: result.revision,
                receipt: result.receipt,
                document: Some(result.document),
                publication_warning: None,
            });
        }
        if let Some(parent) = &draft.parent_id {
            state.validate_parent(&creation.filename, parent)?;
        }
        state.create(creation, key)
    }

    /// Existing habits are opened/edited explicitly; creation never resets their
    /// configuration/history or silently allocates a suffixed fork.
    pub fn add_habit(
        &self,
        title: &str,
        draft: &HabitDraft,
        today: NaiveDate,
        timestamp: &str,
    ) -> Result<CaptureResult, EngineError> {
        let creation =
            creation::habit(title, draft, today, timestamp).map_err(EngineError::Command)?;
        let mut state = self.lock()?;
        let key = title_key(&creation.filename);
        if let Some(record) = state.prepare_capture(&key)? {
            return Err(EngineError::TitleConflict(record.entry.filename));
        }
        state.create(creation, key)
    }

    /// Outright removal after an exact-byte freshness check. No undo and no
    /// recovery copy: Syncthing's versioning is the backup (John, 2026-11-27).
    pub fn delete(&self, id: &str, expected_revision: u64) -> Result<u64, EngineError> {
        let mut state = self.lock()?;
        let record = state.checked_record(id, expected_revision)?;
        let revision = next_revision(state.revision)?;
        if let Err(error) = storage::commit_delete(
            &mut state.storage,
            &record.entry.storage_id,
            &record.document,
        ) {
            if error.kind == FailureKind::StaleSource || error.context.write_may_have_occurred {
                let mut record = record;
                record.revision = revision;
                record.error = Some(error.clone());
                record.undo.clear();
                state.revision = revision;
                state
                    .records
                    .insert(record.entry.logical_id.clone(), record);
            }
            return Err(EngineError::Commit(error));
        }
        state.forget(&record.entry.logical_id);
        state.revision = revision;
        Ok(revision)
    }

    /// Rename = verified create of identical bytes under the new title, then a
    /// verified delete of the old file. A title held by another document is a
    /// conflict, never a suffixed fork. If the old file cannot be removed, the new
    /// one is kept and the error says both exist.
    pub fn rename(
        &self,
        id: &str,
        expected_revision: u64,
        new_title: &str,
    ) -> Result<CaptureResult, EngineError> {
        let filename = creation::task_filename(new_title);
        let key = title_key(&filename);
        let mut state = self.lock()?;
        if let Some(existing) = state.prepare_capture(&key)?
            && existing.entry.logical_id != id
        {
            return Err(EngineError::TitleConflict(existing.entry.filename));
        }
        let record = state.checked_record(id, expected_revision)?;
        if record.entry.filename == filename {
            return Err(EngineError::TitleConflict(filename));
        }
        // Out of the collision check while the new name is published (a
        // case-only rename shares its title key with the old file).
        let old_id = record.entry.logical_id.clone();
        state.records.remove(&old_id);
        let created = match state.create(
            PreparedCreation {
                filename,
                document: record.document.clone(),
            },
            key,
        ) {
            Ok(created) => created,
            Err(error) => {
                state.records.insert(old_id, record);
                return Err(error);
            }
        };
        if created.document.is_none() {
            // Publication collision: keep the old file and let refresh reconcile.
            state.records.insert(old_id, record);
            return Ok(created);
        }
        // Child links are verified independent commits. Keep the old parent if
        // any retarget fails: already-retargeted children still point at the new
        // parent, and untouched children still have the old parent available.
        let new_id = created
            .document
            .as_ref()
            .expect("created document checked above")
            .logical_id
            .clone();
        let children: Vec<_> = state
            .records
            .values()
            .filter(|child| {
                fields::text(&child.document, "parentId")
                    .ok()
                    .flatten()
                    .is_some_and(|parent| {
                        parent == old_id
                            || parent == record.entry.filename
                            || parent == day::legacy_task_id(&record.entry.filename)
                    })
            })
            .cloned()
            .collect();
        for child in children {
            // Rename preserves document timestamps, including child metadata.
            let document = match child.document.patch(
                &[(
                    "parentId",
                    crate::document::Edit::Set(crate::document::Value::String(new_id.clone())),
                )],
                None,
            ) {
                Ok(document) => document,
                Err(error) => {
                    state.records.insert(old_id, record);
                    return Err(EngineError::Command(error.into()));
                }
            };
            if let Err(error) = state.commit(child, document, CommitMode::User(None)) {
                state.records.insert(old_id, record);
                return Err(error);
            }
        }
        if let Err(error) = storage::commit_delete(
            &mut state.storage,
            &record.entry.storage_id,
            &record.document,
        ) {
            state.records.insert(old_id, record);
            return Err(EngineError::Commit(error));
        }
        state.forget(&old_id);
        state.revision = next_revision(state.revision)?;
        Ok(CaptureResult {
            revision: state.revision,
            ..created
        })
    }

    /// Editor save: the user's own bytes replace the file after a freshness
    /// check. They must parse, so a broken edit is refused instead of hiding the
    /// document from every view. No undo token (the editor keeps its history).
    pub fn replace_raw(
        &self,
        id: &str,
        expected_revision: u64,
        raw: &str,
    ) -> Result<OperationResult, EngineError> {
        let document = Document::parse(raw).map_err(|error| EngineError::Command(error.into()))?;
        let mut state = self.lock()?;
        let record = state.checked_record(id, expected_revision)?;
        state.commit(record, document, CommitMode::User(None))
    }

    /// Explicit lifecycle operation for local open/resume/date rollover. Caller
    /// supplies local today; no selected historical date or wall clock is read.
    /// Each file commits independently, with failures retained alongside successes.
    pub fn maintain_today(
        &self,
        today: NaiveDate,
        timestamp: &str,
    ) -> Result<MaintenanceReport, EngineError> {
        creation::day_value(today).map_err(EngineError::Command)?;
        DateTime::parse_from_rfc3339(timestamp)
            .map_err(|_| EngineError::Command(CommandError::InvalidTimestamp))?;
        let mut state = self.lock()?;
        let refresh = state.refresh()?;
        let records: Vec<_> = state.records.values().cloned().collect();
        let mut outcomes = Vec::new();
        let mut skipped = 0;
        for record in records {
            if state.pending_error(&record).is_some() {
                outcomes.push(MaintenanceOutcome {
                    logical_id: record.entry.logical_id.clone(),
                    result: Err(EngineError::ReloadRequired(record.entry.logical_id)),
                });
                continue;
            }
            let eligible = || -> Result<bool, CommandError> {
                let tags = fields::strings(&record.document, "tags")?;
                let recurring = fields::text(&record.document, "recurrence")?
                    .is_some_and(|rule| !rule.is_empty());
                let open = matches!(
                    fields::text(&record.document, "status")?,
                    None | Some("" | "open" | "todo")
                );
                Ok(tags.iter().any(|tag| tag == "task" || tag == "habit") && recurring && open)
            };
            let result = match eligible() {
                Ok(false) => {
                    skipped += 1;
                    continue;
                }
                Err(error) => Err(EngineError::Command(error)),
                Ok(true) => match commands::prepare(
                    &record.document,
                    &Command::MaterializeDay { day: today },
                    timestamp,
                ) {
                    Ok(prepared) => {
                        state.commit(record.clone(), prepared.document, CommitMode::Maintenance)
                    }
                    Err(error) => Err(EngineError::Command(error)),
                },
            };
            outcomes.push(MaintenanceOutcome {
                logical_id: record.entry.logical_id,
                result,
            });
        }
        Ok(MaintenanceReport {
            day: today,
            refresh,
            load_issues: state.issues.clone(),
            outcomes,
            skipped,
        })
    }
}

impl<S: VaultStorage + Send> State<S> {
    fn refresh(&mut self) -> Result<RefreshReport, EngineError> {
        let revision = next_revision(self.revision)?;
        let start = Instant::now();
        let mut entries = match self.storage.list() {
            Ok(entries) => entries,
            Err(error) => {
                if self.refresh_error.as_ref() != Some(&error) {
                    self.revision = revision;
                }
                self.refresh_error = Some(error.clone());
                return Err(EngineError::Backend(error));
            }
        };
        let mut report = RefreshReport {
            listed: entries.len(),
            read: 0,
            reused: 0,
            parsed: 0,
            recovery_reads: 0,
            list_micros: micros(start),
            total_micros: 0,
        };
        entries.sort_by(|a, b| {
            (&a.logical_id, &a.storage_id, &a.filename).cmp(&(
                &b.logical_id,
                &b.storage_id,
                &b.filename,
            ))
        });
        let mut logical = BTreeMap::<&str, usize>::new();
        let mut storage_ids = BTreeMap::<&str, usize>::new();
        let mut names = BTreeMap::<&str, usize>::new();
        for entry in &entries {
            *logical.entry(&entry.logical_id).or_default() += 1;
            *storage_ids.entry(&entry.storage_id).or_default() += 1;
            *names.entry(&entry.filename).or_default() += 1;
        }
        let mut records = BTreeMap::new();
        let mut issues = Vec::new();
        for entry in &entries {
            let mut issue = |kind, message: String| {
                issues.push(LoadIssue {
                    entry: entry.clone(),
                    kind,
                    message,
                })
            };
            if entry.filename.contains(".sync-conflict-") {
                issue(
                    LoadIssueKind::ConflictCopy,
                    "Conflict copy excluded; retained in storage".into(),
                );
                continue;
            }
            if entry.logical_id.is_empty()
                || entry.storage_id.is_empty()
                || !storage::usable_filename(&entry.filename)
            {
                issue(
                    LoadIssueKind::InvalidIdentity,
                    "Expected nonempty identities and a flat Markdown filename".into(),
                );
                continue;
            }
            if logical[entry.logical_id.as_str()] > 1
                || storage_ids[entry.storage_id.as_str()] > 1
                || names[entry.filename.as_str()] > 1
            {
                issue(LoadIssueKind::DuplicateIdentity, "Ambiguous logical identity, storage ID or filename; all colliding entries excluded".into());
                continue;
            }
            report.read += 1;
            let bytes = match self.storage.read(&entry.storage_id) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    issue(
                        LoadIssueKind::Missing,
                        "Listed document disappeared before read".into(),
                    );
                    continue;
                }
                Err(error) => {
                    issue(LoadIssueKind::Read, error.to_string());
                    continue;
                }
            };
            if let Some(old) = self.records.get(&entry.logical_id).filter(|old| {
                old.entry == *entry && old.error.is_none() && old.document.raw().as_bytes() == bytes
            }) {
                report.reused += 1;
                records.insert(entry.logical_id.clone(), old.clone());
                continue;
            }
            let raw = match String::from_utf8(bytes) {
                Ok(raw) => raw,
                Err(error) => {
                    issue(LoadIssueKind::Encoding, error.to_string());
                    continue;
                }
            };
            report.parsed += 1;
            match Document::parse(raw) {
                Ok(document) => {
                    records.insert(
                        entry.logical_id.clone(),
                        Record {
                            entry: entry.clone(),
                            document,
                            revision,
                            error: None,
                            undo: Vec::new(),
                        },
                    );
                }
                Err(error) => issue(LoadIssueKind::Parse, error.to_string()),
            }
        }
        let changed = !self.loaded
            || self.refresh_error.is_some()
            || self.issues != issues
            || self.records.len() != records.len()
            || records.iter().any(|(id, record)| {
                self.records
                    .get(id)
                    .is_none_or(|old| old.revision != record.revision)
            });
        if changed {
            self.revision = revision;
        }
        self.records = records;
        self.issues = issues;
        self.loaded = true;
        self.refresh_error = None;
        // A retry may reconcile a create whose first readback failed: only exact
        // intended bytes (or confirmed removal of the allocated object) clear it.
        let pending_before = self.pending_creations.len();
        self.pending_creations.retain(|_, pending| {
            let Some(created) = &pending.error.context.created else {
                return true;
            };
            if self.records.get(&created.logical_id).is_some_and(|record| {
                record.document == pending.expected && record.entry.storage_id == created.id
            }) {
                return false;
            }
            if entries.iter().any(|entry| entry.storage_id == created.id) {
                return true;
            }
            // A provider may have dropped .md, so absence from the eligible-file
            // listing does not prove removal. Check the retained opaque ID.
            report.recovery_reads += 1;
            !matches!(self.storage.read(&created.id), Ok(None))
        });
        self.capture_aliases.retain(|_, id| {
            self.records.contains_key(id)
                || self
                    .issues
                    .iter()
                    .any(|issue| issue.entry.logical_id == *id)
        });
        if self.pending_creations.len() != pending_before || self.publication_warning.is_some() {
            self.revision = revision;
        }
        self.publication_warning = None;
        report.total_micros = micros(start);
        self.refresh = Some(report.clone());
        Ok(report)
    }

    fn parent_record(&self, reference: &str) -> Option<&Record> {
        self.records.get(reference).or_else(|| {
            self.records.values().find(|record| {
                record.entry.filename == reference
                    || day::legacy_task_id(&record.entry.filename) == reference
            })
        })
    }

    fn validate_parent(&self, child: &str, parent: &str) -> Result<(), EngineError> {
        let invalid = || EngineError::Command(CommandError::InvalidField("parentId"));
        let mut next = Some(parent);
        let mut visited = std::collections::BTreeSet::new();
        while let Some(reference) = next {
            let record = self.parent_record(reference).ok_or_else(invalid)?;
            if record.entry.logical_id == child
                || record.entry.filename == child
                || !visited.insert(&record.entry.logical_id)
            {
                return Err(invalid());
            }
            if record.error.is_some() || self.pending_error(record).is_some() {
                return Err(EngineError::ReloadRequired(record.entry.logical_id.clone()));
            }
            let tags = fields::strings(&record.document, "tags").map_err(|_| invalid())?;
            if !tags.iter().any(|tag| tag == "task") || tags.iter().any(|tag| tag == "habit") {
                return Err(invalid());
            }
            next = fields::text(&record.document, "parentId")
                .map_err(|_| invalid())?
                .filter(|parent| !parent.is_empty());
        }
        Ok(())
    }

    fn checked_record(&self, id: &str, expected: u64) -> Result<Record, EngineError> {
        if !self.loaded {
            return Err(EngineError::NotLoaded);
        }
        if self.refresh_error.is_some() {
            return Err(EngineError::RefreshRequired);
        }
        let record = self
            .records
            .get(id)
            .ok_or_else(|| EngineError::UnknownDocument(id.into()))?;
        if record.error.is_some() || self.pending_error(record).is_some() {
            return Err(EngineError::ReloadRequired(id.into()));
        }
        if record.revision != expected {
            return Err(EngineError::StaleRevision {
                expected,
                actual: record.revision,
            });
        }
        Ok(record.clone())
    }

    fn pending_error(&self, record: &Record) -> Option<&CommitError> {
        self.pending_creations
            .values()
            .find(|pending| {
                pending
                    .error
                    .context
                    .created
                    .as_ref()
                    .is_some_and(|created| created.id == record.entry.storage_id)
            })
            .map(|pending| &pending.error)
    }

    fn record_info(&self, record: &Record) -> DocumentInfo {
        let mut info = record.info();
        if let Some(error) = self.pending_error(record) {
            info.state = DocumentState::NeedsReload;
            info.undo_id = None;
            info.commit_error = Some(error.clone());
        }
        info
    }

    /// Drop a removed document and any capture alias that pointed at it.
    fn forget(&mut self, logical_id: &str) {
        self.records.remove(logical_id);
        self.capture_aliases.retain(|_, id| id != logical_id);
    }

    fn capture_candidate(&self, key: &str) -> Result<Option<Record>, EngineError> {
        if let Some(pending) = self.pending_creations.get(key) {
            return Err(EngineError::UnresolvedCreation(pending.error.clone()));
        }
        let alias = self.capture_aliases.get(key);
        if let Some(issue) = self.issues.iter().find(|issue| {
            issue.kind != LoadIssueKind::ConflictCopy
                && (title_key(&issue.entry.filename) == key
                    || alias == Some(&issue.entry.logical_id))
        }) {
            return Err(EngineError::TitleConflict(issue.entry.filename.clone()));
        }
        let candidates: Vec<_> = self
            .records
            .values()
            .filter(|record| {
                title_key(&record.entry.filename) == key || alias == Some(&record.entry.logical_id)
            })
            .collect();
        match candidates.as_slice() {
            [] => Ok(None),
            [record] => {
                if let Some(error) = self.pending_error(record) {
                    return Err(EngineError::UnresolvedCreation(error.clone()));
                }
                Ok(Some((*record).clone()))
            }
            _ => Err(EngineError::TitleConflict(
                candidates
                    .iter()
                    .map(|record| record.entry.filename.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )),
        }
    }

    /// A loaded repertoire is complete. Known one-offs need only the verified
    /// one-file commit, never a whole-vault reread. Misses/unavailable candidates
    /// refresh before allocating, and stale matched bytes still fail at commit.
    fn prepare_capture(&mut self, key: &str) -> Result<Option<Record>, EngineError> {
        let refreshed = !self.loaded
            || self.refresh_error.is_some()
            || self.pending_creations.contains_key(key);
        if refreshed {
            self.refresh()?;
        }
        let candidate = self.capture_candidate(key);
        if matches!(&candidate, Ok(Some(record)) if record.error.is_none()) || refreshed {
            return candidate;
        }
        self.refresh()?;
        self.capture_candidate(key)
    }

    fn create(
        &mut self,
        creation: PreparedCreation,
        key: String,
    ) -> Result<CaptureResult, EngineError> {
        let revision = next_revision(self.revision)?;
        let receipt = match storage::commit_create(&mut self.storage, &creation) {
            Ok(receipt) => receipt,
            Err(error) => {
                if error.context.write_may_have_occurred {
                    if let Some(created) = &error.context.created {
                        self.capture_aliases
                            .insert(key.clone(), created.logical_id.clone());
                    }
                    self.pending_creations.insert(
                        key,
                        PendingCreation {
                            expected: creation.document,
                            error: error.clone(),
                        },
                    );
                    self.revision = revision;
                }
                return Err(EngineError::Commit(error));
            }
        };
        // Policy receipts for creation always include the actual adapter identity.
        let created = receipt
            .created
            .as_ref()
            .expect("verified creation identity");
        self.capture_aliases.insert(key, created.logical_id.clone());
        self.revision = revision;
        let collides = |entry: &ListedDocument| {
            entry.logical_id == created.logical_id
                || entry.storage_id == created.id
                || title_key(&entry.filename) == title_key(&created.filename)
        };
        if self.records.values().any(|record| collides(&record.entry))
            || self.issues.iter().any(|issue| collides(&issue.entry))
        {
            let warning = format!(
                "Created {} at {}, but provider returned a colliding identity/name; inspect and refresh before further saves",
                created.filename, created.id
            );
            self.publication_warning = Some(warning.clone());
            self.refresh_error = Some(BackendError::InvalidIdentity(warning.clone()));
            return Ok(CaptureResult {
                outcome: CaptureOutcome::Created,
                revision,
                receipt,
                document: None,
                publication_warning: Some(warning),
            });
        }
        let record = Record {
            entry: ListedDocument {
                logical_id: created.logical_id.clone(),
                storage_id: created.id.clone(),
                filename: created.filename.clone(),
            },
            document: receipt.document.clone(),
            revision,
            error: None,
            undo: Vec::new(),
        };
        let info = record.info();
        self.records.insert(record.entry.logical_id.clone(), record);
        Ok(CaptureResult {
            outcome: CaptureOutcome::Created,
            revision,
            receipt,
            document: Some(info),
            publication_warning: None,
        })
    }

    fn commit(
        &mut self,
        mut record: Record,
        replacement: Document,
        mode: CommitMode,
    ) -> Result<OperationResult, EngineError> {
        let revision = next_revision(self.revision)?;
        let receipt = match storage::commit_update(
            &mut self.storage,
            &record.entry.storage_id,
            &record.document,
            &replacement,
        ) {
            Ok(receipt) => receipt,
            Err(error) => {
                if error.kind == FailureKind::StaleSource
                    || error.context.write_may_have_occurred
                    || error.phase == Phase::ReadSource
                {
                    record.revision = revision;
                    record.error = Some(error.clone());
                    record.undo.clear();
                    self.revision = revision;
                    self.records.insert(record.entry.logical_id.clone(), record);
                }
                return Err(EngineError::Commit(error));
            }
        };
        if receipt.document != record.document {
            record.document = receipt.document.clone();
            record.revision = revision;
            match mode {
                CommitMode::Undo => {
                    record.undo.pop();
                }
                CommitMode::Maintenance => record.undo.clear(),
                CommitMode::User(undo) => {
                    if let Some(token) = undo {
                        record.undo.push(UndoEntry {
                            id: revision,
                            token,
                        });
                        if record.undo.len() > UNDO_LIMIT {
                            record.undo.remove(0);
                        }
                    }
                }
            }
            self.revision = revision;
        }
        let document = record.info();
        self.records.insert(record.entry.logical_id.clone(), record);
        Ok(OperationResult {
            revision: self.revision,
            document,
            receipt,
        })
    }
}

fn next_revision(revision: u64) -> Result<u64, EngineError> {
    revision
        .checked_add(1)
        .ok_or(EngineError::RevisionExhausted)
}
fn title_key(filename: &str) -> String {
    creation::task_filename(filename).to_lowercase()
}
fn micros(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)
}
