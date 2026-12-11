use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{DbError, DbResult};
use crate::index::hash_index::value_to_index_key;
use crate::storage::codec;
use crate::storage::file_storage::{self, Durability};

/// JSON keeps types apart: `1` and `"1"` are different keys.
fn encode_key(values: &[&Value]) -> String {
    values
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// A unique index enforces that no two documents share the same value for a
/// field, or the same combination of values for several fields.
/// Maps those values to a single document position.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UniqueIndex {
    /// Name of the index: a field, or several separated by commas.
    pub field: String,
    pub entries: HashMap<String, usize>,
}

impl UniqueIndex {
    pub fn new(field: &str) -> Self {
        UniqueIndex {
            field: field.to_string(),
            entries: HashMap::new(),
        }
    }

    fn fields(&self) -> impl Iterator<Item = &str> {
        self.field.split(',')
    }

    /// Key of a document, or `None` if any of the indexed fields is missing or
    /// `null`: as in SQL, such documents are not constrained.
    fn key_of(&self, doc: &Value) -> Option<String> {
        let values: Option<Vec<&Value>> = self
            .fields()
            .map(|f| doc.get(f).filter(|value| !value.is_null()))
            .collect();
        values.map(|values| encode_key(&values))
    }

    /// Rebuild the index from scratch. Returns an error if duplicates are found.
    pub fn rebuild(&mut self, docs: &[Value]) -> DbResult<()> {
        self.entries.clear();
        for (pos, doc) in docs.iter().enumerate() {
            self.check(doc, None)?;
            self.insert(doc, pos);
        }
        Ok(())
    }

    /// Check that `doc` would not duplicate another document's key.
    /// `own_pos` is the position `doc` replaces, if it is an update.
    pub fn check(&self, doc: &Value, own_pos: Option<usize>) -> DbResult<()> {
        match self.key_of(doc).and_then(|key| self.entries.get(&key)) {
            Some(&pos) if Some(pos) != own_pos => {
                let values: Vec<String> = self
                    .fields()
                    .filter_map(|f| doc.get(f).map(value_to_index_key))
                    .collect();
                Err(DbError::DuplicateKey(self.field.clone(), values.join(", ")))
            }
            _ => Ok(()),
        }
    }

    /// Register a document already checked with [`UniqueIndex::check`].
    pub fn insert(&mut self, doc: &Value, pos: usize) {
        if let Some(key) = self.key_of(doc) {
            self.entries.insert(key, pos);
        }
    }

    /// Look up a document position by value, for single-field indexes.
    pub fn lookup(&self, value: &Value) -> Option<usize> {
        self.entries.get(&encode_key(&[value])).copied()
    }

    /// Persist the index to disk (compressed, optionally encrypted).
    pub fn save(&self, data_path: &str, collection: &str, key: Option<&[u8; 32]>) -> DbResult<()> {
        file_storage::ensure_indexes_dir(data_path)?;
        let path = index_path(data_path, collection, &self.field);
        let json = serde_json::to_string(self)?;
        let encoded = codec::encode_raw(json.as_bytes(), key)?;
        // Snapshots are never read back, so they need not survive a power failure
        file_storage::write_atomic(&path, &encoded, Durability::Os)?;
        Ok(())
    }

    /// Load the index from disk. Returns None if file doesn't exist.
    pub fn load(data_path: &str, collection: &str, field: &str, key: Option<&[u8; 32]>) -> DbResult<Option<Self>> {
        let path = index_path(data_path, collection, field);
        if !path.exists() {
            return Ok(None);
        }
        let data = fs::read(&path)?;
        let decoded = codec::decode_raw(&data, key)?;
        let idx: UniqueIndex = serde_json::from_slice(&decoded)?;
        Ok(Some(idx))
    }

    /// Delete the index file from disk.
    pub fn delete_file(data_path: &str, collection: &str, field: &str) -> DbResult<()> {
        let path = index_path(data_path, collection, field);
        if path.exists() {
            fs::remove_file(path)?;
        }
        // Also clean up legacy .idx.json
        let legacy = Path::new(data_path)
            .join("indexes")
            .join(format!("{}_{}.idx.json", collection, field));
        if legacy.exists() {
            let _ = fs::remove_file(legacy);
        }
        Ok(())
    }
}

fn index_path(data_path: &str, collection: &str, field: &str) -> std::path::PathBuf {
    Path::new(data_path)
        .join("indexes")
        .join(format!("{}_{}.idx.anvil", collection, field))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn index_over(field: &str, docs: &[Value]) -> UniqueIndex {
        let mut idx = UniqueIndex::new(field);
        idx.rebuild(docs).unwrap();
        idx
    }

    #[test]
    fn values_of_different_types_do_not_collide() {
        let idx = index_over("r", &[json!({"r": 1}), json!({"r": "null"})]);

        assert!(idx.check(&json!({"r": "1"}), None).is_ok());
        assert!(idx.check(&json!({"r": 1}), None).is_err());
        assert!(idx.check(&json!({"r": "null"}), None).is_err());
    }

    #[test]
    fn nulls_do_not_collide() {
        let idx = index_over("r", &[json!({"r": null}), json!({"r": null})]);
        assert!(idx.check(&json!({"r": null}), None).is_ok());

        let idx = index_over("a,b", &[json!({"a": "x", "b": null}), json!({"a": "x", "b": null})]);
        assert!(idx.entries.is_empty());
    }

    #[test]
    fn composite_key_only_collides_when_all_fields_match() {
        let idx = index_over("a,b", &[json!({"a": "x", "b": 1})]);

        assert!(idx.check(&json!({"a": "x", "b": 2}), None).is_ok());
        assert!(idx.check(&json!({"a": "y", "b": 1}), None).is_ok());
        let error = idx.check(&json!({"a": "x", "b": 1}), None).unwrap_err();
        assert_eq!(error.to_string(), "Duplicate key on field 'a,b': x, 1");
    }

    #[test]
    fn composite_key_cannot_be_forged_with_separators() {
        let idx = index_over("a,b", &[json!({"a": "x\",\"y", "b": "z"})]);

        assert!(idx.check(&json!({"a": "x", "b": "y\",\"z"}), None).is_ok());
    }

    #[test]
    fn documents_missing_a_field_are_not_constrained() {
        let idx = index_over("a,b", &[json!({"a": "x"}), json!({"a": "x"})]);

        assert!(idx.entries.is_empty());
    }

    #[test]
    fn a_document_does_not_collide_with_itself() {
        let idx = index_over("r", &[json!({"r": "A"})]);

        assert!(idx.check(&json!({"r": "A"}), Some(0)).is_ok());
    }
}
