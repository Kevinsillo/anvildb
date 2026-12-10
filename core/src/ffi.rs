use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use serde_json::Value;

use crate::engine::Engine;
use crate::error::{DbError, DbResult};

/// Opaque handle to the engine.
pub type AnvilDbHandle = *mut Engine;

/// Convert a `*const c_char` to a `&str`. Returns `None` if the pointer is null
/// or the data is not valid UTF-8.
pub unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok()
}

/// Convert a Rust `String` into a `*const c_char` that the caller must free
/// with `anvildb_free_string`. The memory is leaked intentionally.
pub fn string_to_c(s: String) -> *const c_char {
    match CString::new(s) {
        Ok(cs) => cs.into_raw() as *const c_char,
        Err(_) => std::ptr::null(),
    }
}

/// Reclaim a C string previously returned by `string_to_c`.
pub unsafe fn free_c_string(ptr: *const c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr as *mut c_char));
    }
}

/// Parse the key passed on open. A malformed key is an error: ignoring it would
/// silently create an unencrypted database.
pub fn parse_optional_key(hex: Option<&str>) -> DbResult<Option<[u8; 32]>> {
    hex.map(|hex| {
        parse_hex_key(hex).ok_or_else(|| {
            DbError::InvalidArgument(
                "Encryption key must be a 64-character hex string (32 bytes)".into(),
            )
        })
    })
    .transpose()
}

thread_local! {
    /// Why the last `anvildb_open` of this thread failed (there is no handle to ask).
    static OPEN_ERROR: RefCell<Option<(String, i32)>> = const { RefCell::new(None) };
}

/// Parse a hex string into a 32-byte key. Returns None if invalid.
pub fn parse_hex_key(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for i in 0..32 {
        key[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(key)
}

/// Serialize a document result, recording the error if there is one.
fn document_to_c(eng: &Engine, result: DbResult<Value>) -> *const c_char {
    match result {
        Ok(doc) => string_to_c(doc.to_string()),
        Err(e) => {
            eng.set_error_from(&e);
            std::ptr::null()
        }
    }
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_open(
    data_path: *const c_char,
    encryption_key: *const c_char,
) -> AnvilDbHandle {
    #[cfg(feature = "debug-logs")]
    let _ = env_logger::try_init();

    let result = match cstr_to_str(data_path) {
        Some(path) => parse_optional_key(cstr_to_str(encryption_key))
            .and_then(|key| Engine::open(path, key.as_ref())),
        None => Err(DbError::InvalidArgument("Invalid data path".into())),
    };

    match result {
        Ok(eng) => Box::into_raw(Box::new(eng)),
        Err(e) => {
            log::error!("anvildb_open failed: {}", e);
            OPEN_ERROR.with(|slot| *slot.borrow_mut() = Some((e.to_string(), e.code())));
            std::ptr::null_mut()
        }
    }
}

/// Message of the last failed `anvildb_open` on this thread, or `NULL`.
/// The caller must free it with `anvildb_free_string`.
#[no_mangle]
pub extern "C" fn anvildb_open_error() -> *const c_char {
    OPEN_ERROR.with(|slot| match slot.borrow().as_ref() {
        Some((message, _)) => string_to_c(message.clone()),
        None => std::ptr::null(),
    })
}

/// Error code of the last failed `anvildb_open` on this thread, or 0.
#[no_mangle]
pub extern "C" fn anvildb_open_error_code() -> i32 {
    OPEN_ERROR.with(|slot| slot.borrow().as_ref().map_or(0, |(_, code)| *code))
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_close(handle: AnvilDbHandle) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_shutdown(handle: AnvilDbHandle) {
    if !handle.is_null() {
        let eng = Box::from_raw(handle);
        // flush + thread join happens in Drop
        drop(eng);
    }
}

// ---------------------------------------------------------------------------
// Collections
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_create_collection(
    handle: AnvilDbHandle,
    name: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let name = match cstr_to_str(name) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };

    match eng.create_collection(name) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_drop_collection(
    handle: AnvilDbHandle,
    name: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let name = match cstr_to_str(name) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };

    match eng.drop_collection(name) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_list_collections(
    handle: AnvilDbHandle,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };

    match eng.list_collections() {
        Ok(names) => {
            let json = serde_json::to_string(&names).unwrap_or_else(|_| "[]".into());
            string_to_c(json)
        }
        Err(e) => {
            eng.set_error_from(&e);
            std::ptr::null()
        }
    }
}

// ---------------------------------------------------------------------------
// CRUD
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_insert(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_doc: *const c_char,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return std::ptr::null();
        }
    };
    let json_doc = match cstr_to_str(json_doc) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid JSON document".into());
            return std::ptr::null();
        }
    };

    match eng.insert(collection, json_doc) {
        Ok(doc) => {
            let json = serde_json::to_string(&doc).unwrap_or_else(|_| "{}".into());
            string_to_c(json)
        }
        Err(e) => {
            eng.set_error_from(&e);
            std::ptr::null()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_find_by_id(
    handle: AnvilDbHandle,
    collection: *const c_char,
    id: *const c_char,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return std::ptr::null();
        }
    };
    let id = match cstr_to_str(id) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid id".into());
            return std::ptr::null();
        }
    };

    match eng.find_by_id(collection, id) {
        Ok(doc) => {
            let json = serde_json::to_string(&doc).unwrap_or_else(|_| "{}".into());
            string_to_c(json)
        }
        Err(e) => {
            eng.set_error_from(&e);
            std::ptr::null()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_update(
    handle: AnvilDbHandle,
    collection: *const c_char,
    id: *const c_char,
    json_doc: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let id = match cstr_to_str(id) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid id".into());
            return -1;
        }
    };
    let json_doc = match cstr_to_str(json_doc) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid JSON document".into());
            return -1;
        }
    };

    match eng.update(collection, id, json_doc) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_delete(
    handle: AnvilDbHandle,
    collection: *const c_char,
    id: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let id = match cstr_to_str(id) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid id".into());
            return -1;
        }
    };

    match eng.delete(collection, id) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_bulk_insert(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_docs: *const c_char,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return std::ptr::null();
        }
    };
    let json_docs = match cstr_to_str(json_docs) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid JSON documents".into());
            return std::ptr::null();
        }
    };

    match eng.bulk_insert(collection, json_docs) {
        Ok(docs) => {
            let json = serde_json::to_string(&docs).unwrap_or_else(|_| "[]".into());
            string_to_c(json)
        }
        Err(e) => {
            eng.set_error_from(&e);
            std::ptr::null()
        }
    }
}

