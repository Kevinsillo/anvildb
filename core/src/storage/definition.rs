//! Persisted schema and index declarations of a collection.
//!
//! Only declarations are stored: index contents are rebuilt from the documents
//! on load, so they can never be out of date.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::DbResult;
use crate::storage::file_storage::{self, Durability};
use crate::validation::schema::Schema;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexKind {
    Hash,
    Unique,
    Range,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexDefinition {
    pub field: String,
    pub kind: IndexKind,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CollectionDefinition {
    pub schema: Option<Schema>,
    pub indexes: Vec<IndexDefinition>,
}

/// The extension must not be one that `list_collection_files` picks up.
fn definition_path(data_path: &str, name: &str) -> PathBuf {
    Path::new(data_path)
        .join("collections")
        .join(format!("{}.def", name))
}

/// Raw definition file, empty if the collection has none.
pub fn read_raw(data_path: &str, name: &str) -> DbResult<Vec<u8>> {
    match fs::read(definition_path(data_path, name)) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

pub fn parse(raw: &[u8]) -> DbResult<CollectionDefinition> {
    if raw.is_empty() {
        return Ok(CollectionDefinition::default());
    }
    Ok(serde_json::from_slice(raw)?)
}

/// Persist a definition and return the bytes written.
pub fn write(
    data_path: &str,
    name: &str,
    definition: &CollectionDefinition,
    durability: Durability,
) -> DbResult<Vec<u8>> {
    let raw = serde_json::to_vec(definition)?;
    file_storage::write_atomic(&definition_path(data_path, name), &raw, durability)?;
    Ok(raw)
}

pub fn delete(data_path: &str, name: &str) -> DbResult<()> {
    match fs::remove_file(definition_path(data_path, name)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use serde_json::json;

    #[test]
    fn definition_round_trips_and_is_not_a_collection() {
        let dir = TempDir::new();
        file_storage::ensure_collections_dir(dir.path()).unwrap();
        let definition = CollectionDefinition {
            schema: Some(Schema::from_value(&json!({"n": "int"})).unwrap()),
            indexes: vec![IndexDefinition {
                field: "ref".into(),
                kind: IndexKind::Unique,
            }],
        };

        write(dir.path(), "c", &definition, Durability::Disk).unwrap();
        let loaded = parse(&read_raw(dir.path(), "c").unwrap()).unwrap();

        assert_eq!(loaded.indexes, definition.indexes);
        assert!(loaded.schema.unwrap().validate(&json!({"n": "x"})).is_err());
        assert!(file_storage::list_collection_files(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn missing_definition_is_empty() {
        let dir = TempDir::new();
        let definition = parse(&read_raw(dir.path(), "c").unwrap()).unwrap();

        assert!(definition.schema.is_none());
        assert!(definition.indexes.is_empty());
        delete(dir.path(), "c").unwrap();
    }
}
