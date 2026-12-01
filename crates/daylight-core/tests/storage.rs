use daylight_core::commands::{Command, prepare};
use daylight_core::creation::{self, TaskDraft};
use daylight_core::document::Document;
use daylight_core::habits::parse_day;
use daylight_core::storage::*;
use std::collections::BTreeMap;

const ID: &str = "Task.md";
const STAMP: &str = "2026-11-24T12:00:00-05:00";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    ReadSource,
    Backup,
    BackupRead,
    BackupCorrupt,
    ChangedDuringBackup,
    DeletedDuringBackup,
    LateConflict,
    Replace,
    PartialReplace,
    Readback,
    Mismatch,
    DeletedAfterWrite,
    CreateWrite,
    CreateMismatch,
    CreateReadback,
    CreateMissing,
    ProviderRename,
    ProviderNoExtension,
}

struct MemoryStorage {
    documents: BTreeMap<String, Vec<u8>>,
    backups: BTreeMap<String, Vec<u8>>,
    fault: Fault,
    reads: usize,
    replacements: usize,
    creations: usize,
    mode: ReplacementMode,
}

impl MemoryStorage {
    fn new(document: &Document, fault: Fault) -> Self {
        Self {
            documents: BTreeMap::from([(ID.into(), document.raw().as_bytes().to_vec())]),
            backups: BTreeMap::new(),
            fault,
            reads: 0,
            replacements: 0,
            creations: 0,
            mode: ReplacementMode::RecoverableOverwrite,
        }
    }
}

impl DocumentStorage for MemoryStorage {
    fn replacement_mode(&self) -> ReplacementMode {
        self.mode
    }
    fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
        self.reads += 1;
        if (self.fault == Fault::ReadSource && self.reads == 1)
            || (self.fault == Fault::Readback && self.reads == 3)
            || (self.fault == Fault::CreateReadback && self.creations > 0)
        {
            return Err(BackendError::Io("injected read failure".into()));
        }
        if self.fault == Fault::CreateMissing && self.creations > 0 {
            return Ok(None);
        }
        Ok(self.documents.get(id).cloned())
    }
    fn backup(&mut self, id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError> {
        if self.fault == Fault::Backup {
            return Err(BackendError::Io("backup denied".into()));
        }
        let location = format!("backup-{}", self.backups.len());
        self.backups.insert(location.clone(), original.to_vec());
        if self.fault == Fault::ChangedDuringBackup {
            self.documents
                .insert(id.into(), b"external update".to_vec());
        }
        if self.fault == Fault::DeletedDuringBackup {
            self.documents.remove(id);
        }
        Ok(RecoveryCopy { location })
    }
    fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError> {
        if self.fault == Fault::BackupRead {
            return Err(BackendError::Io("backup unreadable".into()));
        }
        if self.fault == Fault::BackupCorrupt {
            return Ok(b"corrupt backup".to_vec());
        }
        Ok(self.backups[&copy.location].clone())
    }
    fn replace(
        &mut self,
        id: &str,
        _expected: &[u8],
        replacement: &[u8],
    ) -> Result<(), BackendError> {
        self.replacements += 1;
        if self.fault == Fault::LateConflict {
            self.documents
                .insert(id.into(), b"late external update".to_vec());
            return Err(BackendError::SourceChanged {
                actual: Some(Fingerprint::of(b"late external update")),
            });
        }
        if self.fault == Fault::Replace {
            return Err(BackendError::Io("replace denied".into()));
        }
        if self.fault == Fault::PartialReplace {
            self.documents
                .insert(id.into(), replacement[..replacement.len() / 2].to_vec());
            return Err(BackendError::Io("interrupted after truncation".into()));
        }
        self.documents.insert(
            id.into(),
            if self.fault == Fault::Mismatch {
                b"wrong bytes".to_vec()
            } else {
                replacement.to_vec()
            },
        );
        if self.fault == Fault::DeletedAfterWrite {
            self.documents.remove(id);
        }
        Ok(())
    }
    fn create_new(
        &mut self,
        filename: &str,
        bytes: &[u8],
    ) -> Result<CreatedDocument, BackendError> {
        if self.documents.contains_key(filename) {
            return Err(BackendError::AlreadyExists);
        }
        self.creations += 1;
        let created = match self.fault {
            Fault::ProviderRename => CreatedDocument {
                logical_id: "Cleaned (1).md".into(),
                id: "content://provider/42".into(),
                filename: "Cleaned (1).md".into(),
            },
            Fault::ProviderNoExtension => CreatedDocument {
                logical_id: "No extension".into(),
                id: "content://provider/42".into(),
                filename: "No extension".into(),
            },
            _ => CreatedDocument {
                logical_id: filename.into(),
                id: filename.into(),
                filename: filename.into(),
            },
        };
        if self.fault == Fault::CreateWrite {
            self.documents
                .insert(created.id.clone(), b"partial".to_vec());
            return Err(BackendError::CreationFailed {
                created,
                message: "provider failed after allocation".into(),
            });
        }
        self.documents.insert(
            created.id.clone(),
            if self.fault == Fault::CreateMismatch {
                b"wrong bytes".to_vec()
            } else {
                bytes.to_vec()
            },
        );
        Ok(created)
    }
}

