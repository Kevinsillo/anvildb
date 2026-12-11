//! C API: a thin transport for [`crate::protocol`].
//!
//! Every string returned must be released with `anvildb_free_string`.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use serde_json::Value;

use crate::engine::Engine;
use crate::error::{DbError, DbResult};
use crate::protocol;

/// Opaque handle to the engine.
pub type AnvilDbHandle = *mut Engine;

thread_local! {
    /// Why the last `anvildb_open` of this thread failed (there is no handle to ask).
    static OPEN_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Read a C string argument.
unsafe fn read_arg<'a>(ptr: *const c_char, name: &str) -> DbResult<&'a str> {
    let invalid = || DbError::InvalidArgument(format!("{} must be a UTF-8 string", name));
    if ptr.is_null() {
        return Err(invalid());
    }
    CStr::from_ptr(ptr).to_str().map_err(|_| invalid())
}

fn string_to_c(s: String) -> *const c_char {
    // Responses are JSON, where NUL is always escaped
    CString::new(s).map_or(std::ptr::null(), |s| s.into_raw() as *const c_char)
}

/// Open (or create) a database. `encryption_key` is a 64-character hex string or
/// `NULL`. Returns `NULL` on failure; see `anvildb_open_error`.
#[no_mangle]
pub unsafe extern "C" fn anvildb_open(
    data_path: *const c_char,
    encryption_key: *const c_char,
) -> AnvilDbHandle {
    #[cfg(feature = "debug-logs")]
    let _ = env_logger::try_init();

    let result = read_arg(data_path, "data_path").and_then(|path| {
        let key = if encryption_key.is_null() {
            None
        } else {
            Some(read_arg(encryption_key, "encryption_key")?)
        };
        protocol::open(path, key)
    });

    match result {
        Ok(engine) => Box::into_raw(Box::new(engine)),
        Err(e) => {
            log::error!("anvildb_open failed: {}", e);
            let error = protocol::response(Err(e), Vec::new());
            OPEN_ERROR.with(|slot| *slot.borrow_mut() = Some(error));
            std::ptr::null_mut()
        }
    }
}

/// Error response of the last failed `anvildb_open` on this thread, or `NULL`.
#[no_mangle]
pub extern "C" fn anvildb_open_error() -> *const c_char {
    OPEN_ERROR.with(|slot| slot.borrow().clone().map_or(std::ptr::null(), string_to_c))
}

/// Run a JSON request and return the JSON response.
#[no_mangle]
pub unsafe extern "C" fn anvildb_call(
    handle: AnvilDbHandle,
    request: *const c_char,
) -> *const c_char {
    let response = match (handle.as_ref(), read_arg(request, "request")) {
        (Some(engine), Ok(request)) => protocol::handle(engine, request),
        (None, _) => {
            let closed = DbError::InvalidArgument("Database is not open".into());
            protocol::response(Err::<Value, _>(closed), Vec::new())
        }
        (_, Err(e)) => protocol::response(Err(e), Vec::new()),
    };
    string_to_c(response)
}

/// Flush pending writes and release the handle.
#[no_mangle]
pub unsafe extern "C" fn anvildb_close(handle: AnvilDbHandle) {
    if handle.is_null() {
        return;
    }
    let closed = protocol::guard(|| {
        drop(Box::from_raw(handle));
        Ok(())
    });
    if let Err(e) = closed {
        log::error!("anvildb_close failed: {}", e);
    }
}

#[no_mangle]
pub unsafe extern "C" fn anvildb_free_string(ptr: *const c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr as *mut c_char));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    unsafe fn take(ptr: *const c_char) -> Value {
        let value = serde_json::from_str(CStr::from_ptr(ptr).to_str().unwrap()).unwrap();
        anvildb_free_string(ptr);
        value
    }

    #[test]
    fn failed_open_reports_why() {
        let dir = TempDir::new();
        let path = CString::new(dir.path()).unwrap();
        let key = CString::new("not-a-key").unwrap();

        unsafe {
            assert!(anvildb_open(path.as_ptr(), key.as_ptr()).is_null());
            let error = take(anvildb_open_error());
            assert_eq!(error["error_code"], 1800);
            assert!(error["error"].as_str().unwrap().contains("64-character"));
        }
    }

    #[test]
    fn requests_go_through_a_handle() {
        let dir = TempDir::new();
        let path = CString::new(dir.path()).unwrap();
        let request = CString::new(r#"{"cmd":"version"}"#).unwrap();

        unsafe {
            let handle = anvildb_open(path.as_ptr(), std::ptr::null());
            assert_eq!(take(anvildb_call(handle, request.as_ptr()))["ok"], true);
            assert_eq!(take(anvildb_call(handle, std::ptr::null()))["error_code"], 1800);
            anvildb_close(handle);
            assert_eq!(take(anvildb_call(std::ptr::null_mut(), request.as_ptr()))["ok"], false);
        }
    }
}
