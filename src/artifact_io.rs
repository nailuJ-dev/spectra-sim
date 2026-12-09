//! Bounded file operations for trusted application directories.
//!
//! These helpers do not implement a sandbox against hostile local writers.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Result, SimError};

/// Hard limit on in-memory file transfers through this module.
pub const MAX_TRANSFER_BYTES: usize = 32 * 1024 * 1024;
const TEMP_ATTEMPTS: usize = 32;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn io_at(error: io::Error, path: &Path) -> SimError {
    SimError::Io(io::Error::new(
        error.kind(),
        format!("{}: {error}", path.display()),
    ))
}

fn invalid_file(path: &Path) -> SimError {
    io_at(
        io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file"),
        path,
    )
}

pub(crate) fn check_limit(max: usize) -> Result<()> {
    if max > MAX_TRANSFER_BYTES {
        return Err(SimError::DimensionLimit {
            actual: max,
            max: MAX_TRANSFER_BYTES,
        });
    }
    Ok(())
}

/// Read a regular file, following trusted symlinks as the CLI historically did.
///
/// Check the file type before opening and again on the opened handle. A local
/// writer changing the path concurrently can still race the pre-open check.
/// The caller must control the path and its ancestors. Reads are capped even
/// if the file grows. This is not a timeout or an OS quota.
pub fn read_regular_bounded(path: &Path, max: usize) -> Result<Vec<u8>> {
    check_limit(max)?;
    let metadata = fs::metadata(path).map_err(|error| io_at(error, path))?;
    if !metadata.is_file() {
        return Err(invalid_file(path));
    }
    let file = File::open(path).map_err(|error| io_at(error, path))?;
    let metadata = file.metadata().map_err(|error| io_at(error, path))?;
    if !metadata.is_file() {
        return Err(invalid_file(path));
    }
    if metadata.len() > max as u64 {
        return Err(SimError::DimensionLimit {
            actual: usize::try_from(metadata.len()).unwrap_or(usize::MAX),
            max,
        });
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_at(error, path))?;
    if bytes.len() > max {
        return Err(SimError::DimensionLimit {
            actual: bytes.len(),
            max,
        });
    }
    Ok(bytes)
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    let invalid = || SimError::InvalidArgument("invalid portable artifact name".into());
    if name.is_empty()
        || name.len() > 128
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(invalid());
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(invalid());
    }
    Ok(())
}

/// The destination was published. A false cleanup flag means that removal of
/// the temporary directory entry failed and may need operator attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishOutcome {
    pub temporary_removed: bool,
}

/// A caller-controlled, existing directory for flat portable artifact names.
///
/// The root and its ancestors must not be writable by hostile local users.
/// Only the leaf names are treated as untrusted. Do not use this as a sandbox.
#[derive(Debug, Clone)]
pub struct ArtifactDirectory {
    root: PathBuf,
}

impl ArtifactDirectory {
    pub fn open(root: &Path) -> Result<Self> {
        let root = fs::canonicalize(root).map_err(|error| io_at(error, root))?;
        let metadata = fs::metadata(&root).map_err(|error| io_at(error, &root))?;
        if !metadata.is_dir() {
            return Err(SimError::InvalidArgument(
                "artifact root must be an existing directory".into(),
            ));
        }
        Ok(Self { root })
    }

    fn destination(&self, name: &str) -> Result<PathBuf> {
        validate_name(name)?;
        Ok(self.root.join(name))
    }

    /// Reject leaf symlinks and special files before bounded reading.
    pub fn read(&self, name: &str, max: usize) -> Result<Vec<u8>> {
        let path = self.destination(name)?;
        let metadata = fs::symlink_metadata(&path).map_err(|error| io_at(error, &path))?;
        if !metadata.is_file() {
            return Err(invalid_file(&path));
        }
        read_regular_bounded(&path, max)
    }

    /// Publish complete bytes at a new name, never overwriting an existing entry.
    ///
    /// The temporary file is exclusively created in the same directory and
    /// synced before a hard link publishes it. Unsupported filesystems fail
    /// closed. No directory fsync or crash-durable transaction is promised.
    pub fn publish_new(&self, name: &str, bytes: &[u8], max: usize) -> Result<PublishOutcome> {
        let destination = self.destination(name)?;
        check_limit(max)?;
        if bytes.len() > max {
            return Err(SimError::DimensionLimit {
                actual: bytes.len(),
                max,
            });
        }
        let (mut file, mut temporary) = TemporaryFile::create(&self.root)?;
        let path = temporary.path.as_path();
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        // Close before error propagation so cleanup can unlink on Windows.
        drop(file);
        written.map_err(|error| io_at(error, path))?;
        fs::hard_link(path, &destination).map_err(|error| io_at(error, &destination))?;
        let temporary_removed = fs::remove_file(path).is_ok();
        temporary.removed = temporary_removed;
        Ok(PublishOutcome { temporary_removed })
    }
}

#[derive(Debug)]
struct TemporaryFile {
    path: PathBuf,
    removed: bool,
}

impl TemporaryFile {
    fn create(root: &Path) -> Result<(File, Self)> {
        for _ in 0..TEMP_ATTEMPTS {
            let id = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let name = format!(".spectra-tmp-{}-{id}", std::process::id());
            let path = root.join(name);
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => {
                    return Ok((
                        file,
                        Self {
                            path,
                            removed: false,
                        },
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_at(error, &path)),
            }
        }
        Err(io_at(
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "temporary name attempts exhausted",
            ),
            root,
        ))
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if !self.removed {
            let _ = fs::remove_file(&self.path);
        }
    }
}
