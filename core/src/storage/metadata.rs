use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::DbResult;
use crate::storage::codec;
use crate::storage::file_storage::{self, Durability};

const METADATA_FILE: &str = "metadata.json";
const CURRENT_VERSION: u32 = 3;
const KEY_CHECK_CONTENT: &[u8] = b"anvildb";

/// Database metadata stored as plain JSON (never encrypted).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbMetadata {
    pub version: u32,
    pub encrypted: bool,
    /// A known text encrypted with the key, to recognize a wrong one even when
    /// there are no collections. Absent in databases encrypted before 0.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_check: Option<Vec<u8>>,
}

impl Default for DbMetadata {
    fn default() -> Self {
        DbMetadata {
            version: CURRENT_VERSION,
            encrypted: false,
            key_check: None,
        }
    }
}

impl DbMetadata {
    /// Record the key the database is encrypted with, or that it is not.
    pub fn set_key(&mut self, key: Option<&[u8; 32]>) -> DbResult<()> {
        self.encrypted = key.is_some();
        self.key_check = key
            .map(|key| codec::encode_raw(KEY_CHECK_CONTENT, Some(key)))
            .transpose()?;
        Ok(())
    }

    /// Check a key against the stored value. `None` if there is nothing stored.
    pub fn check_key(&self, key: &[u8; 32]) -> Option<DbResult<()>> {
        // Decryption is authenticated: it only succeeds with the right key
        self.key_check
            .as_ref()
            .map(|check| codec::decode_raw(check, Some(key)).map(drop))
    }

    /// Load metadata from the DB directory. Returns `(metadata, existed)`.
    /// If the file doesn't exist, returns the default metadata with `existed = false`.
    pub fn load(data_path: &str) -> DbResult<(Self, bool)> {
        let path = Path::new(data_path).join(METADATA_FILE);
        if !path.exists() {
            return Ok((Self::default(), false));
        }
        let contents = fs::read_to_string(&path)?;
        let meta: DbMetadata = serde_json::from_str(&contents)?;
        Ok((meta, true))
    }

    /// Save metadata to the DB directory.
    pub fn save(&self, data_path: &str) -> DbResult<()> {
        let path = Path::new(data_path).join(METADATA_FILE);
        let json = serde_json::to_string_pretty(self)?;
        file_storage::write_atomic(&path, json.as_bytes(), Durability::Disk)?;
        Ok(())
    }
}
