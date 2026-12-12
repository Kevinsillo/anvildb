use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};

use serde_json::Value;

use crate::buffer::{WriteBuffer, WriteBufferConfig};
use crate::collection::collection::{Collection, LazyCollection};
use crate::collection::manager;
use crate::error::{DbError, DbResult};
use crate::index::hash_index::HashIndex;
use crate::index::range_index::RangeIndex;
use crate::index::unique_index::UniqueIndex;
use crate::query::builder::{self, Condition, Filter, Op, QuerySpec};
use crate::query::engine as qe;
use crate::storage::{codec, file_storage, rekey};
use crate::storage::lock::DbLock;
use crate::storage::metadata::DbMetadata;
use crate::store::{Collections, Store};
use crate::validation::schema::Schema;

fn poisoned<T>(e: std::sync::PoisonError<T>) -> DbError {
    DbError::LockError(e.to_string())
}

/// Parse a document, which must be a JSON object.
fn parse_document(json: &str) -> DbResult<Value> {
    require_object(serde_json::from_str(json)?)
}

fn require_object(value: Value) -> DbResult<Value> {
    if !value.is_object() {
        return Err(DbError::ValidationError("Document must be a JSON object".into()));
    }
    Ok(value)
}

fn ensure_id(doc: &mut Value) {
    if doc.get("id").is_none() || doc["id"].is_null() {
        doc["id"] = Value::String(uuid::Uuid::new_v4().to_string());
    }
}

/// Copy the fields of `patch` into `doc`, except `id`. With `only_empty`, fields
/// that already hold a value (present and not `null`) are left as they are.
fn merge(doc: &mut Value, patch: &Value, only_empty: bool) {
    if let (Some(base), Some(patch)) = (doc.as_object_mut(), patch.as_object()) {
        for (field, value) in patch {
            let keep = only_empty && base.get(field).is_some_and(|v| !v.is_null());
            if field != "id" && !keep {
                base.insert(field.clone(), value.clone());
            }
        }
    }
}

/// Canonical name of an index: its fields without surrounding spaces, joined
/// with commas. Only unique indexes can span several fields.
fn index_name(fields: &str, composite_allowed: bool) -> DbResult<String> {
    let parts: Vec<&str> = fields.split(',').map(str::trim).collect();
    for part in &parts {
        manager::validate_name(part)?;
    }
    if parts.len() > 1 && !composite_allowed {
        return Err(DbError::InvalidArgument(
            "Only unique indexes can span several fields".into(),
        ));
    }
    Ok(parts.join(","))
}

/// Fail on a wrong key instead of letting it create files the right one cannot
/// read.
fn verify_key(
    data_path: &str,
    metadata: &DbMetadata,
    names: &[String],
    key: &[u8; 32],
) -> DbResult<()> {
    if let Some(check) = metadata.check_key(key) {
        return check;
    }

    // Databases without a check value: decrypting the smallest collection tells
    let smallest = names
        .iter()
        .map(|name| file_storage::collection_path(data_path, name))
        .filter_map(|path| Some((path.metadata().ok()?.len(), path)))
        .min();

    if let Some((_, path)) = smallest {
        codec::decode_raw(&std::fs::read(path)?, Some(key))?;
    }
    Ok(())
}

/// Top-level engine holding all database state.
pub struct Engine {
    pub data_path: String,
    pub collections: Arc<RwLock<Collections>>,
    pub warnings: Mutex<Vec<String>>,
    store: Arc<Store>,
    shutdown: Arc<(Mutex<bool>, Condvar)>,
    flush_thread: Mutex<Option<JoinHandle<()>>>,
}

impl Engine {
    /// Open (or create) a database at the given path.
    /// Pass an encryption key to open an encrypted database.
    pub fn open(data_path: &str, encryption_key: Option<&[u8; 32]>) -> DbResult<Self> {
        file_storage::ensure_collections_dir(data_path)?;
        file_storage::ensure_indexes_dir(data_path)?;

        // Finish an encryption change interrupted by a crash
        if rekey::is_pending(data_path) {
            let _lock = DbLock::acquire(data_path)?;
            rekey::complete(data_path)?;
        }

        let (mut metadata, mut existed) = DbMetadata::load(data_path)?;
        let mut names = file_storage::list_collection_files(data_path)?;
        let legacy = names.iter().any(|n| file_storage::has_legacy_file(data_path, n));

        // Only a new database or a legacy format needs writing on open
        if !existed || legacy {
            let _lock = DbLock::acquire(data_path)?;
            (metadata, existed) = DbMetadata::load(data_path)?;
            if !existed {
                metadata.set_key(encryption_key)?;
                metadata.save(data_path)?;
            }
            names = file_storage::list_collection_files(data_path)?;
            let key = encryption_key.filter(|_| metadata.encrypted);
            // Before migrating: a wrong key would encrypt the old files with it
            if let Some(key) = key {
                verify_key(data_path, &metadata, &names, key)?;
            }
            for name in &names {
                file_storage::migrate_if_legacy(data_path, name, key)?;
            }
        }

        if metadata.encrypted {
            let key = encryption_key.ok_or(DbError::EncryptionRequired)?;
            verify_key(data_path, &metadata, &names, key)?;
        }

        let mut initial_warnings: Vec<String> = Vec::new();
        if !metadata.encrypted && encryption_key.is_some() {
            initial_warnings.push("Encryption key provided but database is not encrypted".to_string());
        }

        // Discover existing collections but don't load them yet (lazy loading)
        let collections: HashMap<_, _> = names
            .into_iter()
            .map(|name| (name, LazyCollection::Unloaded))
            .collect();

        let store = Arc::new(Store::new(
            data_path,
            collections,
            WriteBuffer::new(WriteBufferConfig::default()),
            encryption_key.copied().filter(|_| metadata.encrypted),
        ));
        let shutdown = Arc::new((Mutex::new(false), Condvar::new()));

        // Spawn background flush thread
        let flush_thread = {
            let store = Arc::clone(&store);
            let shutdown = Arc::clone(&shutdown);
            thread::spawn(move || Self::flush_loop(&store, &shutdown))
        };

        Ok(Engine {
            data_path: data_path.to_string(),
            collections: Arc::clone(&store.collections),
            warnings: Mutex::new(initial_warnings),
            store,
            shutdown,
            flush_thread: Mutex::new(Some(flush_thread)),
        })
    }

