//! Desktop adapter. Exclusive creation, verified recovery copies, same-directory
//! staged replacement, source recheck, preserved permissions and fsync. There is
//! still a race with unrelated processes between the final recheck and rename.
use super::{
    BackendError, CreatedDocument, DocumentStorage, Fingerprint, ListedDocument, RecoveryCopy,
    ReplacementMode, VaultStorage, usable_filename,
};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
const RECOVERY_DIRECTORY: &str = ".daylight-recovery";

pub struct FilesystemStorage {
    root: PathBuf,
}

impl VaultStorage for FilesystemStorage {
    fn list(&mut self) -> Result<Vec<ListedDocument>, BackendError> {
        let mut documents = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            // Include .md symlinks/nonregular entries so read() can report them,
            // rather than silently hiding an unsafe document.
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Err(BackendError::InvalidIdentity(
                    "vault contains a filename that is not UTF-8".into(),
                ));
            };
            if name.ends_with(".md") {
                documents.push(ListedDocument {
                    logical_id: name.into(),
                    storage_id: name.into(),
                    filename: name.into(),
                });
            }
        }
        documents.sort_by(|a, b| a.logical_id.cmp(&b.logical_id));
        Ok(documents)
    }
}

impl FilesystemStorage {
    /// Root must already exist. Opening a configured vault never creates an
    /// accidental empty vault at an obsolete/default path.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, BackendError> {
        let root = root.as_ref().canonicalize()?;
        if !root.is_dir() {
            return Err(BackendError::InvalidIdentity(
                "vault root is not a directory".into(),
            ));
        }
        Ok(Self { root })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Remove recovery copies older than `max_age`. They live inside the synced
    /// vault, so without retention they grow forever on every device. The age is
    /// the copy's own write time (a disposable backup, not task data). Returns the
    /// number removed; a missing directory removes nothing.
    pub fn prune_recovery(&self, max_age: std::time::Duration) -> Result<usize, BackendError> {
        let directory = self.root.join(RECOVERY_DIRECTORY);
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let now = std::time::SystemTime::now();
        let mut removed = 0;
        for entry in entries {
            let entry = entry?;
            let metadata = entry.metadata()?;
            let old = metadata
                .modified()
                .ok()
                .and_then(|written| now.duration_since(written).ok())
                .is_some_and(|age| age > max_age);
            if metadata.is_file() && old {
                fs::remove_file(entry.path())?;
                removed += 1;
            }
        }
        Ok(removed)
    }
    fn path(&self, id: &str) -> Result<PathBuf, BackendError> {
        if !usable_filename(id) {
            return Err(BackendError::InvalidIdentity(id.into()));
        }
        Ok(self.root.join(id))
    }
    fn recovery_directory(&self) -> Result<PathBuf, BackendError> {
        let path = self.root.join(RECOVERY_DIRECTORY);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(BackendError::InvalidIdentity(
                "recovery directory is not an ordinary directory".into(),
            ));
        }
        Ok(path)
    }
}

impl DocumentStorage for FilesystemStorage {
    fn replacement_mode(&self) -> ReplacementMode {
        ReplacementMode::AtomicRename
    }

    fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, BackendError> {
        read_regular(&self.path(id)?)
    }

    fn backup(&mut self, _id: &str, original: &[u8]) -> Result<RecoveryCopy, BackendError> {
        let directory = self.recovery_directory()?;
        let (path, mut file) = unique_file(&directory, "recovery", "bak")?;
        file.write_all(original)?;
        file.sync_all()?;
        sync_directory(&directory)?;
        sync_directory(&self.root)?;
        Ok(RecoveryCopy {
            location: path.to_string_lossy().into_owned(),
        })
    }

    fn read_backup(&mut self, copy: &RecoveryCopy) -> Result<Vec<u8>, BackendError> {
        let path = PathBuf::from(&copy.location);
        if path.parent() != Some(self.root.join(RECOVERY_DIRECTORY).as_path()) {
            return Err(BackendError::InvalidIdentity(
                "recovery location is outside this vault".into(),
            ));
        }
        let metadata = fs::symlink_metadata(self.root.join(RECOVERY_DIRECTORY))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(BackendError::InvalidIdentity(
                "recovery directory changed".into(),
            ));
        }
        read_regular(&path)?.ok_or_else(|| BackendError::Io("Recovery copy is missing".into()))
    }

    fn replace(
        &mut self,
        id: &str,
        expected: &[u8],
        replacement: &[u8],
    ) -> Result<(), BackendError> {
        let path = self.path(id)?;
        let Some(current) = read_regular(&path)? else {
            return Err(BackendError::SourceChanged { actual: None });
        };
        if current != expected {
            return Err(BackendError::SourceChanged {
                actual: Some(Fingerprint::of(&current)),
            });
        }
        let permissions = fs::metadata(&path)?.permissions();
        let (stage, mut file) = unique_file(&self.root, ".daylight-stage", "tmp")?;
        let cleanup = StageGuard(stage);
        file.write_all(replacement)?;
        file.set_permissions(permissions)?;
        file.sync_all()?;
        let current = read_regular(&path)?;
        if current.as_deref() != Some(expected) {
            return Err(BackendError::SourceChanged {
                actual: current.as_deref().map(Fingerprint::of),
            });
        }
        fs::rename(&cleanup.0, &path)?;
        sync_directory(&self.root)?;
        Ok(())
    }

    fn delete(&mut self, id: &str, expected: &[u8]) -> Result<(), BackendError> {
        let path = self.path(id)?;
        let current = read_regular(&path)?;
        if current.as_deref() != Some(expected) {
            return Err(BackendError::SourceChanged {
                actual: current.as_deref().map(Fingerprint::of),
            });
        }
        fs::remove_file(&path)?;
        sync_directory(&self.root)?;
        Ok(())
    }

    fn create_new(
        &mut self,
        filename: &str,
        content: &[u8],
    ) -> Result<CreatedDocument, BackendError> {
        let path = self.path(filename)?;
        let mut file = match private_options().create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(BackendError::AlreadyExists);
            }
            Err(error) => return Err(error.into()),
        };
        let created = CreatedDocument {
            logical_id: filename.into(),
            id: filename.into(),
            filename: filename.into(),
        };
        let mut write = || -> Result<(), std::io::Error> {
            file.write_all(content)?;
            file.sync_all()?;
            sync_directory(&self.root)
        };
        write().map_err(|error| BackendError::CreationFailed {
            created: created.clone(),
            message: error.to_string(),
        })?;
        Ok(created)
    }
}

fn read_regular(path: &Path) -> Result<Option<Vec<u8>>, BackendError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(BackendError::InvalidIdentity(
            "document is not an ordinary file".into(),
        ));
    }
    Ok(Some(fs::read(path)?))
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn unique_file(
    directory: &Path,
    prefix: &str,
    extension: &str,
) -> Result<(PathBuf, File), BackendError> {
    loop {
        let suffix = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        // Recovery files may sync between devices. PID/counter alone can repeat
        // on another host; add an operational nonce, independent of task dates.
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| BackendError::Io(error.to_string()))?
            .as_nanos();
        let path = directory.join(format!(
            "{prefix}-{nonce}-{}-{suffix}.{extension}",
            std::process::id()
        ));
        match private_options().create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

fn sync_directory(path: &Path) -> Result<(), std::io::Error> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

struct StageGuard(PathBuf);
impl Drop for StageGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
