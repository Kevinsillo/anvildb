use crate::collection::collection::{Collection, Stamp};
use crate::error::{DbError, DbResult};
use crate::index::hash_index::HashIndex;
use crate::index::range_index::RangeIndex;
use crate::index::unique_index::UniqueIndex;
use crate::storage::{codec, definition, file_storage};
use crate::storage::file_storage::Durability;

/// Names become file names, so they must not escape the data directory.
pub fn validate_name(name: &str) -> DbResult<()> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '\0']) {
        return Err(DbError::InvalidArgument(format!("Invalid name: '{}'", name)));
    }
    Ok(())
}

/// Build a collection from the contents of its files.
pub fn load_collection(name: &str, stamp: Stamp, key: Option<&[u8; 32]>) -> DbResult<Collection> {
    let mut col = Collection::new(name);
    col.load(codec::decode_docs(&stamp.data, key)?);
    col.apply_definition(definition::parse(&stamp.definition)?)?;
    col.stamp = stamp;
    Ok(col)
}

/// Create a new empty collection on disk.
pub fn create_collection(
    data_path: &str,
    name: &str,
    key: Option<&[u8; 32]>,
    durability: Durability,
) -> DbResult<Collection> {
    validate_name(name)?;
    file_storage::ensure_collections_dir(data_path)?;
    let path = file_storage::collection_path(data_path, name);
    if path.exists() {
        return Err(DbError::CollectionAlreadyExists(name.to_string()));
    }
    definition::delete(data_path, name)?;

    let mut col = Collection::new(name);
    col.stamp.data = codec::encode_docs(&col.documents, key)?;
    file_storage::write_atomic(&path, &col.stamp.data, durability)?;
    Ok(col)
}

/// Drop a collection, its definition and its index files from disk.
pub fn drop_collection(data_path: &str, name: &str) -> DbResult<()> {
    if !file_storage::list_collection_files(data_path)?.iter().any(|n| n == name) {
        return Err(DbError::CollectionNotFound(name.to_string()));
    }

    for index in definition::parse(&definition::read_raw(data_path, name)?)?.indexes {
        HashIndex::delete_file(data_path, name, &index.field)?;
        UniqueIndex::delete_file(data_path, name, &index.field)?;
        RangeIndex::delete_file(data_path, name, &index.field)?;
    }
    definition::delete(data_path, name)?;
    file_storage::delete_collection_file(data_path, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_the_data_directory() {
        for name in ["", ".hidden", "..", "../out", "a/b", "a\\b"] {
            assert!(validate_name(name).is_err(), "{name:?} should be rejected");
        }
        for name in ["users", "user_orders", "log.2026", "años"] {
            assert!(validate_name(name).is_ok(), "{name:?} should be accepted");
        }
    }
}