    /// Background loop: flush dirty collections every N seconds.
    fn flush_loop(store: &Store, shutdown: &(Mutex<bool>, Condvar)) {
        let (lock, cvar) = shutdown;
        let mut stop = lock.lock().unwrap();

        // Checked before waiting: the stop signal may arrive before this thread starts
        while !*stop {
            let interval = std::time::Duration::from_secs(store.buffer.flush_interval_secs());
            stop = cvar.wait_timeout(stop, interval).unwrap().0;

            if let Err(e) = store.flush() {
                log::error!("background flush failed: {}", e);
            }
        }
    }

    /// Take and clear all accumulated warnings.
    pub fn take_warnings(&self) -> Vec<String> {
        if let Ok(mut warnings) = self.warnings.lock() {
            std::mem::take(&mut *warnings)
        } else {
            Vec::new()
        }
    }

    /// Flush all dirty collections to disk.
    pub fn flush(&self) -> DbResult<()> {
        self.store.flush()
    }

    /// Flush a single collection to disk.
    pub fn flush_collection(&self, collection: &str) -> DbResult<()> {
        self.read(collection, |_| Ok(()))?;
        self.store.flush_collection(collection)
    }

    /// With `fsync`, a write only returns once it is on the device, so it
    /// survives a power failure. Slower. Off by default.
    pub fn configure_durability(&self, fsync: bool) {
        self.store.set_fsync(fsync);
    }

    /// Reconfigure buffer thresholds.
    ///
    /// With `max_docs > 1` writes are batched and the database stays locked for
    /// other processes until they are flushed.
    pub fn configure_buffer(&self, max_docs: usize, flush_interval_secs: u64) {
        self.store.buffer.configure(max_docs, flush_interval_secs);
        if let Err(e) = self.store.flush() {
            log::error!("flush on buffer reconfiguration failed: {}", e);
        }
        let (_, cvar) = &*self.shutdown;
        cvar.notify_one();
    }

    /// Run `f` on the up-to-date state of a collection.
    fn read<T>(&self, name: &str, f: impl FnOnce(&Collection) -> DbResult<T>) -> DbResult<T> {
        let mut collections = self.collections.write().map_err(poisoned)?;
        f(self.store.refresh(&mut collections, name)?)
    }

    /// Encrypt an unencrypted database. Rewrites all files with encryption.
    pub fn encrypt(&self, key: &[u8; 32]) -> DbResult<()> {
        self.rekey(Some(*key))
    }

    /// Decrypt an encrypted database. Rewrites all files without encryption.
    pub fn decrypt(&self, key: &[u8; 32]) -> DbResult<()> {
        if self.store.key()?.is_some_and(|current| current != *key) {
            return Err(DbError::DecryptionFailed("Key does not match the database".into()));
        }
        self.rekey(None)
    }

    /// Rewrite every collection with another key, all or nothing even if the
    /// process dies midway (see [`rekey`]).
    fn rekey(&self, new_key: Option<[u8; 32]>) -> DbResult<()> {
        self.store.exclusive(|| {
            self.store.flush_pending()?;

            let (mut metadata, _) = DbMetadata::load(&self.data_path)?;
            if metadata.encrypted == new_key.is_some() {
                let state = if metadata.encrypted { "already" } else { "not" };
                return Err(DbError::EncryptionError(format!("Database is {} encrypted", state)));
            }

            let mut collections = self.collections.write().map_err(poisoned)?;
            rekey::discard_staged(&self.data_path)?;
            for name in file_storage::list_collection_files(&self.data_path)? {
                let col = self.store.refresh(&mut collections, &name)?;
                let data = codec::encode_docs(&col.documents, new_key.as_ref())?;
                rekey::stage(&self.data_path, &name, &data)?;
            }

            metadata.set_key(new_key.as_ref())?;
            rekey::commit(&self.data_path, &metadata)?;
            self.store.set_key(new_key)?;
            // Reloaded from the new files on next use
            collections.clear();
            self.store.clear_cache();
            rekey::complete(&self.data_path)
        })
    }

    /// Create a new collection.
    pub fn create_collection(&self, name: &str) -> DbResult<()> {
        self.store.exclusive(|| {
            let key = self.store.write_key()?;
            self.ensure_key_check(key.as_ref())?;
            let col = manager::create_collection(
                &self.data_path,
                name,
                key.as_ref(),
                self.store.durability(),
            )?;
            self.collections
                .write()
                .map_err(poisoned)?
                .insert(name.to_string(), LazyCollection::Loaded(col));
            self.store.clear_cache();
            Ok(())
        })
    }

    /// Give databases encrypted before 0.8 their check value. Requires the lock.
    fn ensure_key_check(&self, key: Option<&[u8; 32]>) -> DbResult<()> {
        let (mut metadata, _) = DbMetadata::load(&self.data_path)?;
        if key.is_some() && metadata.key_check.is_none() {
            metadata.set_key(key)?;
            metadata.save(&self.data_path)?;
        }
        Ok(())
    }

