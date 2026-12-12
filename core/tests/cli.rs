//! The `anvildb` shell, run as a process against a real database directory.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use anvildb::protocol;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

struct Database {
    path: String,
}

impl Database {
    fn new(name: &str, key: Option<&str>) -> Self {
        let path = std::env::temp_dir()
            .join(format!("anvildb_cli_it_{}_{}", name, std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();

        let engine = protocol::open(&path, key).unwrap();
        engine.create_collection("users").unwrap();
        engine
            .bulk_insert("users", r#"[{"id":"1","name":"Ana","age":30},{"id":"2","name":"Beto","age":25}]"#)
            .unwrap();
        Database { path }
    }

    fn run(&self, args: &[&str], stdin: Option<&str>, key: Option<&str>) -> Output {
        run(&[args, &[&self.path]].concat(), stdin, key)
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn run(args: &[&str], stdin: Option<&str>, key: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_anvildb"));
    command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    match key {
        Some(key) => command.env("ANVILDB_KEY", key),
        None => command.env_remove("ANVILDB_KEY"),
    };
    let mut child = command.spawn().unwrap();
    // A shell that fails at once (no key, bad usage) may close its input before we write.
    match child.stdin.take().unwrap().write_all(stdin.unwrap_or("").as_bytes()) {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => panic!("{error}"),
        _ => {}
    }
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn sql_given_as_an_argument_runs_and_exits() {
    let db = Database::new("argument", None);

    let output = run(&["--mode", "ndjson", &db.path, "SELECT name FROM users WHERE age > 26"], None, None);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "{\"name\":\"Ana\"}\n");
}

#[test]
fn output_is_json_when_it_is_not_a_terminal() {
    let db = Database::new("json_default", None);

    let output = run(&[&db.path, "SELECT name FROM users ORDER BY name"], None, None);

    assert_eq!(stdout(&output), "[{\"name\":\"Ana\"},{\"name\":\"Beto\"}]\n");
}

#[test]
fn a_script_on_standard_input_runs_statement_by_statement() {
    let db = Database::new("stdin", None);
    let script = ".mode csv\nUPDATE users SET age = 31 WHERE id = '1';\nSELECT id, age\nFROM users ORDER BY id;\n.collections\n";

    let output = run(&[&db.path], Some(script), None);

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "affected\n1\nage,id\n31,1\n25,2\ncollection,documents\nusers,2\n");
}

#[test]
fn an_error_stops_the_script_and_fails_the_process() {
    let db = Database::new("error", None);
    let script = "SELECT name FROM users LIMIT 1;\nSELECT UPPER(name) FROM users;\nSELECT age FROM users;\n";

    let output = run(&["--mode", "ndjson", &db.path], Some(script), None);

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "{\"name\":\"Ana\"}\n");
    assert!(stderr(&output).contains("Error: Invalid query: Unsupported SQL: the function `upper` (code 1500)"), "{}", stderr(&output));
}

#[test]
fn usage_mistakes_exit_with_2() {
    for args in [&[][..], &["--mode", "xml", "dir"], &["--nope", "dir"]] {
        let output = run(args, None, None);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stderr(&output).contains("anvildb --help"), "{args:?}: {}", stderr(&output));
    }
}

#[test]
fn help_and_version_are_printed() {
    assert!(stdout(&run(&["--help"], None, None)).contains("Usage: anvildb"));
    assert_eq!(stdout(&run(&["--version"], None, None)), format!("anvildb {}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn a_missing_directory_is_not_created_by_mistake() {
    let path = std::env::temp_dir().join(format!("anvildb_cli_it_missing_{}", std::process::id()));
    let path = path.to_string_lossy().into_owned();
    let _ = std::fs::remove_dir_all(&path);

    let output = run(&[&path, ".collections"], None, None);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("--create"), "{}", stderr(&output));
    assert!(!std::path::Path::new(&path).exists());

    let output = run(&["--create", "--mode", "ndjson", &path, ".collections"], None, None);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(std::path::Path::new(&path).is_dir());
    let _ = std::fs::remove_dir_all(&path);
}

#[test]
fn an_encrypted_database_needs_its_key_from_the_environment() {
    let db = Database::new("encrypted", Some(KEY));

    let without = db.run(&[], Some("SELECT name FROM users;"), None);
    assert_eq!(without.status.code(), Some(1));
    assert!(stderr(&without).contains("Error:"), "{}", stderr(&without));

    let wrong = db.run(&[], Some("SELECT name FROM users;"), Some(&"ff".repeat(32)));
    assert_eq!(wrong.status.code(), Some(1));

    let with = db.run(&["--mode", "ndjson"], Some("SELECT name FROM users ORDER BY name;"), Some(KEY));
    assert!(with.status.success(), "{}", stderr(&with));
    assert_eq!(stdout(&with), "{\"name\":\"Ana\"}\n{\"name\":\"Beto\"}\n");
}

#[test]
fn schema_and_export_work_from_the_command_line() {
    let db = Database::new("schema", None);

    let output = run(&["--mode", "csv", &db.path, ".export users"], None, None);

    assert_eq!(stdout(&output), "age,id,name\n30,1,Ana\n25,2,Beto\n");
    let output = run(&[&db.path, ".schema users"], None, None);
    assert!(stdout(&output).contains("\"documents\": 2"), "{}", stdout(&output));
}
