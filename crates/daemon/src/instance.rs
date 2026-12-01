//! Single instance: an exclusive lock on a file in the local data dir.
//! The OS releases it when the process exits, even after a crash.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

use anyhow::{Context, Result};

/// Held for the life of the process.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

/// `Ok(None)` if another instance holds the lock.
pub fn acquire(path: &Path) -> Result<Option<InstanceLock>> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(InstanceLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("locking {}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_lock_fails_until_first_is_dropped() {
        let path = std::env::temp_dir().join(format!("openperiph-lock-{}", std::process::id()));
        let first = acquire(&path).unwrap();
        assert!(first.is_some());
        assert!(acquire(&path).unwrap().is_none());
        drop(first);
        assert!(acquire(&path).unwrap().is_some());
        let _ = std::fs::remove_file(path);
    }
}
