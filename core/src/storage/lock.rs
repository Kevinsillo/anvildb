//! Inter-process write lock over a data directory.

use std::fs::{File, OpenOptions};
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
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(Path::new(data_path).join(LOCK_FILE))?;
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