    /// Drop a collection.
    pub fn drop_collection(&self, name: &str) -> DbResult<()> {
        manager::validate_name(name)?;
        self.store.exclusive(|| {
            manager::drop_collection(&self.data_path, name)?;
            self.store.buffer.remove_collection(name);
            self.collections.write().map_err(poisoned)?.remove(name);
            self.store.clear_cache();
            Ok(())
        })
    }

    /// List all collection names (without loading them).
    pub fn list_collections(&self) -> DbResult<Vec<String>> {
        let names = file_storage::list_collection_files(&self.data_path)?;
        let mut collections = self.collections.write().map_err(poisoned)?;
        collections.retain(|name, _| names.contains(name));
        for name in &names {
            collections
                .entry(name.clone())
                .or_insert(LazyCollection::Unloaded);
        }
        Ok(names)
    }

    /// Insert a document into a collection.
    pub fn insert(&self, collection: &str, doc_json: &str) -> DbResult<Value> {
        let mut doc = parse_document(doc_json)?;
        ensure_id(&mut doc);

        self.store.write(collection, |col| {
            col.insert(doc.clone())?;
            Ok((doc, 1))
        })
    }

    /// Bulk insert multiple documents: either all of them or none.
    pub fn bulk_insert(&self, collection: &str, docs_json: &str) -> DbResult<Vec<Value>> {
        let docs: Vec<Value> = serde_json::from_str(docs_json)?;
        let mut docs = docs.into_iter().map(require_object).collect::<DbResult<Vec<_>>>()?;
        docs.iter_mut().for_each(ensure_id);

        self.store.write(collection, |col| {
            col.insert_all(&docs)?;
            let count = docs.len();
            Ok((docs, count))
        })
    }

    /// Find a document by id.
    pub fn find_by_id(&self, collection: &str, id: &str) -> DbResult<Value> {
        self.read(collection, |col| {
            col.find_by_id(id)
                .map(|(_, doc)| doc.clone())
                .ok_or_else(|| DbError::DocumentNotFound(id.to_string()))
        })
    }

    /// Update a document by id.
    pub fn update(&self, collection: &str, id: &str, doc_json: &str) -> DbResult<()> {
        let mut new_doc = parse_document(doc_json)?;
        new_doc["id"] = Value::String(id.to_string());

        self.store.write(collection, |col| {
            let (pos, _) = col
                .find_by_id(id)
                .ok_or_else(|| DbError::DocumentNotFound(id.to_string()))?;
            col.update(pos, new_doc)?;
            Ok(((), 1))
        })
    }

    /// Change some fields of a document, keeping the rest. With `only_empty`,
    /// only fields without a value are filled. Returns the resulting document.
    pub fn patch(
        &self,
        collection: &str,
        id: &str,
        patch_json: &str,
        only_empty: bool,
    ) -> DbResult<Value> {
        let patch = parse_document(patch_json)?;

        self.store.write(collection, |col| {
            let (pos, existing) = col
                .find_by_id(id)
                .ok_or_else(|| DbError::DocumentNotFound(id.to_string()))?;

            let mut merged = existing.clone();
            merge(&mut merged, &patch, only_empty);
            if merged == *existing {
                return Ok((merged, 0));
            }
            col.update(pos, merged.clone())?;
            Ok((merged, 1))
        })
    }

    /// Update the document whose fields equal those of `match_json`, merging
    /// `doc_json` into it, or insert both combined if there is none.
    /// Fails if several documents match. Returns the resulting document.
    pub fn upsert(&self, collection: &str, match_json: &str, doc_json: &str) -> DbResult<Value> {
        let criteria = parse_document(match_json)?;
        let doc = parse_document(doc_json)?;
        let filters: Vec<Condition> = criteria
            .as_object()
            .into_iter()
            .flatten()
            .map(|(field, value)| {
                Condition::Compare(Filter {
                    field: field.clone(),
                    op: Op::Eq,
                    value: value.clone(),
                })
            })
            .collect();
        if filters.is_empty() {
            return Err(DbError::InvalidQuery("upsert requires at least one field to match".into()));
        }

        self.store.write(collection, |col| {
            let mut matches = col
                .documents
                .iter()
                .enumerate()
                .filter(|(_, existing)| qe::matches_conditions(existing, &filters));
            let first = matches.next();
            if matches.next().is_some() {
                return Err(DbError::InvalidQuery("upsert matched more than one document".into()));
            }

            match first {
                Some((pos, existing)) => {
                    let mut merged = existing.clone();
                    merge(&mut merged, &doc, false);
                    if merged == *existing {
                        return Ok((merged, 0));
                    }
                    col.update(pos, merged.clone())?;
                    Ok((merged, 1))
                }
                None => {
                    let mut new_doc = criteria.clone();
                    if let (Some(base), Some(fields)) = (new_doc.as_object_mut(), doc.as_object()) {
                        base.extend(fields.clone());
                    }
                    ensure_id(&mut new_doc);
                    col.insert(new_doc.clone())?;
                    Ok((new_doc, 1))
                }
            }
        })
    }

    /// Delete a document by id.
    pub fn delete(&self, collection: &str, id: &str) -> DbResult<()> {
        self.store.write(collection, |col| {
            let (pos, _) = col
                .find_by_id(id)
                .ok_or_else(|| DbError::DocumentNotFound(id.to_string()))?;
            col.delete(pos)?;
            Ok(((), 1))
        })
    }