fn original() -> Document {
    Document::parse(include_str!("fixtures/preserved.md")).unwrap()
}
fn updated(document: &Document) -> Document {
    prepare(
        document,
        &Command::Complete {
            date: parse_day("2026-11-24").unwrap(),
        },
        STAMP,
    )
    .unwrap()
    .document
}
fn creation() -> creation::PreparedCreation {
    creation::task(
        "New task",
        &TaskDraft::default(),
        parse_day("2026-11-24").unwrap(),
        STAMP,
    )
    .unwrap()
}

#[test]
fn verified_commit_returns_the_document_only_after_all_phases() {
    for mode in [
        ReplacementMode::AtomicRename,
        ReplacementMode::RecoverableOverwrite,
    ] {
        let original = original();
        let updated = updated(&original);
        let mut storage = MemoryStorage::new(&original, Fault::None);
        storage.mode = mode;
        let receipt = commit_update(&mut storage, ID, &original, &updated).unwrap();
        assert_eq!(receipt.outcome, CommitOutcome::Replaced);
        assert_eq!(receipt.document, updated);
        assert_eq!(storage.documents[ID], updated.raw().as_bytes());
        assert_eq!(
            storage
                .read_backup(receipt.recovery.as_ref().unwrap())
                .unwrap(),
            original.raw().as_bytes()
        );
        assert_eq!(receipt.replacement_mode, mode);
        assert_eq!(
            receipt.fingerprint,
            Fingerprint::of(updated.raw().as_bytes())
        );
        assert_eq!(
            receipt
                .timings
                .iter()
                .map(|step| step.phase)
                .collect::<Vec<_>>(),
            [
                Phase::ReadSource,
                Phase::Backup,
                Phase::VerifyBackup,
                Phase::RecheckSource,
                Phase::Replace,
                Phase::VerifyWrite
            ]
        );
    }
}

#[test]
fn no_op_checks_source_but_does_not_backup_or_replace() {
    let original = original();
    let mut storage = MemoryStorage::new(&original, Fault::Backup);
    let receipt = commit_update(&mut storage, ID, &original, &original).unwrap();
    assert_eq!(receipt.outcome, CommitOutcome::Unchanged);
    assert_eq!(storage.reads, 1);
    assert!(storage.backups.is_empty());
    assert_eq!(storage.replacements, 0);
    storage
        .documents
        .insert(ID.into(), b"changed source".to_vec());
    assert_eq!(
        commit_update(&mut storage, ID, &original, &original)
            .unwrap_err()
            .kind,
        FailureKind::StaleSource
    );
}

#[test]
fn changed_and_deleted_sources_are_refused_before_backup() {
    let original = original();
    let updated = updated(&original);
    for actual in [Some(b"external".to_vec()), None] {
        let mut storage = MemoryStorage::new(&original, Fault::None);
        if let Some(bytes) = actual.clone() {
            storage.documents.insert(ID.into(), bytes);
        } else {
            storage.documents.remove(ID);
        }
        let error = commit_update(&mut storage, ID, &original, &updated).unwrap_err();
        assert_eq!(error.phase, Phase::ReadSource);
        assert_eq!(error.kind, FailureKind::StaleSource);
        assert_eq!(
            error.context.observed,
            actual.as_deref().map(Fingerprint::of)
        );
        assert!(!error.context.write_may_have_occurred);
        assert!(storage.backups.is_empty());
        assert_eq!(storage.replacements, 0);
    }
}

