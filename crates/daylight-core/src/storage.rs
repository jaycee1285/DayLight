//! Shared verified-commit policy. Adapters perform storage primitives; this
//! module controls freshness, recovery verification and success publication.
//! Mutable access sequences calls within this operation, not across processes.
use crate::creation::PreparedCreation;
use crate::document::Document;
use std::fmt;
use std::time::Instant;

#[cfg(feature = "filesystem")]
pub mod filesystem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    pub fnv1a64: u64,
    pub bytes: usize,
}

impl Fingerprint {
    /// Diagnostics only. Freshness and verification compare the full bytes.
    pub fn of(bytes: &[u8]) -> Self {
        let mut hash = 0xcbf29ce484222325_u64;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        Self {
            fnv1a64: hash,
            bytes: bytes.len(),
        }
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "fnv1a64:{:016x}/{}B", self.fnv1a64, self.bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplacementMode {
    AtomicRename,
    RecoverableOverwrite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryCopy {
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedDocument {
    /// Must match the logical identity returned by subsequent vault listings.
    pub logical_id: String,
    pub id: String,
    pub filename: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendError {
    Io(String),
    InvalidIdentity(String),
    AlreadyExists,
    /// Only return this when the requested replacement was not performed.
    SourceChanged {
        actual: Option<Fingerprint>,
    },
    /// A new object was allocated but its write/durability step failed. Retain it
    /// and report the actual provider identity; never silently delete it.
    CreationFailed {
        created: CreatedDocument,
        message: String,
    },
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => f.write_str(message),
            Self::InvalidIdentity(message) => write!(f, "Invalid storage identity: {message}"),
            Self::AlreadyExists => {
                f.write_str("Destination already exists; nothing was overwritten")
            }
            Self::SourceChanged { .. } => f.write_str("Source changed before replacement"),
            Self::CreationFailed { created, message } => {
                write!(f, "New document retained at {}: {message}", created.id)
            }
        }
    }
}
impl std::error::Error for BackendError {}
impl From<std::io::Error> for BackendError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// Android implements these primitives through SAF; the desktop implementation
/// is behind `filesystem`. Never callback into a locked engine or wait on its UI
/// thread. IDs are opaque to this policy; logical row identity stays separate.
pub trait DocumentStorage {
    fn replacement_mode(&self) -> ReplacementMode;
    /// Return None only for confirmed absence; revoked grants, unsupported IDs
    /// and unreadable sources are errors, including recovery checks after create.
    fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError>;
    fn backup(&mut self, id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError>;
    fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError>;
    /// Recheck expected source as close to replacement as this adapter can.
    /// Never recreate a detected deleted source. No cross-process CAS is implied.
    fn replace(
        &mut self,
        id: &str,
        expected: &[u8],
        replacement: &[u8],
    ) -> Result<(), BackendError>;
    /// Allocate a genuinely new object, preserving existing objects. Return its
    /// actual provider name/IDs, which may differ from the requested filename.
    /// Its logical_id must agree with future VaultStorage::list results.
    fn create_new(
        &mut self,
        filename: &str,
        content: &[u8],
    ) -> Result<CreatedDocument, BackendError>;
    /// Remove a document only while its bytes still equal `expected`. Outright
    /// removal, no recovery copy (John, 2026-11-27: Syncthing versioning is the
    /// backup). Adapters that cannot delete keep this default.
    fn delete(&mut self, _id: &str, _expected: &[u8]) -> Result<(), BackendError> {
        Err(BackendError::Io(
            "This storage adapter does not support deleting documents".into(),
        ))
    }
}

/// Listing separates a portable logical identity from an adapter's opaque ID.
/// A successful list must be complete; never return a partial listing as success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedDocument {
    pub logical_id: String,
    pub storage_id: String,
    pub filename: String,
}

pub trait VaultStorage: DocumentStorage {
    fn list(&mut self) -> Result<Vec<ListedDocument>, BackendError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    ReadSource,
    Backup,
    VerifyBackup,
    RecheckSource,
    Replace,
    VerifyWrite,
    Create,
    VerifyCreate,
    Delete,
    VerifyDelete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhaseTiming {
    pub phase: Phase,
    pub micros: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    Backend,
    StaleSource,
    BackupMismatch,
    VerificationMismatch,
    AlreadyExists,
    InvalidIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitContext {
    pub document_id: String,
    pub expected_source: Option<Fingerprint>,
    pub intended: Fingerprint,
    pub observed: Option<Fingerprint>,
    pub recovery: Option<RecoveryCopy>,
    pub recovery_verified: bool,
    pub created: Option<CreatedDocument>,
    pub write_may_have_occurred: bool,
    pub timings: Vec<PhaseTiming>,
    pub backend: Option<BackendError>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitError {
    pub phase: Phase,
    pub kind: FailureKind,
    pub detail: String,
    pub context: Box<CommitContext>,
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} failed for {}: {}",
            self.phase, self.context.document_id, self.detail
        )
    }
}
impl std::error::Error for CommitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.context.backend.as_ref().map(|error| error as _)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitOutcome {
    Unchanged,
    Replaced,
    Created,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitReceipt {
    pub outcome: CommitOutcome,
    pub document_id: String,
    pub created: Option<CreatedDocument>,
    pub document: Document,
    pub fingerprint: Fingerprint,
    pub recovery: Option<RecoveryCopy>,
    pub replacement_mode: ReplacementMode,
    pub timings: Vec<PhaseTiming>,
}

struct Attempt {
    phase: Phase,
    context: CommitContext,
}

impl Attempt {
    fn new(id: &str, expected: Option<&[u8]>, intended: &[u8], phase: Phase) -> Self {
        Self {
            phase,
            context: CommitContext {
                document_id: id.into(),
                expected_source: expected.map(Fingerprint::of),
                intended: Fingerprint::of(intended),
                observed: None,
                recovery: None,
                recovery_verified: false,
                created: None,
                write_may_have_occurred: false,
                timings: Vec::new(),
                backend: None,
            },
        }
    }
    fn fail(&self, kind: FailureKind, detail: &str) -> CommitError {
        CommitError {
            phase: self.phase,
            kind,
            detail: detail.into(),
            context: Box::new(self.context.clone()),
        }
    }
    fn call<T>(
        &mut self,
        phase: Phase,
        call: impl FnOnce() -> Result<T, BackendError>,
    ) -> Result<T, CommitError> {
        self.phase = phase;
        let start = Instant::now();
        let result = call();
        self.context.timings.push(PhaseTiming {
            phase,
            micros: u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX),
        });
        result.map_err(|error| {
            let kind = match &error {
                BackendError::AlreadyExists => {
                    self.context.write_may_have_occurred = false;
                    FailureKind::AlreadyExists
                }
                BackendError::SourceChanged { actual } => {
                    self.context.write_may_have_occurred = false;
                    self.context.observed = *actual;
                    FailureKind::StaleSource
                }
                BackendError::InvalidIdentity(_) => FailureKind::InvalidIdentity,
                BackendError::CreationFailed { created, .. } => {
                    self.context.created = Some(created.clone());
                    self.context.document_id = created.id.clone();
                    FailureKind::Backend
                }
                BackendError::Io(_) => FailureKind::Backend,
            };
            let message = error.to_string();
            self.context.backend = Some(error);
            self.fail(kind, &message)
        })
    }
    fn check_source(&mut self, actual: Option<&[u8]>, expected: &[u8]) -> Result<(), CommitError> {
        self.context.observed = actual.map(Fingerprint::of);
        if actual == Some(expected) {
            Ok(())
        } else {
            Err(self.fail(
                FailureKind::StaleSource,
                "Source bytes differ from the loaded document; replacement was not attempted",
            ))
        }
    }
    fn receipt(
        self,
        outcome: CommitOutcome,
        document: &Document,
        mode: ReplacementMode,
    ) -> CommitReceipt {
        CommitReceipt {
            outcome,
            document_id: self.context.document_id,
            created: self.context.created,
            document: document.clone(),
            fingerprint: self.context.intended,
            recovery: self.context.recovery,
            replacement_mode: mode,
            timings: self.context.timings,
        }
    }
}

/// The only successful update result contains a verified document. A no-op still
/// checks the actual source but creates no backup and performs no replacement.
pub fn commit_update(
    storage: &mut impl DocumentStorage,
    id: &str,
    expected: &Document,
    replacement: &Document,
) -> Result<CommitReceipt, CommitError> {
    let before = expected.raw().as_bytes();
    let after = replacement.raw().as_bytes();
    let mode = storage.replacement_mode();
    let mut attempt = Attempt::new(id, Some(before), after, Phase::ReadSource);
    let current = attempt.call(Phase::ReadSource, || storage.read(id))?;
    attempt.check_source(current.as_deref(), before)?;
    if before == after {
        return Ok(attempt.receipt(CommitOutcome::Unchanged, replacement, mode));
    }
    let recovery = attempt.call(Phase::Backup, || storage.backup(id, before))?;
    attempt.context.recovery = Some(recovery.clone());
    let backup = attempt.call(Phase::VerifyBackup, || storage.read_backup(&recovery))?;
    attempt.context.observed = Some(Fingerprint::of(&backup));
    if backup != before {
        return Err(attempt.fail(
            FailureKind::BackupMismatch,
            "Recovery copy differs from the original; replacement was not attempted",
        ));
    }
    attempt.context.recovery_verified = true;
    let current = attempt.call(Phase::RecheckSource, || storage.read(id))?;
    attempt.check_source(current.as_deref(), before)?;
    attempt.context.write_may_have_occurred = true;
    attempt.context.observed = None;
    attempt.call(Phase::Replace, || storage.replace(id, before, after))?;
    let saved = attempt.call(Phase::VerifyWrite, || storage.read(id))?;
    attempt.context.observed = saved.as_deref().map(Fingerprint::of);
    if saved.as_deref() != Some(after) {
        return Err(attempt.fail(FailureKind::VerificationMismatch, "Readback does not match the intended document; inspect source and verified recovery copy"));
    }
    Ok(attempt.receipt(CommitOutcome::Replaced, replacement, mode))
}

pub fn commit_create(
    storage: &mut impl DocumentStorage,
    creation: &PreparedCreation,
) -> Result<CommitReceipt, CommitError> {
    let bytes = creation.document.raw().as_bytes();
    let mut attempt = Attempt::new(&creation.filename, None, bytes, Phase::Create);
    if !usable_filename(&creation.filename) {
        return Err(attempt.fail(
            FailureKind::InvalidIdentity,
            "New task filename must be one canonical .md filename",
        ));
    }
    attempt.context.write_may_have_occurred = true;
    let created = attempt.call(Phase::Create, || {
        storage.create_new(&creation.filename, bytes)
    })?;
    attempt.context.document_id = created.id.clone();
    attempt.context.created = Some(created.clone());
    if created.logical_id.is_empty() || created.id.is_empty() || !usable_filename(&created.filename)
    {
        return Err(attempt.fail(FailureKind::InvalidIdentity, "Provider returned an unusable document identity/name; new object retained for inspection"));
    }
    let saved = attempt.call(Phase::VerifyCreate, || storage.read(&created.id))?;
    attempt.context.observed = saved.as_deref().map(Fingerprint::of);
    if saved.as_deref() != Some(bytes) {
        return Err(attempt.fail(FailureKind::VerificationMismatch, "New document readback differs from the intended content; object retained for inspection"));
    }
    Ok(attempt.receipt(
        CommitOutcome::Created,
        &creation.document,
        storage.replacement_mode(),
    ))
}

/// Verified commit for a plain (non-frontmatter) document such as `context.md`.
/// `expected: None` means the file must not exist yet (exclusive create).
/// Same policy as `commit_update`: exact-byte freshness, verified backup before
/// replacing, readback after.
pub fn commit_text(
    storage: &mut impl DocumentStorage,
    id: &str,
    expected: Option<&[u8]>,
    intended: &[u8],
) -> Result<(), CommitError> {
    let Some(before) = expected else {
        let mut attempt = Attempt::new(id, None, intended, Phase::Create);
        attempt.context.write_may_have_occurred = true;
        let created = attempt.call(Phase::Create, || storage.create_new(id, intended))?;
        attempt.context.document_id = created.id.clone();
        let saved = attempt.call(Phase::VerifyCreate, || storage.read(&created.id))?;
        if saved.as_deref() != Some(intended) {
            return Err(attempt.fail(
                FailureKind::VerificationMismatch,
                "New file readback differs from the intended content",
            ));
        }
        return Ok(());
    };
    let mut attempt = Attempt::new(id, Some(before), intended, Phase::ReadSource);
    let current = attempt.call(Phase::ReadSource, || storage.read(id))?;
    attempt.check_source(current.as_deref(), before)?;
    if before == intended {
        return Ok(());
    }
    let recovery = attempt.call(Phase::Backup, || storage.backup(id, before))?;
    attempt.context.recovery = Some(recovery.clone());
    let backup = attempt.call(Phase::VerifyBackup, || storage.read_backup(&recovery))?;
    if backup != before {
        return Err(attempt.fail(
            FailureKind::BackupMismatch,
            "Recovery copy differs from the original; replacement was not attempted",
        ));
    }
    attempt.context.recovery_verified = true;
    attempt.context.write_may_have_occurred = true;
    attempt.call(Phase::Replace, || storage.replace(id, before, intended))?;
    let saved = attempt.call(Phase::VerifyWrite, || storage.read(id))?;
    if saved.as_deref() != Some(intended) {
        return Err(attempt.fail(
            FailureKind::VerificationMismatch,
            "Readback does not match the intended content; inspect the verified recovery copy",
        ));
    }
    Ok(())
}

/// Freshness-checked removal: the source must still hold the exact bytes the
/// caller saw, and a final read must confirm absence.
pub fn commit_delete(
    storage: &mut impl DocumentStorage,
    id: &str,
    expected: &Document,
) -> Result<(), CommitError> {
    let before = expected.raw().as_bytes();
    let mut attempt = Attempt::new(id, Some(before), b"", Phase::ReadSource);
    let current = attempt.call(Phase::ReadSource, || storage.read(id))?;
    attempt.check_source(current.as_deref(), before)?;
    attempt.context.write_may_have_occurred = true;
    attempt.call(Phase::Delete, || storage.delete(id, before))?;
    let after = attempt.call(Phase::VerifyDelete, || storage.read(id))?;
    if let Some(bytes) = after {
        attempt.context.observed = Some(Fingerprint::of(&bytes));
        return Err(attempt.fail(
            FailureKind::VerificationMismatch,
            "Document is still present after delete",
        ));
    }
    Ok(())
}

pub(crate) fn usable_filename(name: &str) -> bool {
    name.ends_with(".md")
        && name.len() > 3
        && !name.contains(".sync-conflict-")
        && !name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
}