    /// Update all documents matching filters. Merges new fields into existing documents.
    /// Returns the number of documents updated.
    pub fn update_where(&self, collection: &str, filter_json: &str, doc_json: &str) -> DbResult<i64> {
        let filters = builder::parse_filters(filter_json)?;
        if filters.is_empty() {
            return Err(DbError::InvalidQuery("update_where requires at least one filter".into()));
        }

        let updates = parse_document(doc_json)?;

        self.store.write(collection, |col| {
            let replacements: Vec<(usize, Value)> = col
                .documents
                .iter()
                .enumerate()
                .filter(|(_, doc)| qe::matches_conditions(doc, &filters))
                .map(|(pos, doc)| {
                    let mut merged = doc.clone();
                    merge(&mut merged, &updates, false);
                    (pos, merged)
                })
                .collect();

            let count = replacements.len();
            if count > 0 {
                col.replace_all(replacements)?;
            }
            Ok((count as i64, count))
        })
    }

    /// Delete all documents matching filters.
    /// Returns the number of documents deleted.
    pub fn delete_where(&self, collection: &str, filter_json: &str) -> DbResult<i64> {
        let filters = builder::parse_filters(filter_json)?;
        if filters.is_empty() {
            return Err(DbError::InvalidQuery("delete_where requires at least one filter".into()));
        }

        self.store.write(collection, |col| {
            let before = col.documents.len();
            col.documents.retain(|doc| !qe::matches_conditions(doc, &filters));
            let count = before - col.documents.len();
            if count > 0 {
                col.rebuild_all_indexes()?;
            }
            Ok((count as i64, count))
        })
    }

    /// Execute a query (with optional joins).
    pub fn query(&self, query_json: &str) -> DbResult<Vec<Value>> {
        let spec = QuerySpec::from_json(query_json)?;

        // Reloading a changed collection clears the cache, so do it before the lookup
        self.read(&spec.collection, |_| Ok(()))?;
        for join in &spec.joins {
            self.read(&join.collection, |_| Ok(()))?;
        }

        let cache_key = format!("{}:{}", spec.collection, query_json);
        if let Ok(mut cache) = self.store.cache.lock() {
            if let Some(cached) = cache.get(&cache_key) {
                let results: Vec<Value> = serde_json::from_str(cached)?;
                return Ok(results);
            }
        }

        let cols = self
            .collections
            .read()
            .map_err(|e| DbError::LockError(e.to_string()))?;

        let primary_col = cols
            .get(&spec.collection)
            .and_then(|lc| lc.as_loaded())
            .ok_or_else(|| DbError::CollectionNotFound(spec.collection.clone()))?;

        let results = if spec.joins.is_empty() {
            qe::execute_query(&primary_col.documents, &spec)?
        } else {
            let mut col_map: HashMap<&str, &[Value]> = HashMap::new();
            for join in &spec.joins {
                let jcol = cols
                    .get(&join.collection)
                    .and_then(|lc| lc.as_loaded())
                    .ok_or_else(|| DbError::CollectionNotFound(join.collection.clone()))?;
                col_map.insert(&join.collection, &jcol.documents);
            }
            qe::execute_join_query(&primary_col.documents, &spec.joins, &col_map, &spec)?
        };

        if let Ok(result_json) = serde_json::to_string(&results) {
            if let Ok(mut cache) = self.store.cache.lock() {
                cache.put(cache_key, result_json);
            }
        }

        Ok(results)
    }

    /// Count documents matching filters.
    pub fn count(&self, collection: &str, filter_json: &str) -> DbResult<i64> {
        let filters = if filter_json.is_empty() || filter_json == "null" {
            Vec::new()
        } else {
            builder::parse_filters(filter_json)?
        };

        self.read(collection, |col| {
            let count = if filters.is_empty() {
                col.documents.len()
            } else {
                qe::count_matching(&col.documents, &filters)
            };
            Ok(count as i64)
        })
    }

    /// What a collection holds and declares: its document count, indexes and schema.
    pub fn describe(&self, collection: &str) -> DbResult<Value> {
        self.read(collection, |col| {
            let definition = col.definition();
            let indexes: Vec<Value> = definition
                .indexes
                .iter()
                .map(|index| serde_json::json!({ "field": index.field, "type": index.kind }))
                .collect();
            let schema = definition.schema.map(|schema| {
                schema
                    .fields
                    .into_iter()
                    .map(|(field, kind)| (field, Value::String(kind)))
                    .collect::<serde_json::Map<String, Value>>()
            });
            Ok(serde_json::json!({
                "collection": col.name,
                "documents": col.documents.len(),
                "indexes": indexes,
                "schema": schema,
            }))
        })
    }

