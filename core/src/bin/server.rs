use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use anvildb::engine::Engine;
use anvildb::error::DbResult;
use anvildb::ffi::{parse_hex_key, parse_optional_key};

// ---------------------------------------------------------------------------
// Protocol types
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Request {
    cmd: String,
    #[serde(default)]
    params: Value,
}

#[derive(Serialize)]
struct Response {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<i32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

impl Response {
    fn ok(data: Value, warnings: Vec<String>) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            error_code: None,
            warnings,
        }
    }

    fn ok_null(warnings: Vec<String>) -> Self {
        Self {
            ok: true,
            data: None,
            error: None,
            error_code: None,
            warnings,
        }
    }

    fn err(msg: String, code: i32, warnings: Vec<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(msg),
            error_code: Some(code),
            warnings,
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn param_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("Missing or invalid param: {}", key))
}

fn param_str_opt<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(|v| v.as_str())
}

fn param_i64(params: &Value, key: &str) -> Result<i64, String> {
    params
        .get(key)
        .and_then(|v| v.as_i64())
        .ok_or_else(|| format!("Missing or invalid param: {}", key))
}

// ---------------------------------------------------------------------------
// Command dispatch
// ---------------------------------------------------------------------------

fn dispatch(engine: &mut Option<Engine>, req: &Request) -> Response {
    match req.cmd.as_str() {
        "open" => cmd_open(engine, &req.params),
        "close" | "shutdown" => cmd_close(engine),
        "create_collection" => with_engine(engine, |eng| cmd_create_collection(eng, &req.params)),
        "drop_collection" => with_engine(engine, |eng| cmd_drop_collection(eng, &req.params)),
        "list_collections" => with_engine(engine, |eng| cmd_list_collections(eng)),
        "insert" => with_engine(engine, |eng| cmd_insert(eng, &req.params)),
        "find_by_id" => with_engine(engine, |eng| cmd_find_by_id(eng, &req.params)),
        "update" => with_engine(engine, |eng| cmd_update(eng, &req.params)),
        "delete" => with_engine(engine, |eng| cmd_delete(eng, &req.params)),
        "patch" => with_engine(engine, |eng| cmd_patch(eng, &req.params)),
        "upsert" => with_engine(engine, |eng| cmd_upsert(eng, &req.params)),
        "bulk_insert" => with_engine(engine, |eng| cmd_bulk_insert(eng, &req.params)),
        "query" => with_engine(engine, |eng| cmd_query(eng, &req.params)),
        "count" => with_engine(engine, |eng| cmd_count(eng, &req.params)),
        "update_where" => with_engine(engine, |eng| cmd_update_where(eng, &req.params)),
        "delete_where" => with_engine(engine, |eng| cmd_delete_where(eng, &req.params)),
        "create_index" => with_engine(engine, |eng| cmd_create_index(eng, &req.params)),
        "drop_index" => with_engine(engine, |eng| cmd_drop_index(eng, &req.params)),
        "set_schema" => with_engine(engine, |eng| cmd_set_schema(eng, &req.params)),
        "flush" => with_engine(engine, |eng| cmd_flush(eng)),
        "flush_collection" => with_engine(engine, |eng| cmd_flush_collection(eng, &req.params)),
        "configure_buffer" => with_engine(engine, |eng| cmd_configure_buffer(eng, &req.params)),
        "encrypt" => with_engine(engine, |eng| cmd_encrypt(eng, &req.params)),
        "decrypt" => with_engine(engine, |eng| cmd_decrypt(eng, &req.params)),
        "clear_cache" => with_engine(engine, |eng| cmd_clear_cache(eng)),
        _ => Response::err(format!("Unknown command: {}", req.cmd), -1, vec![]),
    }
}

fn with_engine(engine: &mut Option<Engine>, f: impl FnOnce(&Engine) -> Response) -> Response {
    match engine {
        Some(eng) => f(eng),
        None => Response::err("Engine not open".into(), -1, vec![]),
    }
}

fn drain_warnings(eng: &Engine) -> Vec<String> {
    eng.take_warnings()
}

