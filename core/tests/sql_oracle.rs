//! The SQL layer against SQLite: the same data and the same statements must
//! give the same rows. Only the subset both understand the same way is compared;
//! the known differences are pinned at the bottom.

use anvildb::engine::Engine;
use anvildb::protocol;
use rusqlite::types::{Value as SqliteValue, ValueRef};
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Map, Value};

/// Flat documents with unique ids, so that both sides can hold them.
/// A `null` city is a field the AnvilDB document does not have.
type User = (&'static str, &'static str, i64, &'static str, f64, Option<&'static str>);

const USERS: &[User] = &[
    ("u01", "Ana", 30, "admin", 8.5, Some("Madrid")),
    ("u02", "Anabel", 25, "user", 6.25, Some("Lima")),
    ("u03", "Beto", 41, "user", 7.0, None),
    ("u04", "Carla", 30, "editor", 9.5, Some("Quito")),
    ("u05", "Dani", 19, "user", 5.5, Some("Madrid")),
    ("u06", "Elena", 52, "admin", 9.0, None),
    ("u07", "Fran", 30, "editor", 4.75, Some("Lima")),
    ("u08", "Gema", 37, "user", 6.5, Some("Madrid")),
    ("u09", "Hugo", 25, "user", 7.25, Some("Quito")),
    ("u10", "Irene", 44, "editor", 8.0, None),
];

const ORDERS: &[(&str, &str, i64, &str)] = &[
    ("o01", "u01", 10, "paid"),
    ("o02", "u01", 30, "open"),
    ("o03", "u02", 5, "paid"),
    ("o04", "u04", 50, "paid"),
    ("o05", "u04", 20, "open"),
    ("o06", "u04", 20, "paid"),
    ("o07", "u09", 15, "open"),
    ("o08", "zzz", 99, "paid"),
];

struct Fixture {
    path: String,
    anvil: Engine,
    sqlite: Connection,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .join(format!("anvildb_oracle_{}_{}", name, std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let anvil = protocol::open(&path, None).unwrap();
        anvil.create_collection("users").unwrap();
        anvil.create_collection("orders").unwrap();

        let users: Vec<Value> = USERS
            .iter()
            .map(|&(id, name, age, role, score, city)| {
                let mut user = json!({"id": id, "name": name, "age": age, "role": role, "score": score});
                if let Some(city) = city {
                    user["city"] = city.into();
                }
                user
            })
            .collect();
        let orders: Vec<Value> = ORDERS
            .iter()
            .map(|&(id, user, total, status)| json!({"id": id, "user": user, "total": total, "status": status}))
            .collect();
        anvil.bulk_insert("users", &Value::Array(users).to_string()).unwrap();
        anvil.bulk_insert("orders", &Value::Array(orders).to_string()).unwrap();

        let sqlite = Connection::open_in_memory().unwrap();
        sqlite
            .execute_batch(
                "CREATE TABLE users (id TEXT PRIMARY KEY, name TEXT, age INTEGER, role TEXT, score REAL, city TEXT);
                 CREATE TABLE orders (id TEXT PRIMARY KEY, user TEXT, total INTEGER, status TEXT);",
            )
            .unwrap();
        for &(id, name, age, role, score, city) in USERS {
            sqlite
                .execute("INSERT INTO users VALUES (?, ?, ?, ?, ?, ?)", rusqlite::params![id, name, age, role, score, city])
                .unwrap();
        }
        for &(id, user, total, status) in ORDERS {
            sqlite
                .execute("INSERT INTO orders VALUES (?, ?, ?, ?)", rusqlite::params![id, user, total, status])
                .unwrap();
        }
        Fixture { path, anvil, sqlite }
    }

    /// The `data` of the response to a SQL statement, or the error text.
    fn anvil(&self, sql: &str, params: &[Value]) -> Result<Value, String> {
        let request = json!({"cmd": "sql", "params": {"query": sql, "params": params}});
        let response: Value = serde_json::from_str(&protocol::handle(&self.anvil, &request.to_string())).unwrap();
        if response["ok"] == true {
            Ok(response["data"].clone())
        } else {
            Err(response["error"].to_string())
        }
    }

    fn sqlite_rows(&self, sql: &str, params: &[Value]) -> Vec<Value> {
        let mut statement = self.sqlite.prepare(sql).unwrap();
        let names: Vec<String> = statement.column_names().map(String::from).collect();
        let bound: Vec<SqliteValue> = params.iter().map(to_sqlite).collect();
        let mut rows = statement.query(params_from_iter(bound)).unwrap();

        let mut result = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let mut object = Map::new();
            for (index, name) in names.iter().enumerate() {
                let value = match row.get_ref(index).unwrap() {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(integer) => integer.into(),
                    ValueRef::Real(real) => real.into(),
                    ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned().into(),
                    ValueRef::Blob(_) => panic!("blob in the fixture"),
                };
                object.insert(name.clone(), value);
            }
            result.push(Value::Object(object));
        }
        result
    }