    /// Create an index on a field. A unique index may span several fields,
    /// given as a comma-separated list.
    pub fn create_index(
        &self,
        collection: &str,
        field: &str,
        index_type: &str,
    ) -> DbResult<()> {
        if !matches!(index_type, "hash" | "unique" | "range") {
            return Err(DbError::InvalidArgument(format!(
                "Unknown index type '{}' (expected hash, unique or range)",
                index_type
            )));
        }
        let field = index_name(field, index_type == "unique")?;
        let field = field.as_str();

        self.store.redefine(collection, |col, key| {
            match index_type {
                "unique" => {
                    col.add_unique_index(field)?;
                    if let Some(idx) = col.unique_indexes.get(field) {
                        idx.save(&self.data_path, collection, key)?;
                    }
                }
                "range" => {
                    col.add_range_index(field);
                    if let Some(idx) = col.range_indexes.get(field) {
                        idx.save(&self.data_path, collection, key)?;
                    }
                }
                _ => {
                    col.add_hash_index(field);
                    if let Some(idx) = col.hash_indexes.get(field) {
                        idx.save(&self.data_path, collection, key)?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Drop an index on a field.
    pub fn drop_index(&self, collection: &str, field: &str) -> DbResult<()> {
        let field = index_name(field, true)?;
        let field = field.as_str();
        self.store.redefine(collection, |col, _| {
            col.drop_index(field);
            HashIndex::delete_file(&self.data_path, collection, field)?;
            UniqueIndex::delete_file(&self.data_path, collection, field)?;
            RangeIndex::delete_file(&self.data_path, collection, field)
        })
    }

    /// Set a schema on a collection.
    pub fn set_schema(&self, collection: &str, schema_json: &str) -> DbResult<()> {
        let val: Value = serde_json::from_str(schema_json)?;
        let schema = Schema::from_value(&val)?;

        self.store.redefine(collection, |col, _| {
            col.set_schema(schema);
            Ok(())
        })
    }

    /// Clear the query cache.
    pub fn clear_cache(&self) {
        self.store.clear_cache();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Signal the flush thread to stop
        {
            let (lock, cvar) = &*self.shutdown;
            let mut stop = lock.lock().unwrap();
            *stop = true;
            cvar.notify_one();
        }

        // Join the flush thread
        if let Ok(mut handle) = self.flush_thread.lock() {
            if let Some(h) = handle.take() {
                let _ = h.join();
            }
        }

        // Final flush
        if let Err(e) = self.flush() {
            log::error!("flush on drop failed: {}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Self-contained so these tests can also be run against older engines.
    struct Dir(String);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("anvildb_engine_{}_{}", name, std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Dir(dir.to_string_lossy().into_owned())
        }

        fn open(&self) -> Engine {
            Engine::open(&self.0, None).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const KEY: [u8; 32] = [7; 32];

    // -- Several engines over the same directory (as separate processes would) --

    #[test]
    fn writes_from_different_engines_do_not_overwrite_each_other() {
        let dir = Dir::new("two_writers");
        let a = dir.open();
        a.create_collection("c").unwrap();
        let b = dir.open();

        a.insert("c", r#"{"id":"a1"}"#).unwrap();
        b.insert("c", r#"{"id":"b1"}"#).unwrap();
        a.insert("c", r#"{"id":"a2"}"#).unwrap();
        drop(a);
        drop(b);

        assert_eq!(dir.open().count("c", "").unwrap(), 3);
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot block on flock")]
    fn concurrent_writers_lose_nothing() {
        let dir = Dir::new("concurrent");
        dir.open().create_collection("c").unwrap();

        std::thread::scope(|scope| {
            for writer in 0..4 {
                let dir = &dir;
                scope.spawn(move || {
                    let engine = dir.open();
                    for i in 0..50 {
                        let doc = format!(r#"{{"writer":{writer},"i":{i}}}"#);
                        engine.insert("c", &doc).unwrap();
                    }
                });
            }
        });

        assert_eq!(dir.open().count("c", "").unwrap(), 200);
    }

    #[test]
    fn reads_see_changes_made_by_another_engine() {
        let dir = Dir::new("visibility");
        let a = dir.open();
        let b = dir.open();

        a.create_collection("c").unwrap();
        assert_eq!(b.list_collections().unwrap(), vec!["c"]);
        assert_eq!(b.query(r#"{"collection":"c"}"#).unwrap().len(), 0);

        a.insert("c", r#"{"id":"1"}"#).unwrap();
        assert_eq!(b.query(r#"{"collection":"c"}"#).unwrap().len(), 1);

        a.drop_collection("c").unwrap();
        assert!(b.insert("c", r#"{"id":"2"}"#).is_err());
        assert!(a.list_collections().unwrap().is_empty());
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot block on flock")]
    fn buffered_writes_of_one_engine_survive_writes_of_another() {
        let dir = Dir::new("buffered");
        let buffered = dir.open();
        buffered.create_collection("c").unwrap();
        buffered.configure_buffer(1000, 1);
        let other = dir.open();

        buffered.insert("c", r#"{"id":"buffered"}"#).unwrap();
        // Waits until the first engine's timer flushes and releases the lock
        other.insert("c", r#"{"id":"other"}"#).unwrap();
        drop(buffered);

        assert_eq!(other.count("c", "").unwrap(), 2);
    }

    // -- Schema and indexes --

    #[test]
    fn unique_index_and_schema_survive_reopening() {
        let dir = Dir::new("definitions");
        {
            let engine = dir.open();
            engine.create_collection("c").unwrap();
            engine.create_index("c", "ref", "unique").unwrap();
            engine.set_schema("c", r#"{"n":"int"}"#).unwrap();
            engine.insert("c", r#"{"ref":"X","n":1}"#).unwrap();
        }
        let engine = dir.open();

        assert!(engine.insert("c", r#"{"ref":"X"}"#).is_err());
        assert!(engine.insert("c", r#"{"ref":"Y","n":"text"}"#).is_err());
        engine.insert("c", r#"{"ref":"Y","n":2}"#).unwrap();
    }

    #[test]
    fn index_declared_by_one_engine_applies_to_another_already_loaded() {
        let dir = Dir::new("late_index");
        let a = dir.open();
        a.create_collection("c").unwrap();
        let b = dir.open();
        b.insert("c", r#"{"ref":"X"}"#).unwrap();

        a.create_index("c", "ref", "unique").unwrap();

        assert!(b.insert("c", r#"{"ref":"X"}"#).is_err());
    }

    #[test]
    fn recreated_collection_does_not_inherit_the_old_definition() {
        let dir = Dir::new("recreate");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.create_index("c", "ref", "unique").unwrap();

        engine.drop_collection("c").unwrap();
        engine.create_collection("c").unwrap();

        engine.insert("c", r#"{"ref":"X"}"#).unwrap();
        engine.insert("c", r#"{"ref":"X"}"#).unwrap();
    }

    // -- Failed operations leave no trace --

    #[test]
    fn failed_bulk_operations_change_nothing() {
        let dir = Dir::new("atomic_bulk");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.create_index("c", "ref", "unique").unwrap();
        engine.insert("c", r#"{"id":"1","ref":"A","g":1}"#).unwrap();
        engine.insert("c", r#"{"id":"2","ref":"B","g":1}"#).unwrap();

        assert!(engine.bulk_insert("c", r#"[{"ref":"C"},{"ref":"C"}]"#).is_err());
        let filter = r#"[{"field":"g","op":"=","value":1}]"#;
        assert!(engine.update_where("c", filter, r#"{"ref":"Z"}"#).is_err());

        assert_eq!(engine.count("c", "").unwrap(), 2);
        assert_eq!(engine.find_by_id("c", "1").unwrap()["ref"], "A");
        assert_eq!(engine.find_by_id("c", "2").unwrap()["ref"], "B");
    }

    // -- Encryption --

    #[test]
    fn writes_after_encrypting_stay_readable_with_the_key() {
        let dir = Dir::new("encrypt_then_write");
        {
            let engine = dir.open();
            engine.create_collection("c").unwrap();
            engine.insert("c", r#"{"a":1}"#).unwrap();
            engine.encrypt(&KEY).unwrap();
            engine.insert("c", r#"{"a":2}"#).unwrap();
        }
        let engine = Engine::open(&dir.0, Some(&KEY)).unwrap();

        assert_eq!(engine.count("c", "").unwrap(), 2);
    }

    #[test]
    fn engine_without_the_key_cannot_write_after_another_encrypts() {
        let dir = Dir::new("encrypted_by_other");
        let a = dir.open();
        a.create_collection("c").unwrap();
        let b = dir.open();

        a.encrypt(&KEY).unwrap();

        assert!(b.insert("c", r#"{"a":1}"#).is_err());
        assert_eq!(a.count("c", "").unwrap(), 0);
    }

    #[test]
    fn key_given_to_an_unencrypted_database_is_ignored() {
        let dir = Dir::new("unneeded_key");
        dir.open().create_collection("c").unwrap();

        Engine::open(&dir.0, Some(&KEY))
            .unwrap()
            .insert("c", r#"{"a":1}"#)
            .unwrap();

        assert_eq!(dir.open().count("c", "").unwrap(), 1);
    }

    // -- Patch, upsert, composite keys and order --

    #[test]
    fn patch_merges_and_can_fill_only_empty_fields() {
        let dir = Dir::new("patch");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.insert("c", r#"{"id":"1","a":"keep","b":null}"#).unwrap();

        let doc = engine.patch("c", "1", r#"{"a":"new","b":2,"c":3,"id":"x"}"#, true).unwrap();
        assert_eq!(doc, serde_json::json!({"id":"1","a":"keep","b":2,"c":3}));

        let doc = engine.patch("c", "1", r#"{"a":"new"}"#, false).unwrap();
        assert_eq!(doc["a"], "new");
        assert_eq!(dir.open().find_by_id("c", "1").unwrap(), doc);
        assert!(engine.patch("c", "missing", "{}", false).is_err());
    }

    #[test]
    fn upsert_inserts_once_and_then_updates() {
        let dir = Dir::new("upsert");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        let key = r#"{"account":"a","uid":7}"#;

        let created = engine.upsert("c", key, r#"{"state":"new"}"#).unwrap();
        let updated = engine.upsert("c", key, r#"{"state":"read"}"#).unwrap();

        assert_eq!(created["id"], updated["id"]);
        assert_eq!(updated["state"], "read");
        assert_eq!(updated["uid"], 7);
        assert_eq!(engine.count("c", "").unwrap(), 1);
    }

    #[test]
    fn upsert_rejects_ambiguous_or_empty_criteria() {
        let dir = Dir::new("upsert_ambiguous");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.insert("c", r#"{"g":1}"#).unwrap();
        engine.insert("c", r#"{"g":1}"#).unwrap();

        assert!(engine.upsert("c", r#"{"g":1}"#, "{}").is_err());
        assert!(engine.upsert("c", "{}", r#"{"g":2}"#).is_err());
    }

    #[test]
    fn concurrent_upserts_of_the_same_key_create_one_document() {
        let dir = Dir::new("upsert_one");
        let a = dir.open();
        a.create_collection("c").unwrap();
        let b = dir.open();

        a.upsert("c", r#"{"ref":"X"}"#, r#"{"a":1}"#).unwrap();
        b.upsert("c", r#"{"ref":"X"}"#, r#"{"b":2}"#).unwrap();

        assert_eq!(a.count("c", "").unwrap(), 1);
    }

    #[test]
    fn composite_unique_index_survives_reopening() {
        let dir = Dir::new("composite");
        {
            let engine = dir.open();
            engine.create_collection("c").unwrap();
            engine.create_index("c", "agency, ref", "unique").unwrap();
            engine.insert("c", r#"{"agency":"h","ref":"X1"}"#).unwrap();
        }
        let engine = dir.open();

        engine.insert("c", r#"{"agency":"other","ref":"X1"}"#).unwrap();
        assert!(engine.insert("c", r#"{"agency":"h","ref":"X1"}"#).is_err());

        engine.drop_index("c", "agency,ref").unwrap();
        engine.insert("c", r#"{"agency":"h","ref":"X1"}"#).unwrap();
        assert!(engine.create_index("c", "agency,ref", "hash").is_err());
    }

    #[test]
    fn documents_keep_insertion_order() {
        let dir = Dir::new("order");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        for id in ["c", "a", "d", "b"] {
            engine.insert("c", &format!(r#"{{"id":"{id}","g":1}}"#)).unwrap();
        }
        engine.update("c", "a", r#"{"g":1,"v":2}"#).unwrap();
        engine.patch("c", "c", r#"{"v":3}"#, false).unwrap();
        engine.delete("c", "d").unwrap();

        let ids = |query: &str| -> Vec<Value> {
            dir.open().query(query).unwrap().iter().map(|d| d["id"].clone()).collect()
        };
        assert_eq!(ids(r#"{"collection":"c"}"#), ["c", "a", "b"]);
        assert_eq!(
            ids(r#"{"collection":"c","filters":[{"field":"g","op":"=","value":1}]}"#),
            ["c", "a", "b"]
        );
    }

    // -- Invalid input is rejected --

    #[test]
    fn documents_that_are_not_objects_are_rejected() {
        let dir = Dir::new("not_objects");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.insert("c", r#"{"id":"1"}"#).unwrap();

        for json in ["[]", r#"["a"]"#, "1", r#""text""#, "null"] {
            assert!(engine.insert("c", json).is_err(), "insert {json}");
            assert!(engine.update("c", "1", json).is_err(), "update {json}");
        }
        assert!(engine.bulk_insert("c", r#"[{"a":1},[2]]"#).is_err());
        assert_eq!(engine.count("c", "").unwrap(), 1);
    }

    #[test]
    fn invalid_names_and_index_types_are_rejected() {
        let dir = Dir::new("invalid_names");
        let engine = dir.open();
        engine.create_collection("c").unwrap();

        assert!(engine.create_collection("../outside").is_err());
        assert!(engine.drop_collection("../outside").is_err());
        assert!(engine.insert("../outside", "{}").is_err());
        assert!(engine.create_index("c", "a/b", "hash").is_err());
        assert!(engine.create_index("c", "ref", "uniqe").is_err());
    }

    // -- Query cache and shutdown --

    #[test]
    fn cached_join_reflects_changes_in_the_joined_collection() {
        let dir = Dir::new("join_cache");
        let engine = dir.open();
        engine.create_collection("users").unwrap();
        engine.create_collection("orders").unwrap();
        engine.insert("users", r#"{"id":"u1"}"#).unwrap();
        engine.insert("orders", r#"{"user_id":"u1"}"#).unwrap();
        let query = r#"{"collection":"users","joins":[{"collection":"orders","join_type":"inner","left_field":"id","right_field":"user_id"}]}"#;
        assert_eq!(engine.query(query).unwrap().len(), 1);

        engine.insert("orders", r#"{"user_id":"u1"}"#).unwrap();

        assert_eq!(engine.query(query).unwrap().len(), 2);
    }

    #[test]
    #[cfg_attr(miri, ignore = "timing is meaningless under Miri")]
    fn closing_right_after_opening_does_not_wait_for_the_flush_timer() {
        let dir = Dir::new("quick_close");
        let start = Instant::now();

        for _ in 0..5 {
            drop(dir.open());
        }

        assert!(start.elapsed() < Duration::from_secs(2));
    }

    // -- Joins and grouping --

    #[test]
    fn null_values_do_not_join() {
        let dir = Dir::new("join_null");
        let engine = dir.open();
        engine.create_collection("a").unwrap();
        engine.create_collection("b").unwrap();
        engine.insert("a", r#"{"id":"a1","k":null}"#).unwrap();
        engine.insert("b", r#"{"id":"b1","k":null}"#).unwrap();
        let join = |kind: &str| {
            format!(r#"{{"collection":"a","joins":[{{"collection":"b","join_type":"{kind}","left_field":"k","right_field":"k"}}]}}"#)
        };

        assert!(engine.query(&join("inner")).unwrap().is_empty());
        let left = engine.query(&join("left")).unwrap();
        assert_eq!(left.len(), 1);
        assert!(left[0].get("b_id").is_none());
    }

    #[test]
    fn groups_can_be_sorted_and_paginated() {
        let dir = Dir::new("group_order");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine
            .bulk_insert("c", r#"[{"g":"x","n":1},{"g":"y","n":5},{"g":"z","n":3},{"g":"x","n":1}]"#)
            .unwrap();
        let groups = |extra: &str| {
            let query = format!(
                r#"{{"collection":"c","group_by":{{"fields":["g"],"aggregations":[{{"function":"sum","field":"n","alias":"t"}}]}}{extra}}}"#
            );
            let rows = engine.query(&query).unwrap();
            rows.iter().map(|row| row["g"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };

        assert_eq!(groups(""), ["x", "y", "z"]);
        assert_eq!(groups(r#","order_by":{"field":"t","dir":"desc"},"offset":1,"limit":1"#), ["z"]);
    }

    #[test]
    fn counting_updating_and_deleting_accept_or_and_not() {
        let dir = Dir::new("conditions");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine
            .bulk_insert("c", r#"[{"id":"1","n":1},{"id":"2","n":2},{"id":"3","n":3},{"id":"4","n":4}]"#)
            .unwrap();
        let ends = r#"{"or":[{"field":"n","op":"=","value":1},{"field":"n","op":"=","value":4}]}"#;

        assert_eq!(engine.count("c", ends).unwrap(), 2);
        assert_eq!(engine.count("c", &format!(r#"{{"not":{ends}}}"#)).unwrap(), 2);
        assert_eq!(engine.update_where("c", ends, r#"{"edge":true}"#).unwrap(), 2);
        assert_eq!(engine.count("c", r#"{"field":"edge","op":"=","value":true}"#).unwrap(), 2);
        assert_eq!(engine.delete_where("c", ends).unwrap(), 2);
        assert_eq!(engine.query(r#"{"collection":"c","select":["id"]}"#).unwrap(), [
            serde_json::json!({"id": "2"}),
            serde_json::json!({"id": "3"}),
        ]);
    }

    #[test]
    fn describe_reports_count_indexes_and_schema() {
        let dir = Dir::new("describe");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.create_collection("empty").unwrap();
        engine.bulk_insert("c", r#"[{"id":"1","n":1},{"id":"2","n":2}]"#).unwrap();
        engine.create_index("c", "id", "unique").unwrap();
        engine.create_index("c", "n", "range").unwrap();
        engine.set_schema("c", r#"{"n":"int"}"#).unwrap();

        assert_eq!(
            engine.describe("c").unwrap(),
            serde_json::json!({
                "collection": "c",
                "documents": 2,
                "indexes": [{"field": "id", "type": "unique"}, {"field": "n", "type": "range"}],
                "schema": {"n": "int"},
            })
        );
        let empty = engine.describe("empty").unwrap();
        assert_eq!((empty["documents"].clone(), empty["schema"].clone()), (0.into(), Value::Null));
        assert!(matches!(engine.describe("missing"), Err(DbError::CollectionNotFound(_))));
    }

    // -- Changing the encryption --

    /// Leave the files as a process that died while encrypting would.
    fn interrupted_encryption(dir: &Dir, committed: bool) {
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.insert("c", r#"{"id":"1"}"#).unwrap();
        drop(engine);

        let docs = [serde_json::json!({"id": "1"})];
        rekey::stage(&dir.0, "c", &codec::encode_docs(&docs, Some(&KEY)).unwrap()).unwrap();
        if committed {
            let mut metadata = DbMetadata::default();
            metadata.set_key(Some(&KEY)).unwrap();
            rekey::commit(&dir.0, &metadata).unwrap();
        }
    }

    #[test]
    fn a_committed_encryption_is_completed_on_open() {
        let dir = Dir::new("rekey_committed");
        interrupted_encryption(&dir, true);

        let engine = Engine::open(&dir.0, Some(&KEY)).unwrap();
        assert_eq!(engine.find_by_id("c", "1").unwrap()["id"], "1");
        assert!(DbMetadata::load(&dir.0).unwrap().0.encrypted);
        assert!(!rekey::is_pending(&dir.0));
    }

    #[test]
    fn an_uncommitted_encryption_changes_nothing() {
        let dir = Dir::new("rekey_uncommitted");
        interrupted_encryption(&dir, false);

        assert_eq!(dir.open().find_by_id("c", "1").unwrap()["id"], "1");
        assert!(!DbMetadata::load(&dir.0).unwrap().0.encrypted);
    }

    #[test]
    fn decrypt_requires_the_current_key() {
        let dir = Dir::new("decrypt_key");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.insert("c", r#"{"id":"1"}"#).unwrap();
        engine.create_index("c", "id", "hash").unwrap();
        engine.encrypt(&KEY).unwrap();

        assert!(matches!(engine.decrypt(&[8; 32]), Err(DbError::DecryptionFailed(_))));
        engine.decrypt(&KEY).unwrap();
        assert_eq!(engine.find_by_id("c", "1").unwrap()["id"], "1");
    }

    #[test]
    fn a_wrong_key_does_not_open_the_database() {
        let dir = Dir::new("wrong_key");
        let engine = dir.open();
        engine.create_collection("c").unwrap();
        engine.encrypt(&KEY).unwrap();
        drop(engine);

        assert!(matches!(Engine::open(&dir.0, Some(&[8; 32])), Err(DbError::DecryptionFailed(_))));
        assert!(Engine::open(&dir.0, Some(&KEY)).is_ok());
    }

    #[test]
    fn a_wrong_key_is_recognized_without_collections() {
        let dir = Dir::new("empty_wrong_key");
        drop(Engine::open(&dir.0, Some(&KEY)).unwrap());

        assert!(matches!(Engine::open(&dir.0, Some(&[8; 32])), Err(DbError::DecryptionFailed(_))));
        assert!(Engine::open(&dir.0, Some(&KEY)).is_ok());
    }

    #[test]
    fn databases_without_a_key_check_get_one() {
        let dir = Dir::new("old_encrypted");
        let engine = Engine::open(&dir.0, Some(&KEY)).unwrap();
        engine.create_collection("a").unwrap();
        // As written by versions before 0.8
        std::fs::write(format!("{}/metadata.json", dir.0), r#"{"version":3,"encrypted":true}"#).unwrap();
        drop(engine);

        assert!(Engine::open(&dir.0, Some(&[8; 32])).is_err());
        Engine::open(&dir.0, Some(&KEY)).unwrap().create_collection("b").unwrap();
        assert!(DbMetadata::load(&dir.0).unwrap().0.key_check.is_some());
    }

    #[test]
    fn a_key_changed_by_another_process_stops_writes() {
        let dir = Dir::new("stale_key");
        let stale = Engine::open(&dir.0, Some(&KEY)).unwrap();
        let other = Engine::open(&dir.0, Some(&KEY)).unwrap();
        other.decrypt(&KEY).unwrap();
        other.encrypt(&[8; 32]).unwrap();

        assert!(matches!(stale.create_collection("c"), Err(DbError::DecryptionFailed(_))));
    }
}
