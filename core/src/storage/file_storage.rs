use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::DbResult;
use crate::storage::codec;

/// Return the path to a collection's compressed file.
pub fn collection_path(data_path: &str, name: &str) -> PathBuf {
    Path::new(data_path)
        .join("collections")
        .join(format!("{}.anvil", name))
}

/// Return the path to a legacy NDJSON file.
fn legacy_ndjson_path(data_path: &str, name: &str) -> PathBuf {
    Path::new(data_path)
        .join("collections")
        .join(format!("{}.ndjson", name))
}

/// Return the path to a legacy JSON array file.
fn legacy_json_path(data_path: &str, name: &str) -> PathBuf {
    Path::new(data_path)
        .join("collections")
        .join(format!("{}.json", name))
}

/// Ensure the collections directory exists.
pub fn ensure_collections_dir(data_path: &str) -> DbResult<()> {
    let dir = Path::new(data_path).join("collections");
    fs::create_dir_all(&dir)?;
    Ok(())
}

/// Ensure the indexes directory exists.
pub fn ensure_indexes_dir(data_path: &str) -> DbResult<()> {
    let dir = Path::new(data_path).join("indexes");
    fs::create_dir_all(&dir)?;
    Ok(())
}

/// Whether a collection still has files in a legacy format.
pub fn has_legacy_file(data_path: &str, name: &str) -> bool {
    legacy_ndjson_path(data_path, name).exists() || legacy_json_path(data_path, name).exists()
}

/// Migrate legacy formats (.json, .ndjson) to .anvil if they exist.
/// Requires the database lock.
pub fn migrate_if_legacy(data_path: &str, name: &str, key: Option<&[u8; 32]>) -> DbResult<()> {
    let anvil = collection_path(data_path, name);
    if anvil.exists() {
        // Already migrated — clean up legacy files
        let _ = fs::remove_file(legacy_ndjson_path(data_path, name));
        let _ = fs::remove_file(legacy_json_path(data_path, name));
        return Ok(());
    }

    // Try NDJSON first
    let ndjson = legacy_ndjson_path(data_path, name);
    if ndjson.exists() {
        let contents = fs::read_to_string(&ndjson)?;
        let docs = parse_ndjson(&contents);
        let encoded = codec::encode_docs(&docs, key)?;
        write_atomic(&anvil, &encoded, Durability::Disk)?;
        fs::remove_file(&ndjson)?;
        return Ok(());
    }

    // Try legacy JSON array
    let json = legacy_json_path(data_path, name);
    if json.exists() {
        let contents = fs::read_to_string(&json)?;
        let trimmed = contents.trim();
        let docs: Vec<Value> = if trimmed.is_empty() || trimmed == "[]" {
            Vec::new()
        } else {
            serde_json::from_str(trimmed)?
        };
        let encoded = codec::encode_docs(&docs, key)?;
        write_atomic(&anvil, &encoded, Durability::Disk)?;
        fs::remove_file(&json)?;
        return Ok(());
    }

    Ok(())
}

/// Parse NDJSON content into documents.
fn parse_ndjson(content: &str) -> Vec<Value> {
    content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// How far a write must have gone before it counts as done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Durability {
    /// Handed to the operating system: survives the death of the process.
    Os,
    /// On the device: also survives a power failure.
    Disk,
}

/// Replace a file's contents so that readers see either the old or the new
/// version, never a partial one (temp file + rename).
///
/// Callers must hold the database lock: the temp name is only unique per process.
pub fn write_atomic(path: &Path, contents: &[u8], durability: Durability) -> DbResult<()> {
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("data");
    let tmp_path = path.with_file_name(format!(".{}.{}.tmp", file_name, std::process::id()));

    let mut tmp = fs::File::create(&tmp_path)?;
    tmp.write_all(contents)?;
    if durability == Durability::Disk {
        tmp.sync_all()?;
    }
    drop(tmp);
    fs::rename(&tmp_path, path)?;

    match path.parent() {
        Some(dir) if durability == Durability::Disk => sync_dir(dir),
        _ => Ok(()),
    }
}

/// Make the renames done in a directory survive a power failure.
#[cfg(all(unix, not(miri)))]
pub fn sync_dir(dir: &Path) -> DbResult<()> {
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Directories cannot be opened to be synced outside Unix, and Miri cannot
/// `fsync` them either.
#[cfg(any(not(unix), miri))]
pub fn sync_dir(_dir: &Path) -> DbResult<()> {
    Ok(())
}

/// Delete a collection file.
pub fn delete_collection_file(data_path: &str, name: &str) -> DbResult<()> {
    // Remove .anvil file
    let path = collection_path(data_path, name);
    if path.exists() {
        fs::remove_file(&path)?;
    }
    // Remove legacy files if still present
    let ndjson = legacy_ndjson_path(data_path, name);
    if ndjson.exists() {
        let _ = fs::remove_file(&ndjson);
    }
    let json = legacy_json_path(data_path, name);
    if json.exists() {
        let _ = fs::remove_file(&json);
    }
    Ok(())
}

/// List collection names by scanning the collections directory.
/// Detects .anvil, .ndjson and legacy .json files.
pub fn list_collection_files(data_path: &str) -> DbResult<Vec<String>> {
    let dir = Path::new(data_path).join("collections");
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut names = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str());
        if ext == Some("anvil") || ext == Some("ndjson") || ext == Some("json") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                // Skip temp/lock files
                if stem.starts_with('.') {
                    continue;
                }
                if !names.contains(&stem.to_string()) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn write_atomic_replaces_contents_without_leftovers() {
        let dir = TempDir::new();
        let path = Path::new(dir.path()).join("file");

        write_atomic(&path, b"one", Durability::Os).unwrap();
        write_atomic(&path, b"two", Durability::Disk).unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn listing_ignores_temporary_and_definition_files() {
        let dir = TempDir::new();
        ensure_collections_dir(dir.path()).unwrap();
        let collections = Path::new(dir.path()).join("collections");
        for file in ["b.anvil", "a.anvil", "a.def", ".a.anvil.1.tmp"] {
            fs::write(collections.join(file), b"").unwrap();
        }

        assert_eq!(list_collection_files(dir.path()).unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn legacy_ndjson_is_migrated() {
        let dir = TempDir::new();
        ensure_collections_dir(dir.path()).unwrap();
        let legacy = legacy_ndjson_path(dir.path(), "c");
        fs::write(&legacy, "{\"id\":\"1\"}\n").unwrap();

        migrate_if_legacy(dir.path(), "c", None).unwrap();

        let data = fs::read(collection_path(dir.path(), "c")).unwrap();
        assert_eq!(codec::decode_docs(&data, None).unwrap(), vec![serde_json::json!({"id": "1"})]);
        assert!(!has_legacy_file(dir.path(), "c"));
    }
}