    /// Both sides must answer a SELECT with the same rows.
    fn assert_same_rows(&self, sql: &str, params: &[Value]) {
        let ours = match self.anvil(sql, params) {
            Ok(Value::Array(rows)) => rows,
            other => panic!("{sql}: {other:?}"),
        };
        let theirs = self.sqlite_rows(sql, params);
        let (mut ours, mut theirs) = (normalize(ours), normalize(theirs));
        if !sql.contains("ORDER BY") {
            ours.sort_by_key(Value::to_string);
            theirs.sort_by_key(Value::to_string);
        }
        assert_eq!(ours, theirs, "{sql} {params:?}");
    }

    /// Both sides must hold the same users.
    fn assert_same_users(&self) {
        self.assert_same_rows("SELECT id, name, age, role, score, city FROM users ORDER BY id", &[]);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn to_sqlite(value: &Value) -> SqliteValue {
    match value {
        Value::Null => SqliteValue::Null,
        Value::Bool(boolean) => SqliteValue::Integer(*boolean as i64),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => SqliteValue::Integer(integer),
            None => SqliteValue::Real(number.as_f64().unwrap()),
        },
        Value::String(text) => SqliteValue::Text(text.clone()),
        other => panic!("not a SQLite value: {other}"),
    }
}

/// SQLite has no integer/float distinction in comparisons and no missing fields:
/// numbers are compared as floats and `null` entries are left out.
fn normalize(rows: Vec<Value>) -> Vec<Value> {
    rows.into_iter()
        .map(|row| {
            let fields = row.as_object().unwrap();
            let kept: Map<String, Value> = fields
                .iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key.clone(), value.as_f64().map_or_else(|| value.clone(), Value::from)))
                .collect();
            Value::Object(kept)
        })
        .collect()
}

