// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Single-instance guard for the GUI path.
//!
//! Autostart plus a manual launch must not create two layer surfaces. The
//! guard is a `flock` on a per-user lock file; the kernel releases it when the
//! process exits, so no stale lock survives a crash. Non-GUI commands
//! (`--check-css`, `--dump-layout`, `--migrate-config`) do not acquire it.

use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub struct InstanceGuard {
    _file: File,
    path: PathBuf,
}

impl InstanceGuard {
    /// Acquire the default lock, returning a clear error when another instance
    /// owns it.
    pub fn acquire() -> Result<Self> {
        Self::acquire_at(default_lock_path())
    }

    /// Acquire a specific lock path. Exposed for tests.
    pub fn acquire_at(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("opening instance lock {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file, path }),
            Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!(
                "another widdgyy instance is already running (lock: {})",
                path.display()
            ),
            Err(std::fs::TryLockError::Error(error)) => {
                Err(error).with_context(|| format!("locking instance file {}", path.display()))
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub fn default_lock_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("widdgyy.lock");
    }
    std::env::temp_dir().join(format!("widdgyy-{}.lock", user_id()))
}

fn user_id() -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(metadata) = std::fs::metadata("/proc/self") {
            return metadata.uid();
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::InstanceGuard;

    #[test]
    fn a_second_instance_cannot_take_the_lock() {
        let dir = std::env::temp_dir().join(format!("widdgyy-lock-test-{}", std::process::id()));
        let path = dir.join("widdgyy.lock");
        let _ = std::fs::remove_dir_all(&dir);
        let first = InstanceGuard::acquire_at(&path).expect("first lock");
        let second = InstanceGuard::acquire_at(&path);
        assert!(second.is_err(), "second instance acquired the lock");
        let message = format!("{:#}", second.err().unwrap());
        assert!(message.contains("already running"), "{message}");
        drop(first);
        // The kernel releases the lock with the file handle.
        let third = InstanceGuard::acquire_at(&path).expect("lock after release");
        drop(third);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
