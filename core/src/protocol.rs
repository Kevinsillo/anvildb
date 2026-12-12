//! The JSON protocol: the single way into the engine for every transport (the C
//! API and `anvildb-server`). A new operation only needs a command here.
//!
//! Request: `{"cmd": "...", "params": {...}}`. Response:
//! `{"ok": true, "data": ...}` or `{"ok": false, "error": "...", "error_code": n}`,
//! plus `"warnings": [...]` when there are any.

use std::panic::{self, AssertUnwindSafe};

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use crate::engine::Engine;
use crate::error::{DbError, DbResult};
use crate::sql;

/// Raised only by changes that break existing wrappers.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request<'a> {
    pub cmd: String,
    #[serde(borrow, default)]
    params: Option<&'a RawValue>,
}

impl<'a> Request<'a> {
    pub fn parse(json: &'a str) -> DbResult<Self> {
        serde_json::from_str(json)
            .map_err(|e| DbError::InvalidArgument(format!("Invalid request: {}", e)))
    }

    /// Read the parameters of the command. Unknown ones are rejected, so that a
    /// misspelled option is not silently ignored.
    pub fn params<P: Deserialize<'a>>(&self) -> DbResult<P> {
        let json = self.params.map_or("{}", RawValue::get);
        serde_json::from_str(json).map_err(|e| {
            DbError::InvalidArgument(format!("Invalid params for '{}': {}", self.cmd, e))
        })
    }
}

/// Serialize the outcome of a command.
pub fn response(result: DbResult<Value>, warnings: Vec<String>) -> String {
    let mut body = Map::new();
    body.insert("ok".into(), result.is_ok().into());
    match result {
        Ok(data) => {
            body.insert("data".into(), data);
        }
        Err(e) => {
            body.insert("error".into(), e.to_string().into());
            body.insert("error_code".into(), e.code().into());
        }
    }
    if !warnings.is_empty() {
        body.insert("warnings".into(), warnings.into());
    }
    Value::Object(body).to_string()
}

/// Turn a panic into an error: letting it reach the caller would kill the
/// process that embeds the engine.
pub fn guard<T>(f: impl FnOnce() -> DbResult<T>) -> DbResult<T> {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let reason = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown panic");
        Err(DbError::Internal(reason.to_string()))
    })
}

/// Answer one request against an open database.
pub fn handle(engine: &Engine, request: &str) -> String {
    let result =
        Request::parse(request).and_then(|request| guard(|| execute(engine, &request)));
    response(result, engine.take_warnings())
}

/// Open a database with the optional key given as text.
pub fn open(path: &str, encryption_key: Option<&str>) -> DbResult<Engine> {
    // A malformed key must fail: ignoring it would create an unencrypted database
    let key = encryption_key.map(parse_key).transpose()?;
    guard(|| Engine::open(path, key.as_ref()))
}

