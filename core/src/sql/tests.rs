use serde_json::{json, Value};

use super::*;
use crate::protocol;
use crate::test_support::TempDir;

fn query_spec(sql: &str, params: &[Value]) -> Value {
    match plan(sql, params).unwrap() {
        Plan::Query(spec) => spec,
        other => panic!("not a query: {other:?}"),
    }
}

fn rejected(sql: &str) -> String {
    plan(sql, &[]).expect_err(sql).to_string()
}

fn engine(dir: &TempDir) -> Engine {
    let engine = protocol::open(dir.path(), None).unwrap();
    engine.create_collection("users").unwrap();
    engine.create_collection("orders").unwrap();
    engine
        .bulk_insert(
            "users",
            r#"[
                {"id":"u1","name":"Ana","age":30,"role":"admin","address":{"city":"Madrid"}},
                {"id":"u2","name":"Beto","age":25,"role":"user","address":{"city":"Lima"}},
                {"id":"u3","name":"Carla","age":41,"role":"user"}
            ]"#,
        )
        .unwrap();
    engine
        .bulk_insert(
            "orders",
            r#"[
                {"id":"o1","user":"u1","total":10},
                {"id":"o2","user":"u1","total":30},
                {"id":"o3","user":"u2","total":5}
            ]"#,
        )
        .unwrap();
    engine
}

fn rows(engine: &Engine, sql: &str, params: &[Value]) -> Vec<Value> {
    match execute(engine, sql, params).unwrap() {
        Value::Array(rows) => rows,
        other => panic!("not rows: {other}"),
    }
}

// -- Translation --

#[test]
fn a_select_becomes_a_query_spec() {
    let spec = query_spec(
        "SELECT name, age AS years FROM users WHERE age > 26 AND role = 'user' OR NOT age <= 40 \
         ORDER BY years DESC, name LIMIT 5 OFFSET 2",
        &[],
    );

    assert_eq!(
        spec,
        json!({
            "collection": "users",
            "select": ["name", {"field": "age", "as": "years"}],
            "filters": [{"or": [
                {"and": [
                    {"field": "age", "op": ">", "value": 26},
                    {"field": "role", "op": "=", "value": "user"},
                ]},
                {"not": {"field": "age", "op": "<=", "value": 40}},
            ]}],
            "order_by": [{"field": "age", "dir": "desc"}, {"field": "name", "dir": "asc"}],
            "limit": 5,
            "offset": 2,
        })
    );
}

#[test]
fn distinct_is_passed_to_the_engine() {
    let spec = query_spec("SELECT DISTINCT role FROM users ORDER BY role LIMIT 2", &[]);

    assert_eq!(spec["distinct"], true);
    assert_eq!(spec["select"], json!(["role"]));
    assert_eq!(spec["limit"], 2);
    assert!(query_spec("SELECT ALL role FROM users", &[]).get("distinct").is_none());
    assert_eq!(query_spec("SELECT DISTINCT * FROM users", &[])["distinct"], true);
}

#[test]
fn distinct_removes_repeated_rows_before_paging() {
    let dir = TempDir::new();
    let engine = engine(&dir);

    let roles = execute(&engine, "SELECT DISTINCT role FROM users ORDER BY role", &[]).unwrap();
    assert_eq!(roles, json!([{"role": "admin"}, {"role": "user"}]));

    let second = execute(&engine, "SELECT DISTINCT role FROM users ORDER BY role LIMIT 1 OFFSET 1", &[]).unwrap();
    assert_eq!(second, json!([{"role": "user"}]));
}

#[test]
fn select_star_returns_whole_documents() {
    assert_eq!(query_spec("SELECT * FROM users", &[]), json!({"collection": "users"}));
}