#[test]
fn selects_give_the_same_rows_as_sqlite() {
    let fixture = Fixture::new("selects");
    let queries: &[(&str, Vec<Value>)] = &[
        ("SELECT * FROM users", vec![]),
        ("SELECT id, name FROM users WHERE age > 29 ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE age BETWEEN 25 AND 37 ORDER BY age, id", vec![]),
        ("SELECT name FROM users WHERE age NOT BETWEEN 25 AND 37", vec![]),
        ("SELECT name FROM users WHERE role IN ('admin', 'editor') ORDER BY name", vec![]),
        ("SELECT name FROM users WHERE role NOT IN ('admin', 'editor') ORDER BY name", vec![]),
        ("SELECT name FROM users WHERE role = 'user' AND (age < 26 OR score >= 7) ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE NOT (role = 'user' OR age > 40) ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE age <> 30 AND age >= 25 AND age <= 44 ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE 40 < age ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE name LIKE 'Ana%' ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE name LIKE '%a' ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE name LIKE '%re%' ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE name LIKE 'Beto'", vec![]),
        ("SELECT name FROM users WHERE name NOT LIKE '%a' ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE city IS NULL ORDER BY id", vec![]),
        ("SELECT name FROM users WHERE city IS NOT NULL AND role = 'user' ORDER BY id", vec![]),
        ("SELECT name, city FROM users WHERE city = 'Madrid' ORDER BY id", vec![]),
        ("SELECT name AS who, age AS years FROM users ORDER BY years DESC, who", vec![]),
        ("SELECT name AS who FROM users ORDER BY who DESC LIMIT 3", vec![]),
        ("SELECT id FROM users ORDER BY age DESC, id LIMIT 4 OFFSET 2", vec![]),
        ("SELECT id FROM users ORDER BY id LIMIT 3, 2", vec![]),
        ("SELECT id FROM users WHERE name = ? OR age > ? ORDER BY id", vec![json!("Ana"), json!(50)]),
        ("SELECT id FROM users WHERE age BETWEEN ? AND ? ORDER BY id LIMIT ? OFFSET ?", vec![json!(20), json!(40), json!(3), json!(1)]),
        ("SELECT id FROM users WHERE score > 7.1 ORDER BY id", vec![]),
        ("SELECT id FROM users WHERE age > -5 AND age < +100 ORDER BY id", vec![]),
        ("SELECT COUNT(*) AS n FROM users", vec![]),
        ("SELECT COUNT(*) AS n, MIN(age) AS lo, MAX(age) AS hi, SUM(age) AS s, AVG(score) AS mean FROM users", vec![]),
        ("SELECT COUNT(*) AS n, AVG(age) AS mean FROM users WHERE role = 'editor'", vec![]),
        ("SELECT role, COUNT(*) AS n FROM users GROUP BY role", vec![]),
        ("SELECT role, COUNT(*) AS n, SUM(age) AS s, AVG(score) AS mean, MIN(age) AS lo, MAX(score) AS hi FROM users GROUP BY role ORDER BY role", vec![]),
        ("SELECT role, COUNT(*) AS n FROM users WHERE age > 20 GROUP BY role ORDER BY n DESC, role", vec![]),
        ("SELECT role, age, COUNT(*) AS n FROM users GROUP BY role, age ORDER BY role, age", vec![]),
        ("SELECT role, COUNT(*) AS n FROM users GROUP BY role ORDER BY role LIMIT 2 OFFSET 1", vec![]),
        ("SELECT role FROM users GROUP BY role ORDER BY role", vec![]),
        ("SELECT DISTINCT role FROM users ORDER BY role", vec![]),
        ("SELECT DISTINCT role, age FROM users ORDER BY role, age", vec![]),
        ("SELECT DISTINCT role FROM users WHERE age > 25 ORDER BY role LIMIT 2", vec![]),
        ("SELECT DISTINCT role FROM users ORDER BY role LIMIT 2 OFFSET 1", vec![]),
        ("SELECT DISTINCT city FROM users", vec![]),
        ("SELECT DISTINCT u.role FROM users u JOIN orders o ON o.user = u.id ORDER BY u.role", vec![]),
        ("SELECT u.name, o.total FROM users u JOIN orders o ON o.user = u.id ORDER BY o.id", vec![]),
        ("SELECT u.name, o.total FROM users u INNER JOIN orders o ON u.id = o.user WHERE o.total > 15 ORDER BY o.id", vec![]),
        ("SELECT u.name, o.total FROM users u LEFT JOIN orders o ON o.user = u.id ORDER BY u.id, o.id", vec![]),
        ("SELECT u.name FROM users u LEFT JOIN orders o ON o.user = u.id WHERE o.total IS NULL ORDER BY u.id", vec![]),
        ("SELECT u.name, o.status FROM users u JOIN orders o ON o.user = u.id WHERE o.status = 'paid' AND u.role = 'editor' ORDER BY o.id", vec![]),
        ("SELECT u.name, SUM(o.total) AS spent, COUNT(*) AS n FROM users u JOIN orders o ON o.user = u.id GROUP BY u.name ORDER BY spent DESC, u.name", vec![]),
        ("SELECT COUNT(*) AS n, SUM(o.total) AS spent FROM users u JOIN orders o ON o.user = u.id", vec![]),
        ("SELECT users.name, orders.total FROM users JOIN orders ON orders.user = users.id ORDER BY orders.id", vec![]),
    ];

    for (sql, params) in queries {
        fixture.assert_same_rows(sql, params);
    }
}