// ---------------------------------------------------------------------------
// Bulk mutations
// ---------------------------------------------------------------------------

/// Returns the resulting document as JSON (free it), or `NULL` on error.
#[no_mangle]
pub unsafe extern "C" fn anvildb_patch(
    handle: AnvilDbHandle,
    collection: *const c_char,
    id: *const c_char,
    json_patch: *const c_char,
    only_empty: i32,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };
    let (Some(collection), Some(id), Some(patch)) =
        (cstr_to_str(collection), cstr_to_str(id), cstr_to_str(json_patch))
    else {
        eng.set_error("Invalid argument".into());
        return std::ptr::null();
    };

    document_to_c(eng, eng.patch(collection, id, patch, only_empty != 0))
}

/// Returns the resulting document as JSON (free it), or `NULL` on error.
#[no_mangle]
pub unsafe extern "C" fn anvildb_upsert(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_match: *const c_char,
    json_doc: *const c_char,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };
    let (Some(collection), Some(criteria), Some(doc)) =
        (cstr_to_str(collection), cstr_to_str(json_match), cstr_to_str(json_doc))
    else {
        eng.set_error("Invalid argument".into());
        return std::ptr::null();
    };

    document_to_c(eng, eng.upsert(collection, criteria, doc))
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_update_where(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_filter: *const c_char,
    json_doc: *const c_char,
) -> i64 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let filter = match cstr_to_str(json_filter) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid filter JSON".into());
            return -1;
        }
    };
    let doc = match cstr_to_str(json_doc) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid document JSON".into());
            return -1;
        }
    };

    match eng.update_where(collection, filter, doc) {
        Ok(n) => n,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_delete_where(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_filter: *const c_char,
) -> i64 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let filter = match cstr_to_str(json_filter) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid filter JSON".into());
            return -1;
        }
    };

    match eng.delete_where(collection, filter) {
        Ok(n) => n,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_query(
    handle: AnvilDbHandle,
    json_query_spec: *const c_char,
) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };
    let spec = match cstr_to_str(json_query_spec) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid query spec".into());
            return std::ptr::null();
        }
    };

    match eng.query(spec) {
        Ok(results) => {
            let json = serde_json::to_string(&results).unwrap_or_else(|_| "[]".into());
            string_to_c(json)
        }
        Err(e) => {
            eng.set_error_from(&e);
            std::ptr::null()
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_count(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_filter: *const c_char,
) -> i64 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let filter = cstr_to_str(json_filter).unwrap_or("");

    match eng.count(collection, filter) {
        Ok(n) => n,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

// ---------------------------------------------------------------------------
// Indexes
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_create_index(
    handle: AnvilDbHandle,
    collection: *const c_char,
    field: *const c_char,
    index_type: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let field = match cstr_to_str(field) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid field name".into());
            return -1;
        }
    };
    let idx_type = cstr_to_str(index_type).unwrap_or("hash");

    match eng.create_index(collection, field, idx_type) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_drop_index(
    handle: AnvilDbHandle,
    collection: *const c_char,
    field: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let field = match cstr_to_str(field) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid field name".into());
            return -1;
        }
    };

    match eng.drop_index(collection, field) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

// ---------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_set_schema(
    handle: AnvilDbHandle,
    collection: *const c_char,
    json_schema: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };
    let schema = match cstr_to_str(json_schema) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid schema JSON".into());
            return -1;
        }
    };

    match eng.set_schema(collection, schema) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

