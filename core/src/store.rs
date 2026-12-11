//! Shared state between the engine and its flush thread, and the rules that
//! keep memory and disk consistent across processes:
//!
//! - Files are only modified while holding the database lock ([`DbLock`]).
//! - A collection is re-read whenever its files changed since last seen.
//! - The lock is released only when there are no unflushed writes, so buffered
//!   changes can never be overwritten by (or overwrite) another process.
//! - Reads take no lock: files are replaced atomically.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use crate::buffer::WriteBuffer;
use crate::cache::lru_cache::LruCache;
use crate::collection::collection::{Collection, LazyCollection, Stamp};
use crate::collection::manager;
use crate::error::{DbError, DbResult};
use crate::storage::lock::DbLock;
use crate::storage::file_storage::Durability;
use crate::storage::metadata::DbMetadata;
use crate::storage::{codec, definition, file_storage, rekey};

pub type Collections = HashMap<String, LazyCollection>;

fn poisoned<T>(e: std::sync::PoisonError<T>) -> DbError {
    DbError::LockError(e.to_string())
}

pub struct Store {
    pub data_path: String,
    pub collections: Arc<RwLock<Collections>>,
    pub cache: Mutex<LruCache>,
    pub buffer: WriteBuffer,
    key: RwLock<Option<[u8; 32]>>,
    fsync: AtomicBool,
    /// Held while writing and for as long as there are unflushed writes.
    lock: Mutex<Option<DbLock>>,
}

impl Store {
    pub fn new(
        data_path: &str,
        collections: Collections,
        buffer: WriteBuffer,
        key: Option<[u8; 32]>,
    ) -> Self {
        Store {
            data_path: data_path.to_string(),
            collections: Arc::new(RwLock::new(collections)),
            cache: Mutex::new(LruCache::new()),
            buffer,
            key: RwLock::new(key),
            fsync: AtomicBool::new(false),
            lock: Mutex::new(None),
        }
    }

    pub fn key(&self) -> DbResult<Option<[u8; 32]>> {
        Ok(*self.key.read().map_err(poisoned)?)
    }

    pub fn set_key(&self, key: Option<[u8; 32]>) -> DbResult<()> {
        *self.key.write().map_err(poisoned)? = key;
        Ok(())
    }

    /// Key to write with. Another process may have changed the encryption of the
    /// database since it was opened, so the metadata on disk decides.
    pub fn write_key(&self) -> DbResult<Option<[u8; 32]>> {
        let (metadata, _) = DbMetadata::load(&self.data_path)?;
        if !metadata.encrypted {
            return Ok(None);
        }
        let key = self.key()?.ok_or(DbError::EncryptionRequired)?;
        if let Some(check) = metadata.check_key(&key) {
            check?;
        }
        Ok(Some(key))
    }

    /// Wait for writes to reach the device from now on.
    pub fn set_fsync(&self, fsync: bool) {
        self.fsync.store(fsync, Ordering::Relaxed);
    }