#[test]
fn conditions_translate_one_to_one() {
    let filters = |where_clause: &str| {
        query_spec(&format!("SELECT * FROM users WHERE {where_clause}"), &[])["filters"][0].clone()
    };

    assert_eq!(filters("age BETWEEN 20 AND 30"), json!({"field": "age", "op": "between", "value": [20, 30]}));
    assert_eq!(filters("age NOT BETWEEN 20 AND 30")["not"]["op"], "between");
    assert_eq!(filters("role IN ('a', 'b')"), json!({"field": "role", "op": "in", "value": ["a", "b"]}));
    assert_eq!(filters("role NOT IN ('a')")["op"], "not_in");
    assert_eq!(filters("role IS NULL"), json!({"field": "role", "op": "=", "value": null}));
    assert_eq!(filters("role IS NOT NULL"), json!({"field": "role", "op": "!=", "value": null}));
    assert_eq!(filters("name LIKE 'A%'"), json!({"field": "name", "op": "starts_with", "value": "A"}));
    assert_eq!(filters("name LIKE '%a'")["op"], "ends_with");
    assert_eq!(filters("name LIKE '%n%'")["op"], "contains");
    assert_eq!(filters("name LIKE 'Ana'")["op"], "=");
    assert_eq!(filters("name NOT LIKE 'A%'")["not"]["op"], "starts_with");
    assert_eq!(filters("26 < age"), json!({"field": "age", "op": ">", "value": 26}));
    assert_eq!(filters("age <> -3"), json!({"field": "age", "op": "!=", "value": -3}));
    assert_eq!(filters("age >= 1.5")["value"], 1.5);
    assert_eq!(filters("active = TRUE")["value"], true);
    assert_eq!(filters("address.city = 'Lima'")["field"], "address.city");
    assert_eq!(filters("u.age = 1")["field"], "u.age");
}

#[test]
fn qualified_columns_drop_the_table_name() {
    let spec = query_spec("SELECT u.name, u.address.city FROM users u WHERE u.age > 1", &[]);

    assert_eq!(spec["select"], json!(["name", "address.city"]));
    assert_eq!(spec["filters"][0]["field"], "age");
}

#[test]
fn joins_prefix_the_columns_of_the_joined_table() {
    let spec = query_spec(
        "SELECT u.name, o.total FROM users u LEFT JOIN orders o ON o.user = u.id WHERE o.total > 5",
        &[],
    );

    assert_eq!(
        spec,
        json!({
            "collection": "users",
            "joins": [{"collection": "orders", "join_type": "left", "left_field": "id", "right_field": "user", "prefix": "o_"}],
            "select": ["name", {"field": "o_total", "as": "total"}],
            "filters": [{"field": "o_total", "op": ">", "value": 5}],
        })
    );
}

#[test]
fn aggregates_and_groups() {
    let total = query_spec("SELECT COUNT(*) AS n, AVG(age), max(age) AS oldest FROM users", &[]);
    assert_eq!(
        total["aggregate"],
        json!([
            {"function": "count", "alias": "n"},
            {"function": "avg", "field": "age"},
            {"function": "max", "field": "age", "alias": "oldest"},
        ])
    );

    let grouped = query_spec(
        "SELECT role, COUNT(*) AS n FROM users GROUP BY role ORDER BY n DESC",
        &[],
    );
    assert_eq!(
        grouped["group_by"],
        json!({"fields": ["role"], "aggregations": [{"function": "count", "alias": "n"}]})
    );
    assert_eq!(grouped["order_by"], json!([{"field": "n", "dir": "desc"}]));
    assert!(grouped.get("select").is_none());
}

#[test]
fn order_by_can_use_an_alias_of_a_plain_column() {
    let spec = query_spec("SELECT name AS who FROM users ORDER BY who", &[]);

    assert_eq!(spec["order_by"], json!([{"field": "name", "dir": "asc"}]));
}

