//! Inter-process write lock over a data directory.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;

use crate::error::DbResult;

const LOCK_FILE: &str = ".lock";

/// Exclusive lock on a database directory, released when dropped.
///
/// Every process (and every engine within a process) must hold it while
/// modifying files, so that writers never overwrite each other's changes.
#[derive(Debug)]
pub struct DbLock {
    _file: File,
}

impl DbLock {
    /// Block until the lock is available.
    pub fn acquire(data_path: &str) -> DbResult<Self> {
        let path = Path::new(data_path).join(LOCK_FILE);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            // Created by another user: locking only needs it open for reading
            .or_else(|e| match e.kind() {
                ErrorKind::PermissionDenied => File::open(&path),
                _ => Err(e),
            })?;
        file.lock()?;
        Ok(DbLock { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[cfg(unix)]
    #[test]
    fn lock_file_without_write_permission_can_still_be_locked() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        drop(DbLock::acquire(dir.path()).unwrap());
        let path = Path::new(dir.path()).join(LOCK_FILE);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();

        assert!(DbLock::acquire(dir.path()).is_ok());
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot block on flock")]
    fn second_holder_waits_until_release() {
        let dir = TempDir::new();
        let first = DbLock::acquire(dir.path()).unwrap();

        let (tx, rx) = mpsc::channel();
        let path = dir.path().to_string();
        let waiter = thread::spawn(move || {
            let _second = DbLock::acquire(&path).unwrap();
            tx.send(()).unwrap();
        });

        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        drop(first);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        waiter.join().unwrap();
    }
}