// ---------------------------------------------------------------------------
// Command implementations
// ---------------------------------------------------------------------------

fn cmd_open(engine: &mut Option<Engine>, params: &Value) -> Response {
    let path = match param_str(params, "path") {
        Ok(p) => p,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    let key = match parse_optional_key(param_str_opt(params, "encryption_key")) {
        Ok(k) => k,
        Err(e) => return Response::err(e.to_string(), e.code(), vec![]),
    };

    match Engine::open(path, key.as_ref()) {
        Ok(eng) => {
            let warnings = eng.take_warnings();
            *engine = Some(eng);
            Response::ok_null(warnings)
        }
        Err(e) => Response::err(e.to_string(), e.code(), vec![]),
    }
}

fn cmd_close(engine: &mut Option<Engine>) -> Response {
    // Drop the engine (flush + cleanup happens in Drop)
    *engine = None;
    Response::ok_null(vec![])
}

fn cmd_create_collection(eng: &Engine, params: &Value) -> Response {
    let name = match param_str(params, "name") {
        Ok(n) => n,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.create_collection(name) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_drop_collection(eng: &Engine, params: &Value) -> Response {
    let name = match param_str(params, "name") {
        Ok(n) => n,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.drop_collection(name) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_list_collections(eng: &Engine) -> Response {
    match eng.list_collections() {
        Ok(names) => {
            let data = serde_json::to_value(&names).unwrap_or(Value::Array(vec![]));
            Response::ok(data, drain_warnings(eng))
        }
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_insert(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let document = match param_str(params, "document") {
        Ok(d) => d,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.insert(collection, document) {
        Ok(doc) => Response::ok(doc, drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_find_by_id(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let id = match param_str(params, "id") {
        Ok(i) => i,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.find_by_id(collection, id) {
        Ok(doc) => Response::ok(doc, drain_warnings(eng)),
        Err(e) => {
            // Not found is not an error in the protocol — return null data
            let code = e.code();
            if code == 1300 {
                // Document not found
                Response::ok(Value::Null, drain_warnings(eng))
            } else {
                Response::err(e.to_string(), code, drain_warnings(eng))
            }
        }
    }
}

fn cmd_update(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let id = match param_str(params, "id") {
        Ok(i) => i,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let document = match param_str(params, "document") {
        Ok(d) => d,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.update(collection, id, document) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_patch(eng: &Engine, params: &Value) -> Response {
    let (collection, id, patch) = match (
        param_str(params, "collection"),
        param_str(params, "id"),
        param_str(params, "document"),
    ) {
        (Ok(c), Ok(i), Ok(d)) => (c, i, d),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return Response::err(e, -1, vec![]),
    };
    let only_empty = params
        .get("only_empty")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    document_response(eng, eng.patch(collection, id, patch, only_empty))
}

fn cmd_upsert(eng: &Engine, params: &Value) -> Response {
    let (collection, criteria, doc) = match (
        param_str(params, "collection"),
        param_str(params, "match"),
        param_str(params, "document"),
    ) {
        (Ok(c), Ok(m), Ok(d)) => (c, m, d),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return Response::err(e, -1, vec![]),
    };

    document_response(eng, eng.upsert(collection, criteria, doc))
}

fn document_response(eng: &Engine, result: DbResult<Value>) -> Response {
    match result {
        Ok(doc) => Response::ok(doc, drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_delete(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let id = match param_str(params, "id") {
        Ok(i) => i,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.delete(collection, id) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_bulk_insert(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let documents = match param_str(params, "documents") {
        Ok(d) => d,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.bulk_insert(collection, documents) {
        Ok(docs) => {
            let data = serde_json::to_value(&docs).unwrap_or(Value::Array(vec![]));
            Response::ok(data, drain_warnings(eng))
        }
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_query(eng: &Engine, params: &Value) -> Response {
    let spec = match param_str(params, "spec") {
        Ok(s) => s,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.query(spec) {
        Ok(results) => {
            let data = serde_json::to_value(&results).unwrap_or(Value::Array(vec![]));
            Response::ok(data, drain_warnings(eng))
        }
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_count(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let filter = param_str_opt(params, "filter").unwrap_or("");

    match eng.count(collection, filter) {
        Ok(n) => Response::ok(Value::Number(n.into()), drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_update_where(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let filter = match param_str(params, "filter") {
        Ok(f) => f,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let document = match param_str(params, "document") {
        Ok(d) => d,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.update_where(collection, filter, document) {
        Ok(n) => Response::ok(Value::Number(n.into()), drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_delete_where(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let filter = match param_str(params, "filter") {
        Ok(f) => f,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.delete_where(collection, filter) {
        Ok(n) => Response::ok(Value::Number(n.into()), drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_create_index(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let field = match param_str(params, "field") {
        Ok(f) => f,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let index_type = param_str_opt(params, "index_type").unwrap_or("hash");

    match eng.create_index(collection, field, index_type) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_drop_index(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let field = match param_str(params, "field") {
        Ok(f) => f,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.drop_index(collection, field) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_set_schema(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let schema = match param_str(params, "schema") {
        Ok(s) => s,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.set_schema(collection, schema) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_flush(eng: &Engine) -> Response {
    match eng.flush() {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_flush_collection(eng: &Engine, params: &Value) -> Response {
    let collection = match param_str(params, "collection") {
        Ok(c) => c,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    match eng.flush_collection(collection) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_configure_buffer(eng: &Engine, params: &Value) -> Response {
    let max_docs = match param_i64(params, "max_docs") {
        Ok(n) => n,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let flush_interval_secs = match param_i64(params, "flush_interval_secs") {
        Ok(n) => n,
        Err(e) => return Response::err(e, -1, vec![]),
    };

    if max_docs < 1 || flush_interval_secs < 1 {
        return Response::err(
            "max_docs and flush_interval_secs must be >= 1".into(),
            -1,
            vec![],
        );
    }

    eng.configure_buffer(max_docs as usize, flush_interval_secs as u64);
    Response::ok_null(drain_warnings(eng))
}

fn cmd_encrypt(eng: &Engine, params: &Value) -> Response {
    let hex = match param_str(params, "encryption_key") {
        Ok(k) => k,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let key = match parse_hex_key(hex) {
        Some(k) => k,
        None => {
            return Response::err(
                "Encryption key must be a 64-character hex string (32 bytes)".into(),
                -1,
                vec![],
            )
        }
    };

    match eng.encrypt(&key) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_decrypt(eng: &Engine, params: &Value) -> Response {
    let hex = match param_str(params, "encryption_key") {
        Ok(k) => k,
        Err(e) => return Response::err(e, -1, vec![]),
    };
    let key = match parse_hex_key(hex) {
        Some(k) => k,
        None => {
            return Response::err(
                "Encryption key must be a 64-character hex string (32 bytes)".into(),
                -1,
                vec![],
            )
        }
    };

    match eng.decrypt(&key) {
        Ok(()) => Response::ok_null(drain_warnings(eng)),
        Err(e) => Response::err(e.to_string(), e.code(), drain_warnings(eng)),
    }
}

fn cmd_clear_cache(eng: &Engine) -> Response {
    eng.clear_cache();
    Response::ok_null(drain_warnings(eng))
}

// ---------------------------------------------------------------------------
// Main loop
// ---------------------------------------------------------------------------

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut engine: Option<Engine> = None;

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) if l.trim().is_empty() => continue,
            Ok(l) => l,
            Err(_) => break,
        };

        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let resp = Response::err(format!("Invalid JSON: {}", e), -1, vec![]);
                let _ = writeln!(stdout.lock(), "{}", serde_json::to_string(&resp).unwrap());
                let _ = stdout.lock().flush();
                continue;
            }
        };

        let is_shutdown = req.cmd == "shutdown" || req.cmd == "close";
        let resp = dispatch(&mut engine, &req);

        let _ = writeln!(stdout.lock(), "{}", serde_json::to_string(&resp).unwrap());
        let _ = stdout.lock().flush();

        if is_shutdown {
            break;
        }
    }

    // Ensure engine is dropped cleanly on stdin EOF
    drop(engine);
}