#[test]
fn initial_read_and_backup_failures_leave_source_untouched() {
    let original = original();
    let updated = updated(&original);
    for (fault, phase) in [
        (Fault::ReadSource, Phase::ReadSource),
        (Fault::Backup, Phase::Backup),
        (Fault::BackupRead, Phase::VerifyBackup),
    ] {
        let mut storage = MemoryStorage::new(&original, fault);
        let error = commit_update(&mut storage, ID, &original, &updated).unwrap_err();
        assert_eq!(error.phase, phase);
        assert_eq!(error.kind, FailureKind::Backend);
        assert!(!error.context.write_may_have_occurred);
        assert!(!error.context.recovery_verified);
        assert_eq!(storage.documents[ID], original.raw().as_bytes());
        assert_eq!(storage.replacements, 0);
    }
}

#[test]
fn corrupt_recovery_copy_stops_the_write_before_replacement() {
    let original = original();
    let mut storage = MemoryStorage::new(&original, Fault::BackupCorrupt);
    let error = commit_update(&mut storage, ID, &original, &updated(&original)).unwrap_err();
    assert_eq!(error.phase, Phase::VerifyBackup);
    assert_eq!(error.kind, FailureKind::BackupMismatch);
    assert!(error.context.recovery.is_some());
    assert!(!error.context.recovery_verified);
    assert_eq!(storage.replacements, 0);
    assert_eq!(storage.documents[ID], original.raw().as_bytes());
}

#[test]
fn source_is_rechecked_after_backup_and_external_edits_are_not_overwritten() {
    let original = original();
    for fault in [Fault::ChangedDuringBackup, Fault::DeletedDuringBackup] {
        let mut storage = MemoryStorage::new(&original, fault);
        let error = commit_update(&mut storage, ID, &original, &updated(&original)).unwrap_err();
        assert_eq!(error.phase, Phase::RecheckSource);
        assert_eq!(error.kind, FailureKind::StaleSource);
        assert!(error.context.recovery_verified);
        assert_eq!(storage.replacements, 0);
        assert_eq!(
            storage
                .read_backup(error.context.recovery.as_ref().unwrap())
                .unwrap(),
            original.raw().as_bytes()
        );
        if fault == Fault::DeletedDuringBackup {
            assert!(!storage.documents.contains_key(ID));
        } else {
            assert_eq!(storage.documents[ID], b"external update");
        }
    }
}

#[test]
fn adapter_final_source_check_can_reject_a_late_conflict() {
    let original = original();
    let mut storage = MemoryStorage::new(&original, Fault::LateConflict);
    let error = commit_update(&mut storage, ID, &original, &updated(&original)).unwrap_err();
    assert_eq!(error.phase, Phase::Replace);
    assert_eq!(error.kind, FailureKind::StaleSource);
    assert!(!error.context.write_may_have_occurred);
    assert!(error.context.recovery_verified);
    assert_eq!(storage.documents[ID], b"late external update");
}

#[test]
fn denied_or_partial_replacement_retains_a_verified_original_and_reports_uncertainty() {
    let original = original();
    for fault in [Fault::Replace, Fault::PartialReplace] {
        let mut storage = MemoryStorage::new(&original, fault);
        let error = commit_update(&mut storage, ID, &original, &updated(&original)).unwrap_err();
        assert_eq!(error.phase, Phase::Replace);
        assert_eq!(error.kind, FailureKind::Backend);
        assert!(error.context.write_may_have_occurred);
        assert!(error.context.recovery_verified);
        assert_eq!(
            storage
                .read_backup(error.context.recovery.as_ref().unwrap())
                .unwrap(),
            original.raw().as_bytes()
        );
        if fault == Fault::PartialReplace {
            assert_ne!(storage.documents[ID], original.raw().as_bytes());
        }
    }
}