#[test]
fn writes_become_plans() {
    assert_eq!(
        plan("INSERT INTO users (id, name) VALUES ('a', 'X'), ('b', NULL)", &[]).unwrap(),
        Plan::Insert {
            collection: "users".into(),
            documents: vec![json!({"id": "a", "name": "X"}), json!({"id": "b", "name": null})],
        }
    );
    assert_eq!(
        plan("UPDATE users SET role = 'x', age = 3 WHERE id = 'u1'", &[]).unwrap(),
        Plan::Update {
            collection: "users".into(),
            filter: json!({"field": "id", "op": "=", "value": "u1"}),
            document: json!({"role": "x", "age": 3}),
        }
    );
    assert_eq!(
        plan("DELETE FROM users WHERE age > 40;", &[]).unwrap(),
        Plan::Delete {
            collection: "users".into(),
            filter: json!({"field": "age", "op": ">", "value": 40}),
        }
    );
}

// -- Parameters --

#[test]
fn placeholders_take_their_parameters_in_text_order() {
    let spec = query_spec(
        "SELECT * FROM users WHERE name = ? AND age BETWEEN ? AND ? OFFSET ? LIMIT ?",
        &[json!("Ana"), json!(1), json!(2), json!(3), json!(4)],
    );

    assert_eq!(spec["filters"][0]["and"][0]["value"], "Ana");
    assert_eq!(spec["filters"][0]["and"][1]["value"], json!([1, 2]));
    assert_eq!((spec["offset"].clone(), spec["limit"].clone()), (json!(3), json!(4)));
}

#[test]
fn parameters_may_be_any_json_in_writes() {
    let plan = plan(
        "UPDATE users SET tags = ?, extra = ? WHERE id = ?",
        &[json!(["a", "b"]), json!({"k": 1}), json!("u1")],
    )
    .unwrap();

    let Plan::Update { document, .. } = plan else { panic!("not an update") };
    assert_eq!(document, json!({"tags": ["a", "b"], "extra": {"k": 1}}));
}

#[test]
fn the_number_of_parameters_must_match() {
    assert!(plan("SELECT * FROM users WHERE name = ?", &[]).is_err());
    assert!(plan("SELECT * FROM users WHERE name = 'x'", &[json!(1)]).is_err());
    assert!(rejected("SELECT * FROM users WHERE name = $1").contains("use `?`"));
    // A question mark inside text is not a placeholder
    assert!(plan("SELECT * FROM users WHERE name = '?'", &[]).is_ok());
}

#[test]
fn a_null_parameter_cannot_be_compared() {
    let error = plan("SELECT * FROM users WHERE name = ?", &[Value::Null]).unwrap_err().to_string();

    assert!(error.contains("IS NULL"), "{error}");
}

// -- What is refused --