fn parse_key(hex: &str) -> DbResult<[u8; 32]> {
    let invalid = || {
        DbError::InvalidArgument("Encryption key must be a 64-character hex string (32 bytes)".into())
    };
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let mut key = [0u8; 32];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| invalid())?;
    }
    Ok(key)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Name {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateCollection {
    name: String,
    #[serde(default)]
    if_not_exists: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigureDurability {
    fsync: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionName {
    collection: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ById {
    collection: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Insert<'a> {
    collection: String,
    #[serde(borrow)]
    document: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BulkInsert<'a> {
    collection: String,
    #[serde(borrow)]
    documents: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update<'a> {
    collection: String,
    id: String,
    #[serde(borrow)]
    document: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch<'a> {
    collection: String,
    id: String,
    #[serde(borrow)]
    document: &'a RawValue,
    #[serde(default)]
    only_empty: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upsert<'a> {
    collection: String,
    #[serde(borrow, rename = "match")]
    criteria: &'a RawValue,
    #[serde(borrow)]
    document: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateWhere<'a> {
    collection: String,
    #[serde(borrow)]
    filter: &'a RawValue,
    #[serde(borrow)]
    document: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteWhere<'a> {
    collection: String,
    #[serde(borrow)]
    filter: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query<'a> {
    #[serde(borrow)]
    spec: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Count<'a> {
    collection: String,
    #[serde(borrow, default)]
    filter: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sql {
    query: String,
    #[serde(default)]
    params: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateIndex {
    collection: String,
    field: String,
    index_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DropIndex {
    collection: String,
    field: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetSchema<'a> {
    collection: String,
    #[serde(borrow)]
    schema: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigureBuffer {
    max_docs: u32,
    flush_interval_secs: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EncryptionKey {
    encryption_key: String,
}

/// Run a command on an open database. Opening and closing belong to each transport.
pub fn execute(engine: &Engine, request: &Request) -> DbResult<Value> {
    let done = |()| Value::Null;

    match request.cmd.as_str() {
        "version" => {
            request.params::<NoParams>()?;
            Ok(json!({ "protocol": PROTOCOL_VERSION }))
        }

        "create_collection" => {
            let p: CreateCollection = request.params()?;
            match engine.create_collection(&p.name) {
                Err(DbError::CollectionAlreadyExists(_)) if p.if_not_exists => Ok(Value::Null),
                result => result.map(done),
            }
        }
        "drop_collection" => {
            let p: Name = request.params()?;
            engine.drop_collection(&p.name).map(done)
        }
        "list_collections" => {
            request.params::<NoParams>()?;
            engine.list_collections().map(Value::from)
        }

        "insert" => {
            let p: Insert = request.params()?;
            engine.insert(&p.collection, p.document.get())
        }
        "bulk_insert" => {
            let p: BulkInsert = request.params()?;
            engine.bulk_insert(&p.collection, p.documents.get()).map(Value::Array)
        }
        // A missing document is an answer (`null`), not an error
        "find_by_id" => {
            let p: ById = request.params()?;
            match engine.find_by_id(&p.collection, &p.id) {
                Err(DbError::DocumentNotFound(_)) => Ok(Value::Null),
                result => result,
            }
        }
        "update" => {
            let p: Update = request.params()?;
            engine.update(&p.collection, &p.id, p.document.get()).map(done)
        }
        "patch" => {
            let p: Patch = request.params()?;
            engine.patch(&p.collection, &p.id, p.document.get(), p.only_empty)
        }
        "upsert" => {
            let p: Upsert = request.params()?;
            engine.upsert(&p.collection, p.criteria.get(), p.document.get())
        }
        "delete" => {
            let p: ById = request.params()?;
            engine.delete(&p.collection, &p.id).map(done)
        }
        "update_where" => {
            let p: UpdateWhere = request.params()?;
            engine
                .update_where(&p.collection, p.filter.get(), p.document.get())
                .map(Value::from)
        }
        "delete_where" => {
            let p: DeleteWhere = request.params()?;
            engine.delete_where(&p.collection, p.filter.get()).map(Value::from)
        }

        "query" => {
            let p: Query = request.params()?;
            engine.query(p.spec.get()).map(Value::Array)
        }
        "describe" => {
            let p: CollectionName = request.params()?;
            engine.describe(&p.collection)
        }
        "count" => {
            let p: Count = request.params()?;
            let filter = p.filter.map_or("", RawValue::get);
            engine.count(&p.collection, filter).map(Value::from)
        }

        "sql" => {
            let p: Sql = request.params()?;
            sql::execute(engine, &p.query, &p.params)
        }

        "create_index" => {
            let p: CreateIndex = request.params()?;
            let index_type = p.index_type.as_deref().unwrap_or("hash");
            engine.create_index(&p.collection, &p.field, index_type).map(done)
        }
        "drop_index" => {
            let p: DropIndex = request.params()?;
            engine.drop_index(&p.collection, &p.field).map(done)
        }
        "set_schema" => {
            let p: SetSchema = request.params()?;
            engine.set_schema(&p.collection, p.schema.get()).map(done)
        }

        "flush" => {
            request.params::<NoParams>()?;
            engine.flush().map(done)
        }
        "flush_collection" => {
            let p: CollectionName = request.params()?;
            engine.flush_collection(&p.collection).map(done)
        }
        "configure_buffer" => {
            let p: ConfigureBuffer = request.params()?;
            if p.max_docs < 1 || p.flush_interval_secs < 1 {
                return Err(DbError::InvalidArgument(
                    "max_docs and flush_interval_secs must be >= 1".into(),
                ));
            }
            engine.configure_buffer(p.max_docs as usize, p.flush_interval_secs.into());
            Ok(Value::Null)
        }
        "configure_durability" => {
            let p: ConfigureDurability = request.params()?;
            engine.configure_durability(p.fsync);
            Ok(Value::Null)
        }
        "clear_cache" => {
            request.params::<NoParams>()?;
            engine.clear_cache();
            Ok(Value::Null)
        }

        "encrypt" => {
            let p: EncryptionKey = request.params()?;
            engine.encrypt(&parse_key(&p.encryption_key)?).map(done)
        }
        "decrypt" => {
            let p: EncryptionKey = request.params()?;
            engine.decrypt(&parse_key(&p.encryption_key)?).map(done)
        }

        unknown => Err(DbError::InvalidArgument(format!("Unknown command: {}", unknown))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn call(engine: &Engine, cmd: &str, params: Value) -> Value {
        let request = json!({ "cmd": cmd, "params": params }).to_string();
        serde_json::from_str(&handle(engine, &request)).unwrap()
    }

    fn data(engine: &Engine, cmd: &str, params: Value) -> Value {
        let response = call(engine, cmd, params);
        assert_eq!(response["ok"], true, "{cmd}: {response}");
        response["data"].clone()
    }

    fn error_code(engine: &Engine, request: &str) -> i64 {
        let response: Value = serde_json::from_str(&handle(engine, request)).unwrap();
        assert_eq!(response["ok"], false, "{request}: {response}");
        response["error_code"].as_i64().unwrap()
    }

    #[test]
    fn every_command_reaches_the_engine() {
        let dir = TempDir::new();
        let db = open(dir.path(), None).unwrap();
        let c = "users";

        assert_eq!(data(&db, "version", json!({}))["protocol"], PROTOCOL_VERSION);
        data(&db, "create_collection", json!({"name": c}));
        data(&db, "create_collection", json!({"name": c, "if_not_exists": true}));
        let again = json!({"cmd": "create_collection", "params": {"name": c}}).to_string();
        assert_eq!(error_code(&db, &again), 1201);
        data(&db, "configure_durability", json!({"fsync": true}));
        assert_eq!(data(&db, "list_collections", json!({})), json!([c]));
        data(&db, "set_schema", json!({"collection": c, "schema": {"name": "string"}}));
        data(&db, "create_index", json!({"collection": c, "field": "name", "index_type": "unique"}));

        data(&db, "insert", json!({"collection": c, "document": {"id": "1", "name": "a"}}));
        data(&db, "bulk_insert", json!({"collection": c, "documents": [{"id": "2", "name": "b"}]}));
        data(&db, "update", json!({"collection": c, "id": "2", "document": {"name": "B"}}));
        let patched = data(
            &db,
            "patch",
            json!({"collection": c, "id": "1", "document": {"name": "x", "age": 3}, "only_empty": true}),
        );
        assert_eq!(patched, json!({"id": "1", "name": "a", "age": 3}));
        data(&db, "upsert", json!({"collection": c, "match": {"name": "c"}, "document": {"id": "3"}}));
        let filter = json!([{"field": "name", "op": "=", "value": "c"}]);
        assert_eq!(
            data(&db, "update_where", json!({"collection": c, "filter": filter, "document": {"age": 9}})),
            1
        );
        assert_eq!(data(&db, "find_by_id", json!({"collection": c, "id": "3"}))["age"], 9);
        assert_eq!(data(&db, "delete_where", json!({"collection": c, "filter": filter})), 1);
        data(&db, "delete", json!({"collection": c, "id": "2"}));
        assert_eq!(data(&db, "find_by_id", json!({"collection": c, "id": "2"})), Value::Null);

        assert_eq!(data(&db, "count", json!({"collection": c})), 1);
        assert_eq!(data(&db, "count", json!({"collection": c, "filter": null})), 1);
        assert_eq!(data(&db, "query", json!({"spec": {"collection": c}}))[0]["id"], "1");

        data(&db, "configure_buffer", json!({"max_docs": 10, "flush_interval_secs": 5}));
        data(&db, "flush_collection", json!({"collection": c}));
        data(&db, "flush", json!({}));
        data(&db, "clear_cache", json!({}));
        data(&db, "drop_index", json!({"collection": c, "field": "name"}));
        data(&db, "encrypt", json!({"encryption_key": "ab".repeat(32)}));
        data(&db, "decrypt", json!({"encryption_key": "ab".repeat(32)}));
        data(&db, "drop_collection", json!({"name": c}));
    }

    #[test]
    fn bad_requests_are_answered_with_an_error() {
        let dir = TempDir::new();
        let db = open(dir.path(), None).unwrap();

        assert_eq!(error_code(&db, "not json"), 1800);
        assert_eq!(error_code(&db, r#"{"cmd":"nope"}"#), 1800);
        assert_eq!(error_code(&db, r#"{"cmd":"insert","params":{"collection":"c"}}"#), 1800);
        // A misspelled option must not be ignored
        assert_eq!(
            error_code(
                &db,
                r#"{"cmd":"patch","params":{"collection":"c","id":"1","document":{},"only_empy":true}}"#
            ),
            1800
        );
        assert_eq!(
            error_code(&db, r#"{"cmd":"find_by_id","params":{"collection":"missing","id":"1"}}"#),
            1200
        );
    }

    #[test]
    fn misspelled_query_keys_do_not_widen_the_result() {
        let dir = TempDir::new();
        let db = open(dir.path(), None).unwrap();
        data(&db, "create_collection", json!({"name": "c"}));

        let request = r#"{"cmd":"query","params":{"spec":{"collection":"c","filterz":[]}}}"#;
        assert_eq!(error_code(&db, request), 1500);
    }

    #[test]
    fn a_panic_becomes_an_error() {
        let result: DbResult<()> = guard(|| panic!("boom {}", 1));
        assert!(matches!(result, Err(DbError::Internal(reason)) if reason == "boom 1"));
    }

    #[test]
    fn unknown_query_values_are_rejected() {
        let dir = TempDir::new();
        let db = open(dir.path(), None).unwrap();
        data(&db, "create_collection", json!({"name": "c"}));

        let join = json!({"collection": "c", "left_field": "a", "right_field": "b", "join_type": "outer"});
        for spec in [
            json!({"filters": [{"field": "a", "op": "=~", "value": 1}]}),
            json!({"filters": [{"field": "a", "op": "in", "value": 1}]}),
            json!({"filters": [{"field": "a", "op": "between", "value": [1]}]}),
            json!({"order_by": {"field": "a", "dir": "down"}}),
            json!({"joins": [join]}),
            json!({"aggregate": [{"function": "total", "field": "a"}]}),
            json!({"aggregate": [{"function": "sum"}]}),
            json!({"filters": [{"or": []}]}),
            json!({"filters": [{"not": {"field": "a", "op": "in", "value": 1}}]}),
            json!({"select": []}),
            json!({"select": ["a"], "aggregate": [{"function": "count"}]}),
        ] {
            let mut spec = spec;
            spec["collection"] = "c".into();
            let request = json!({"cmd": "query", "params": {"spec": spec}}).to_string();
            assert_eq!(error_code(&db, &request), 1500);
        }
        // A typo must not turn a bulk delete into a silent no-op either
        let request = r#"{"cmd":"delete_where","params":{"collection":"c","filter":[{"field":"a","op":"eq","value":1}]}}"#;
        assert_eq!(error_code(&db, request), 1500);
        let request = r#"{"cmd":"delete_where","params":{"collection":"c","filter":{"or":[{"field":"a","op":"eq","value":1}]}}}"#;
        assert_eq!(error_code(&db, request), 1500);
    }

    #[test]
    fn malformed_keys_are_rejected() {
        let dir = TempDir::new();
        for key in ["not-a-key", "", &"é".repeat(32), &"+f".repeat(32)] {
            assert!(matches!(open(dir.path(), Some(key)), Err(DbError::InvalidArgument(_))), "{key}");
        }
    }

    #[test]
    fn warnings_travel_with_the_next_response() {
        let dir = TempDir::new();
        drop(open(dir.path(), None).unwrap());
        let db = open(dir.path(), Some(&"ab".repeat(32))).unwrap();

        assert!(call(&db, "version", json!({}))["warnings"][0].is_string());
        assert!(call(&db, "version", json!({})).get("warnings").is_none());
    }
}
