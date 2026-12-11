//! Crash-safe replacement of every collection file, used to change encryption.
//!
//! 1. The new files are staged next to the current ones.
//! 2. The commit marker is written: from here on the change will happen.
//! 3. The staged files replace the current ones.
//!
//! Whoever finds the marker completes step 3, which needs no key. Staged files
//! without a marker are leftovers of an attempt that never committed.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::DbResult;
use crate::storage::file_storage::{self, Durability};
use crate::storage::metadata::DbMetadata;

const MARKER_FILE: &str = "rekey.json";
const STAGED_EXTENSION: &str = "rekey";

fn marker_path(data_path: &str) -> PathBuf {
    Path::new(data_path).join(MARKER_FILE)
}

fn files_in(data_path: &str, dir: &str) -> DbResult<Vec<PathBuf>> {
    let entries = match fs::read_dir(Path::new(data_path).join(dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    entries.map(|entry| Ok(entry?.path())).collect()
}

fn staged_files(data_path: &str) -> DbResult<Vec<PathBuf>> {
    let mut files = files_in(data_path, "collections")?;
    files.retain(|path| path.extension().is_some_and(|ext| ext == STAGED_EXTENSION));
    Ok(files)
}

/// Stage the new contents of a collection. Requires the database lock.
pub fn stage(data_path: &str, name: &str, contents: &[u8]) -> DbResult<()> {
    let mut path = file_storage::collection_path(data_path, name).into_os_string();
    path.push(".");
    path.push(STAGED_EXTENSION);
    file_storage::write_atomic(Path::new(&path), contents, Durability::Disk)
}

/// Remove leftovers, which a later commit would otherwise apply.
pub fn discard_staged(data_path: &str) -> DbResult<()> {
    for path in staged_files(data_path)? {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Decide that the staged files replace the current ones.
pub fn commit(data_path: &str, metadata: &DbMetadata) -> DbResult<()> {
    let marker = serde_json::to_vec(metadata)?;
    file_storage::write_atomic(&marker_path(data_path), &marker, Durability::Disk)
}

pub fn is_pending(data_path: &str) -> bool {
    marker_path(data_path).exists()
}

/// Apply a committed change, if there is one. Requires the database lock.
pub fn complete(data_path: &str) -> DbResult<()> {
    let marker = match fs::read(marker_path(data_path)) {
        Ok(marker) => marker,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let metadata: DbMetadata = serde_json::from_slice(&marker)?;

    for staged in staged_files(data_path)? {
        fs::rename(&staged, staged.with_extension(""))?;
    }
    // The renames must be on disk before the marker that would redo them goes
    file_storage::sync_dir(&Path::new(data_path).join("collections"))?;
    // Index snapshots are never read back, but would keep the old encryption
    for snapshot in files_in(data_path, "indexes")? {
        fs::remove_file(snapshot)?;
    }
    metadata.save(data_path)?;
    fs::remove_file(marker_path(data_path))?;
    Ok(())
}