#[test]
fn unsupported_statements_and_clauses_are_refused() {
    for (sql, reason) in [
        ("CREATE TABLE t (a INT)", "statements other than"),
        ("DROP TABLE users", "statements other than"),
        ("SELECT 1; SELECT 2", "more than one statement"),
        ("SELECT DISTINCT ON (role) role FROM users", "DISTINCT ON"),
        ("SELECT DISTINCT COUNT(*) FROM users", "DISTINCT together with"),
        ("SELECT DISTINCT role, COUNT(*) FROM users GROUP BY role", "DISTINCT together with"),
        ("SELECT role FROM users GROUP BY role HAVING COUNT(*) > 1", "HAVING"),
        ("SELECT * FROM users UNION SELECT * FROM users", "set operations"),
        ("WITH a AS (SELECT 1) SELECT * FROM users", "WITH"),
        ("SELECT * FROM (SELECT * FROM users) s", "must name a table"),
        ("SELECT * FROM users, orders", "exactly one table"),
        ("SELECT * FROM users WHERE id IN (SELECT id FROM users)", "the condition"),
        ("SELECT * FROM users WHERE EXISTS (SELECT 1)", "the condition"),
        ("SELECT age + 1 FROM users", "only columns and aggregates"),
        ("SELECT upper(name) FROM users", "the function"),
        ("SELECT * FROM users WHERE age + 1 > 3", "expected a column or a value"),
        ("SELECT * FROM users WHERE name = other", "comparing two columns"),
        ("SELECT * FROM users WHERE 1 = 1", "comparing two values"),
        ("SELECT * FROM users WHERE name = NULL", "IS NULL"),
        ("SELECT * FROM users WHERE name ILIKE 'a%'", "the condition"),
        ("SELECT * FROM users WHERE name LIKE 'a_c'", "only `%`"),
        ("SELECT * FROM users WHERE name LIKE 'a%b'", "only `%`"),
        ("SELECT * FROM users WHERE name LIKE 'a!%' ESCAPE '!'", "the condition"),
        ("SELECT * FROM users WHERE role IN ('a', NULL)", "NULL in an IN list"),
        ("SELECT * FROM users ORDER BY 1", "use a column"),
        ("SELECT * FROM users ORDER BY age + 1", "use a column"),
        ("SELECT * FROM users ORDER BY age NULLS FIRST", "NULLS"),
        ("SELECT * FROM users LIMIT -1", "non-negative"),
        ("SELECT * FROM users LIMIT 1 BY name", "LIMIT ... BY"),
        ("SELECT role, name FROM users GROUP BY role", "must appear in GROUP BY"),
        ("SELECT COUNT(*), name FROM users", "must appear in GROUP BY"),
        ("SELECT COUNT(*) FROM users GROUP BY role", "without selecting"),
        ("SELECT role AS r, COUNT(*) FROM users GROUP BY role", "alias on a grouped column"),
        ("SELECT *, COUNT(*) FROM users", "together with GROUP BY"),
        ("SELECT COUNT(name) FROM users", "COUNT(*)"),
        ("SELECT SUM(*) FROM users", "sum(*)"),
        ("SELECT COUNT(DISTINCT role) FROM users", "DISTINCT"),
        ("SELECT median(age) FROM users", "the function"),
        ("SELECT name, name FROM users", "two columns named"),
        ("SELECT u.* FROM users u", "table.*"),
        ("SELECT * FROM users u JOIN orders u ON u.id = u.user", "twice"),
        ("SELECT * FROM users RIGHT JOIN orders o ON o.user = users.id", "joins other than"),
        ("SELECT * FROM users CROSS JOIN orders", "joins other than"),
        ("SELECT * FROM users JOIN orders o USING (id)", "ON <column>"),
        ("SELECT * FROM users u JOIN orders o ON o.user = u.id AND o.total > 1", "ON <column>"),
        ("SELECT * FROM users u JOIN orders o ON u.id = u.name", "ON must compare"),
        ("SELECT * FROM a.users", "plain collection name"),
        ("INSERT INTO users VALUES ('a')", "without a column list"),
        ("INSERT INTO users (a, a) VALUES (1, 2)", "twice"),
        ("INSERT INTO users (a, b) VALUES (1)", "different number"),
        ("INSERT INTO users (a) SELECT a FROM users", "only VALUES"),
        ("INSERT INTO users (a) VALUES (1) RETURNING a", "INSERT options"),
        ("INSERT OR REPLACE INTO users (a) VALUES (1)", "INSERT options"),
        ("UPDATE users SET age = 1", "without WHERE"),
        ("UPDATE users SET age = age + 1 WHERE id = 'u1'", "expected a column or a value"),
        ("UPDATE users SET age = 1, age = 2 WHERE id = 'u1'", "twice"),
        ("UPDATE users SET a.b = 1 WHERE id = 'u1'", "plain collection name"),
        ("UPDATE users SET age = 1 WHERE id = 'u1' ORDER BY id", "UPDATE options"),
        ("DELETE FROM users", "without WHERE"),
        ("DELETE FROM users WHERE id = 'u1' RETURNING id", "DELETE options"),
    ] {
        let error = rejected(sql);
        assert!(error.contains(reason), "{sql}: {error}");
    }
}

#[test]
fn syntax_errors_and_empty_statements_are_reported() {
    assert!(rejected("SELEC * FROM users").contains("syntax error"));
    assert!(rejected("SELECT * FROM").contains("syntax error"));
    assert!(rejected("").contains("empty"));
    assert!(rejected(";").contains("empty"));
}