    pub fn durability(&self) -> Durability {
        if self.fsync.load(Ordering::Relaxed) {
            Durability::Disk
        } else {
            Durability::Os
        }
    }

    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
    }

    /// Run `f` while holding the database lock.
    pub fn exclusive<T>(&self, f: impl FnOnce() -> DbResult<T>) -> DbResult<T> {
        let mut lock: MutexGuard<Option<DbLock>> = self.lock.lock().map_err(poisoned)?;
        if lock.is_none() {
            let acquired = DbLock::acquire(&self.data_path)?;
            // Another process may have died while changing the encryption
            rekey::complete(&self.data_path)?;
            *lock = Some(acquired);
        }

        // A panic poisons this mutex, so this engine will not write again:
        // let go of the database lock for other processes
        let result = panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
            *lock = None;
            panic::resume_unwind(payload)
        });

        if !self.buffer.has_dirty() {
            *lock = None;
        }
        result
    }

    /// Return the collection as it currently is on disk (plus our own
    /// unflushed changes), loading or reloading it if needed.
    pub fn refresh<'a>(
        &self,
        collections: &'a mut Collections,
        name: &str,
    ) -> DbResult<&'a mut Collection> {
        manager::validate_name(name)?;
        let data = match fs::read(file_storage::collection_path(&self.data_path, name)) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                collections.remove(name);
                return Err(DbError::CollectionNotFound(name.to_string()));
            }
            Err(e) => return Err(e.into()),
        };
        let stamp = Stamp {
            data,
            definition: definition::read_raw(&self.data_path, name)?,
        };

        let up_to_date = matches!(
            collections.get(name),
            Some(LazyCollection::Loaded(col))
                if col.stamp.data == stamp.data && col.stamp.definition == stamp.definition
        );
        if !up_to_date {
            let col = manager::load_collection(name, stamp, self.key()?.as_ref())?;
            collections.insert(name.to_string(), LazyCollection::Loaded(col));
            self.clear_cache();
        }

        collections
            .get_mut(name)
            .and_then(|lc| lc.as_loaded_mut())
            .ok_or_else(|| DbError::CollectionNotFound(name.to_string()))
    }

    /// Write a collection's documents to disk. Requires the database lock.
    pub fn persist(
        &self,
        name: &str,
        col: &mut Collection,
        key: Option<&[u8; 32]>,
    ) -> DbResult<()> {
        let data = codec::encode_docs(&col.documents, key)?;
        file_storage::write_atomic(
            &file_storage::collection_path(&self.data_path, name),
            &data,
            self.durability(),
        )?;
        col.stamp.data = data;
        Ok(())
    }

    /// Apply a change to a collection's documents.
    ///
    /// `change` returns its result and the number of documents it modified, and
    /// must leave the collection untouched when it fails.
    pub fn write<T>(
        &self,
        name: &str,
        change: impl FnOnce(&mut Collection) -> DbResult<(T, usize)>,
    ) -> DbResult<T> {
        self.exclusive(|| {
            let key = self.write_key()?;
            let mut collections = self.collections.write().map_err(poisoned)?;
            let col = self.refresh(&mut collections, name)?;

            let (result, changed) = change(col)?;
            if changed == 0 {
                return Ok(result);
            }
            self.clear_cache();

            if self.buffer.mark_dirty(name, changed) {
                if let Err(e) = self.persist(name, col, key.as_ref()) {
                    // Without buffering the only pending change is the one that
                    // just failed: forget it so memory matches disk again.
                    if self.buffer.max_docs() <= 1 {
                        self.buffer.remove_collection(name);
                        collections.insert(name.to_string(), LazyCollection::Unloaded);
                    }
                    return Err(e);
                }
                self.buffer.remove_collection(name);
            }

            Ok(result)
        })
    }

    /// Change a collection's schema or indexes and persist the declaration.
    pub fn redefine(
        &self,
        name: &str,
        change: impl FnOnce(&mut Collection, Option<&[u8; 32]>) -> DbResult<()>,
    ) -> DbResult<()> {
        self.exclusive(|| {
            let key = self.write_key()?;
            let mut collections = self.collections.write().map_err(poisoned)?;
            let col = self.refresh(&mut collections, name)?;

            // The declaration must never get ahead of the documents on disk
            if self.buffer.is_dirty(name) {
                self.persist(name, col, key.as_ref())?;
                self.buffer.remove_collection(name);
            }

            change(col, key.as_ref())?;
            col.stamp.definition = definition::write(
                &self.data_path,
                name,
                &col.definition(),
                self.durability(),
            )?;
            Ok(())
        })
    }

    /// Write one collection if it has pending changes.
    pub fn flush_collection(&self, name: &str) -> DbResult<()> {
        if !self.buffer.is_dirty(name) {
            return Ok(());
        }
        self.exclusive(|| {
            let key = self.write_key()?;
            let mut collections = self.collections.write().map_err(poisoned)?;
            if let Some(LazyCollection::Loaded(col)) = collections.get_mut(name) {
                self.persist(name, col, key.as_ref())?;
            }
            self.buffer.remove_collection(name);
            Ok(())
        })
    }

    /// Write every collection with pending changes.
    pub fn flush(&self) -> DbResult<()> {
        if !self.buffer.has_dirty() {
            return Ok(());
        }
        self.exclusive(|| self.flush_pending())
    }

    /// Same as [`Store::flush`], for callers already holding the lock.
    pub fn flush_pending(&self) -> DbResult<()> {
        if !self.buffer.has_dirty() {
            return Ok(());
        }
        let key = self.write_key()?;
        let mut collections = self.collections.write().map_err(poisoned)?;
        let mut first_error = Ok(());

        for name in self.buffer.take_dirty() {
            if let Some(LazyCollection::Loaded(col)) = collections.get_mut(&name) {
                if let Err(e) = self.persist(&name, col, key.as_ref()) {
                    // Keep it dirty so it gets retried
                    self.buffer.mark_dirty(&name, 0);
                    first_error = first_error.and(Err(e));
                }
            }
        }
        first_error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::WriteBufferConfig;
    use crate::test_support::TempDir;

    #[test]
    fn a_panic_while_writing_does_not_keep_the_database_locked() {
        let dir = TempDir::new();
        let buffer = WriteBuffer::new(WriteBufferConfig::default());
        let store = Store::new(dir.path(), Collections::new(), buffer, None);

        let panicked = panic::catch_unwind(AssertUnwindSafe(|| {
            store.exclusive(|| -> DbResult<()> { panic!("bug") })
        }));
        assert!(panicked.is_err());

        let lock = fs::File::open(format!("{}/.lock", dir.path())).unwrap();
        assert!(lock.try_lock().is_ok());
        assert!(matches!(store.exclusive(|| Ok(())), Err(DbError::LockError(_))));
    }
}