#[test]
fn readback_failure_mismatch_or_missing_source_never_returns_a_success_receipt() {
    let original = original();
    for fault in [Fault::Readback, Fault::Mismatch, Fault::DeletedAfterWrite] {
        let mut storage = MemoryStorage::new(&original, fault);
        let error = commit_update(&mut storage, ID, &original, &updated(&original)).unwrap_err();
        assert_eq!(error.phase, Phase::VerifyWrite);
        assert!(error.context.write_may_have_occurred);
        assert!(error.context.recovery_verified);
        assert_eq!(
            error.context.timings.last().unwrap().phase,
            Phase::VerifyWrite
        );
        assert_eq!(
            storage
                .read_backup(error.context.recovery.as_ref().unwrap())
                .unwrap(),
            original.raw().as_bytes()
        );
    }
}

#[test]
fn create_uses_the_actual_provider_name_and_opaque_identity() {
    let original = original();
    let mut storage = MemoryStorage::new(&original, Fault::ProviderRename);
    let candidate = creation();
    let receipt = commit_create(&mut storage, &candidate).unwrap();
    assert_eq!(receipt.outcome, CommitOutcome::Created);
    assert_eq!(receipt.document_id, "content://provider/42");
    assert_eq!(receipt.created.unwrap().filename, "Cleaned (1).md");
    assert_eq!(receipt.document, candidate.document);
    assert_eq!(storage.documents[ID], original.raw().as_bytes());
    assert!(receipt.recovery.is_none());
    assert_eq!(
        receipt
            .timings
            .iter()
            .map(|step| step.phase)
            .collect::<Vec<_>>(),
        [Phase::Create, Phase::VerifyCreate]
    );
}

#[test]
fn creating_an_existing_name_does_not_overwrite_or_fork_it_in_the_policy() {
    let original = original();
    let mut storage = MemoryStorage::new(&original, Fault::None);
    let mut candidate = creation();
    candidate.filename = ID.into();
    let error = commit_create(&mut storage, &candidate).unwrap_err();
    assert_eq!(error.kind, FailureKind::AlreadyExists);
    assert!(!error.context.write_may_have_occurred);
    assert_eq!(storage.documents[ID], original.raw().as_bytes());
    assert_eq!(storage.creations, 0);
}

#[test]
fn failed_new_object_writes_and_verification_keep_its_actual_location_visible() {
    for fault in [
        Fault::CreateWrite,
        Fault::CreateMismatch,
        Fault::CreateReadback,
        Fault::CreateMissing,
        Fault::ProviderNoExtension,
    ] {
        let original = original();
        let mut storage = MemoryStorage::new(&original, fault);
        let error = commit_create(&mut storage, &creation()).unwrap_err();
        let created = error.context.created.as_ref().unwrap();
        assert!(error.context.write_may_have_occurred);
        assert!(storage.documents.contains_key(&created.id));
        assert_eq!(storage.documents[ID], original.raw().as_bytes());
        assert!(error.context.recovery.is_none());
        assert!(matches!(error.phase, Phase::Create | Phase::VerifyCreate));
    }
}

#[test]
fn invalid_new_names_fail_before_any_backend_operation() {
    for filename in [
        "../Escape.md",
        "folder/Task.md",
        "No extension",
        "Task.sync-conflict-copy.md",
        "bad\0name.md",
    ] {
        let mut storage = MemoryStorage::new(&original(), Fault::None);
        let mut candidate = creation();
        candidate.filename = filename.into();
        let error = commit_create(&mut storage, &candidate).unwrap_err();
        assert_eq!(error.kind, FailureKind::InvalidIdentity);
        assert_eq!(storage.creations, 0);
        assert!(error.context.timings.is_empty());
    }
}

#[test]
fn fingerprints_use_known_vectors_and_do_not_replace_exact_source_checks() {
    assert_eq!(Fingerprint::of(b"").fnv1a64, 0xcbf29ce484222325);
    assert_eq!(Fingerprint::of(b"hello").fnv1a64, 0xa430d84680aabd0b);
    let original = original();
    let mut storage = MemoryStorage::new(&original, Fault::None);
    storage.documents.get_mut(ID).unwrap()[0] = b'!';
    let error = commit_update(&mut storage, ID, &original, &updated(&original)).unwrap_err();
    assert_eq!(error.kind, FailureKind::StaleSource);
    assert_eq!(
        error.context.expected_source.unwrap().bytes,
        error.context.observed.unwrap().bytes
    );
}