#[test]
fn deeply_nested_input_is_an_error_not_a_crash() {
    let nested = format!("SELECT * FROM users WHERE {}1 = 1{}", "(".repeat(5000), ")".repeat(5000));

    assert!(plan(&nested, &[]).is_err());
}

// -- Against the engine --

#[test]
fn select_runs_against_the_engine() {
    let dir = TempDir::new();
    let engine = engine(&dir);

    let admins = rows(&engine, "SELECT name FROM users WHERE role = ? OR age > ? ORDER BY name DESC", &[json!("admin"), json!(40)]);
    assert_eq!(admins, [json!({"name": "Carla"}), json!({"name": "Ana"})]);

    let cities = rows(&engine, "SELECT name, address.city AS city FROM users WHERE address.city IS NOT NULL ORDER BY age", &[]);
    assert_eq!(cities, [json!({"name": "Beto", "city": "Lima"}), json!({"name": "Ana", "city": "Madrid"})]);

    let joined = rows(
        &engine,
        "SELECT u.name, o.total FROM users u JOIN orders o ON o.user = u.id WHERE o.total >= 10 ORDER BY o.total DESC",
        &[],
    );
    assert_eq!(joined, [json!({"name": "Ana", "total": 30}), json!({"name": "Ana", "total": 10})]);

    let stats = rows(&engine, "SELECT role, COUNT(*) AS n, AVG(age) AS mean FROM users GROUP BY role ORDER BY n DESC", &[]);
    assert_eq!(stats, [json!({"role": "user", "n": 2, "mean": 33.0}), json!({"role": "admin", "n": 1, "mean": 30.0})]);

    let oldest = rows(&engine, "SELECT MAX(age) AS oldest, COUNT(*) AS n FROM users", &[]);
    assert_eq!(oldest, [json!({"oldest": 41, "n": 3})]);
}

#[test]
fn writes_run_against_the_engine() {
    let dir = TempDir::new();
    let engine = engine(&dir);

    let one = execute(&engine, "INSERT INTO users (id, name) VALUES (?, ?)", &[json!("u4"), json!("Dani")]).unwrap();
    assert_eq!(one, json!({"affected": 1, "ids": ["u4"]}));
    let many = execute(&engine, "INSERT INTO users (name, age) VALUES ('E', 1), ('F', 2)", &[]).unwrap();
    assert_eq!(many["affected"], 2);
    assert_eq!(many["ids"].as_array().unwrap().len(), 2);

    let updated = execute(&engine, "UPDATE users SET role = 'vip' WHERE age < ?", &[json!(3)]).unwrap();
    assert_eq!(updated, json!({"affected": 2}));
    assert_eq!(rows(&engine, "SELECT name FROM users WHERE role = 'vip' ORDER BY name", &[]).len(), 2);

    let deleted = execute(&engine, "DELETE FROM users WHERE role = 'vip' OR id = 'u4'", &[]).unwrap();
    assert_eq!(deleted, json!({"affected": 3}));
    assert_eq!(engine.count("users", "").unwrap(), 3);
}

#[test]
fn a_failed_insert_changes_nothing() {
    let dir = TempDir::new();
    let engine = engine(&dir);
    engine.create_index("users", "name", "unique").unwrap();

    let error = execute(&engine, "INSERT INTO users (name) VALUES ('Nueva'), ('Ana')", &[]);

    assert!(error.is_err());
    assert_eq!(engine.count("users", "").unwrap(), 3);
}

#[test]
fn sql_errors_carry_the_query_error_code() {
    let dir = TempDir::new();
    let engine = engine(&dir);

    let response = protocol::handle(&engine, r#"{"cmd":"sql","params":{"query":"SELECT upper(name) FROM users"}}"#);
    let response: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(response["ok"], false);
    assert_eq!(response["error_code"], 1500);

    let response = protocol::handle(&engine, r#"{"cmd":"sql","params":{"query":"SELECT name FROM users WHERE id = ?","params":["u2"]}}"#);
    let response: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(response["data"], json!([{"name": "Beto"}]));
}