// ---------------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_clear_cache(handle: AnvilDbHandle) {
    if let Some(eng) = handle.as_ref() {
        eng.clear_cache();
    }
}

// ---------------------------------------------------------------------------
// Buffer control
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_flush(handle: AnvilDbHandle) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };

    match eng.flush() {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_flush_collection(
    handle: AnvilDbHandle,
    collection: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let collection = match cstr_to_str(collection) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid collection name".into());
            return -1;
        }
    };

    match eng.flush_collection(collection) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_configure_buffer(
    handle: AnvilDbHandle,
    max_docs: i32,
    flush_interval_secs: i32,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };

    if max_docs < 1 || flush_interval_secs < 1 {
        eng.set_error("max_docs and flush_interval_secs must be >= 1".into());
        return -1;
    }

    eng.configure_buffer(max_docs as usize, flush_interval_secs as u64);
    0
}

// ---------------------------------------------------------------------------
// Encryption
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_encrypt(
    handle: AnvilDbHandle,
    encryption_key: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let hex = match cstr_to_str(encryption_key) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid encryption key".into());
            return -1;
        }
    };
    let key = match parse_hex_key(hex) {
        Some(k) => k,
        None => {
            eng.set_error("Encryption key must be a 64-character hex string (32 bytes)".into());
            return -1;
        }
    };

    match eng.encrypt(&key) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_decrypt(
    handle: AnvilDbHandle,
    encryption_key: *const c_char,
) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return -1,
    };
    let hex = match cstr_to_str(encryption_key) {
        Some(s) => s,
        None => {
            eng.set_error("Invalid encryption key".into());
            return -1;
        }
    };
    let key = match parse_hex_key(hex) {
        Some(k) => k,
        None => {
            eng.set_error("Encryption key must be a 64-character hex string (32 bytes)".into());
            return -1;
        }
    };

    match eng.decrypt(&key) {
        Ok(()) => 0,
        Err(e) => {
            eng.set_error_from(&e);
            -1
        }
    }
}

// ---------------------------------------------------------------------------
// Errors + Warnings
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_last_error(handle: AnvilDbHandle) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };

    match eng.take_error() {
        Some(msg) => string_to_c(msg),
        None => std::ptr::null(),
    }
}

/// Return all accumulated warnings as a JSON array and clear them.
/// Returns `NULL` if there are no warnings.
#[no_mangle]
pub unsafe extern "C" fn anvildb_last_warning(handle: AnvilDbHandle) -> *const c_char {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return std::ptr::null(),
    };

    let warnings = eng.take_warnings();
    if warnings.is_empty() {
        return std::ptr::null();
    }

    let json = serde_json::to_string(&warnings).unwrap_or_else(|_| "[]".into());
    string_to_c(json)
}

/// Return the numeric error code for the last error (0 = no error).
/// The code is cleared after this call.
#[no_mangle]
pub unsafe extern "C" fn anvildb_last_error_code(handle: AnvilDbHandle) -> i32 {
    let eng = match handle.as_ref() {
        Some(e) => e,
        None => return 0,
    };

    eng.take_error_code()
}

// ---------------------------------------------------------------------------
// Memory management
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn anvildb_free_string(ptr: *const c_char) {
    free_c_string(ptr);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn malformed_key_is_rejected_instead_of_ignored() {
        assert!(parse_optional_key(None).unwrap().is_none());
        assert!(parse_optional_key(Some(&"ab".repeat(32))).unwrap().is_some());
        assert!(parse_optional_key(Some("not-a-key")).is_err());
        assert!(parse_optional_key(Some("")).is_err());
    }

    #[test]
    fn failed_open_reports_why() {
        let dir = TempDir::new();
        let path = CString::new(dir.path()).unwrap();
        let key = CString::new("not-a-key").unwrap();

        unsafe {
            assert!(anvildb_open(path.as_ptr(), key.as_ptr()).is_null());
            let message = anvildb_open_error();
            assert!(cstr_to_str(message).unwrap().contains("64-character"));
            anvildb_free_string(message);
        }
        assert_eq!(anvildb_open_error_code(), 1800);
    }
}