#[test]
fn writes_leave_the_same_data_as_sqlite() {
    let fixture = Fixture::new("writes");
    let statements: &[(&str, Vec<Value>)] = &[
        ("INSERT INTO users (id, name, age, role, score) VALUES ('u11', 'Jose', 33, 'user', 5.0)", vec![]),
        ("INSERT INTO users (id, name, age, role, score) VALUES (?, ?, ?, ?, ?), ('u12', 'Kim', 28, 'editor', 6.0)", vec![json!("u13"), json!("Leo"), json!(61), json!("admin"), json!(7.5)]),
        ("UPDATE users SET role = 'vip', score = 10.0 WHERE age > 50 OR name LIKE 'Ana%'", vec![]),
        ("UPDATE users SET city = ? WHERE id = ?", vec![json!("Oslo"), json!("u03")]),
        ("UPDATE users SET age = 99 WHERE role = 'nobody'", vec![]),
        ("DELETE FROM users WHERE role = 'vip' AND age < 60", vec![]),
        ("DELETE FROM users WHERE id IN ('u11', 'u12')", vec![]),
        ("DELETE FROM users WHERE age > ?", vec![json!(1000)]),
    ];

    for (sql, params) in statements {
        let affected = fixture.anvil(sql, params).unwrap()["affected"].as_u64().unwrap();
        let expected = fixture
            .sqlite
            .execute(sql, params_from_iter(params.iter().map(to_sqlite)))
            .unwrap() as u64;
        assert_eq!(affected, expected, "{sql}");
        fixture.assert_same_users();
    }
}

// -- Known differences from SQLite, kept on purpose --

fn names(rows: &Value) -> Vec<&str> {
    let mut names: Vec<&str> = rows.as_array().unwrap().iter().map(|row| row["name"].as_str().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn conditions_are_two_valued_where_sql_has_three() {
    let fixture = Fixture::new("two_valued");
    let sql = "SELECT name FROM users WHERE city != 'Madrid' ORDER BY name";

    // SQL leaves out the users without a city: `NULL != 'Madrid'` is unknown
    let sqlite: Vec<String> = fixture.sqlite_rows(sql, &[]).iter().map(|row| row["name"].as_str().unwrap().to_string()).collect();
    assert!(!sqlite.contains(&"Beto".to_string()));
    // AnvilDB keeps them: a missing field is a value that differs
    let ours = fixture.anvil(sql, &[]).unwrap();
    assert!(names(&ours).contains(&"Beto"));
}

#[test]
fn like_is_case_sensitive() {
    let fixture = Fixture::new("like_case");
    let sql = "SELECT name FROM users WHERE name LIKE 'ana%'";

    assert_eq!(fixture.sqlite_rows(sql, &[]).len(), 2);
    assert!(fixture.anvil(sql, &[]).unwrap().as_array().unwrap().is_empty());
}

#[test]
fn aggregates_over_no_rows_are_zero_not_null() {
    let fixture = Fixture::new("empty_aggregate");
    let sql = "SELECT COUNT(*) AS n, SUM(age) AS s FROM users WHERE age > 1000";

    assert_eq!(fixture.sqlite_rows(sql, &[])[0]["s"], Value::Null);
    assert_eq!(fixture.anvil(sql, &[]).unwrap()[0], json!({"n": 0, "s": 0.0}));
}

#[test]
fn grouped_columns_of_a_joined_table_keep_their_prefix() {
    let fixture = Fixture::new("group_prefix");
    let sql = "SELECT o.status, COUNT(*) AS n FROM users u JOIN orders o ON o.user = u.id GROUP BY o.status";

    let ours = fixture.anvil(sql, &[]).unwrap();
    assert!(ours[0].get("o_status").is_some(), "{ours}");
    assert!(fixture.sqlite_rows(sql, &[])[0].get("status").is_some());
}
