//! A session: runs SQL and dot commands against an open database. It is a
//! client of the protocol, like any wrapper: everything goes through `handle`.

use serde_json::{json, Value};

use anvildb::engine::Engine;
use anvildb::protocol;

use crate::format::{self, Mode};
use crate::statements::{self, Input};

/// What running something asks of the caller.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Text to print (possibly empty).
    Print(String),
    Quit,
}

pub struct Session<'a> {
    engine: &'a Engine,
    pub mode: Mode,
    warnings: Vec<String>,
}

const HELP: &str = "\
SQL statements end with ';'. Dot commands take a line of their own:
  .collections                  List the collections and their document counts
  .schema [collection]          Show the indexes and schema of one or every collection
  .mode [table|json|ndjson|csv] Show or set how results are written
  .export <collection> [file]   Write every document of a collection (to a file, or here)
  .create <collection>          Create a collection
  .drop <collection>            Delete a collection and its documents
  .read <file>                  Run the statements and commands in a file
  .help                         Show this help
  .quit                         Leave
";

impl<'a> Session<'a> {
    pub fn new(engine: &'a Engine, mode: Mode) -> Self {
        Session { engine, mode, warnings: Vec::new() }
    }

    /// Warnings the engine raised since the last call.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    pub fn run(&mut self, input: &Input) -> Result<Outcome, String> {
        match input {
            Input::Sql(statement) => self.sql(statement).map(Outcome::Print),
            Input::Dot(line) => self.dot(line),
        }
    }

    /// Run a script: its statements and commands in order, stopping at the first error.
    /// `emit` receives the text of each result as soon as it exists.
    pub fn run_script(&mut self, script: &str, mut emit: impl FnMut(&str)) -> Result<Outcome, String> {
        for input in statements::split(script) {
            match self.run(&input)? {
                Outcome::Print(text) => emit(&text),
                Outcome::Quit => return Ok(Outcome::Quit),
            }
        }
        Ok(Outcome::Print(String::new()))
    }

    fn sql(&mut self, statement: &str) -> Result<String, String> {
        let data = self.call("sql", json!({ "query": statement }))?;
        Ok(format::render(self.mode, &data))
    }

    fn dot(&mut self, line: &str) -> Result<Outcome, String> {
        let mut words = line.split_whitespace();
        let command = words.next().unwrap_or_default();
        let arguments: Vec<&str> = words.collect();

        let text = match (command, arguments.as_slice()) {
            (".quit" | ".exit", []) => return Ok(Outcome::Quit),
            (".help", []) => HELP.to_string(),
            (".collections", []) => self.collections()?,
            (".schema", []) => self.schema(None)?,
            (".schema", [name]) => self.schema(Some(name))?,
            (".mode", []) => format!("{}\n", self.mode.name()),
            (".mode", [name]) => {
                self.mode = Mode::parse(name).ok_or_else(|| format!("Unknown mode '{}': use {}", name, Mode::NAMES))?;
                String::new()
            }
            (".export", [name]) => self.export(name)?,
            (".export", [name, file]) => {
                std::fs::write(file, self.export(name)?).map_err(|e| format!("Cannot write {}: {}", file, e))?;
                String::new()
            }
            (".create", [name]) => self.call("create_collection", json!({ "name": name })).map(|_| String::new())?,
            (".drop", [name]) => self.call("drop_collection", json!({ "name": name })).map(|_| String::new())?,
            (".read", [file]) => return self.read(file),
            (".quit" | ".exit" | ".help" | ".collections" | ".schema" | ".mode" | ".export" | ".create" | ".drop" | ".read", _) => {
                return Err(format!("Wrong arguments for {}. Type .help", command))
            }
            _ => return Err(format!("Unknown command {}. Type .help", command)),
        };
        Ok(Outcome::Print(text))
    }

    fn collections(&mut self) -> Result<String, String> {
        let names = self.call("list_collections", json!({}))?;
        let mut rows = Vec::new();
        for name in names.as_array().into_iter().flatten() {
            let documents = self.call("count", json!({ "collection": name }))?;
            rows.push(json!({ "collection": name, "documents": documents }));
        }
        Ok(format::render(self.mode, &Value::Array(rows)))
    }

    fn schema(&mut self, collection: Option<&&str>) -> Result<String, String> {
        let names = match collection {
            Some(name) => vec![json!(name)],
            None => self.call("list_collections", json!({}))?.as_array().cloned().unwrap_or_default(),
        };
        let mut out = String::new();
        for name in names {
            let described = self.call("describe", json!({ "collection": name }))?;
            out.push_str(&serde_json::to_string_pretty(&described).map_err(|e| e.to_string())?);
            out.push('\n');
        }
        Ok(out)
    }

    /// Every document, written as the mode says (a table is not for exporting: it is NDJSON).
    fn export(&mut self, collection: &str) -> Result<String, String> {
        let spec = json!({ "collection": collection });
        let documents = self.call("query", json!({ "spec": spec }))?;
        let mode = if self.mode == Mode::Table { Mode::Ndjson } else { self.mode };
        Ok(format::render(mode, &documents))
    }

    fn read(&mut self, file: &str) -> Result<Outcome, String> {
        let script = std::fs::read_to_string(file).map_err(|e| format!("Cannot read {}: {}", file, e))?;
        let mut out = String::new();
        let outcome = self.run_script(&script, |text| out.push_str(text))?;
        Ok(match outcome {
            Outcome::Quit => Outcome::Quit,
            Outcome::Print(_) => Outcome::Print(out),
        })
    }

    fn call(&mut self, cmd: &str, params: Value) -> Result<Value, String> {
        let request = json!({ "cmd": cmd, "params": params }).to_string();
        let response: Value = serde_json::from_str(&protocol::handle(self.engine, &request)).map_err(|e| e.to_string())?;

        let warnings = response["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str);
        self.warnings.extend(warnings.map(String::from));

        if response["ok"] == true {
            Ok(response["data"].clone())
        } else {
            let message = response["error"].as_str().unwrap_or("Unknown error");
            Err(format!("{} (code {})", message, response["error_code"]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(String);

    impl Dir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("anvildb_cli_{}_{}", name, std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Dir(path.to_string_lossy().into_owned())
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seeded(dir: &Dir) -> Engine {
        let engine = protocol::open(&dir.0, None).unwrap();
        engine.create_collection("users").unwrap();
        engine.bulk_insert("users", r#"[{"id":"1","name":"Ana","age":30},{"id":"2","name":"Beto","age":25}]"#).unwrap();
        engine.create_index("users", "id", "unique").unwrap();
        engine.set_schema("users", r#"{"age":"int"}"#).unwrap();
        engine
    }

    fn printed(session: &mut Session, input: &str) -> String {
        let mut out = String::new();
        session.run_script(input, |text| out.push_str(text)).unwrap_or_else(|e| panic!("{input}: {e}"));
        out
    }

    #[test]
    fn sql_results_are_written_in_the_current_mode() {
        let dir = Dir::new("sql");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Ndjson);

        let rows = printed(&mut session, "SELECT name FROM users WHERE age > 26 ORDER BY name;");
        assert_eq!(rows, "{\"name\":\"Ana\"}\n");

        printed(&mut session, ".mode csv");
        assert_eq!(printed(&mut session, "SELECT id, name FROM users ORDER BY id;"), "id,name\n1,Ana\n2,Beto\n");
        assert_eq!(printed(&mut session, ".mode"), "csv\n");
    }

    #[test]
    fn writes_report_what_they_changed() {
        let dir = Dir::new("writes");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Json);

        let out = session.run_script("UPDATE users SET age = 40 WHERE id = '1'; DELETE FROM users WHERE id = '2';", |_| {});

        assert!(out.is_ok());
        assert_eq!(engine.count("users", "").unwrap(), 1);
        assert_eq!(printed(&mut session, "SELECT age FROM users;"), "[{\"age\":40}]\n");
    }

    #[test]
    fn dot_commands_inspect_the_database() {
        let dir = Dir::new("dot");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Ndjson);

        assert_eq!(printed(&mut session, ".collections"), "{\"collection\":\"users\",\"documents\":2}\n");
        let schema = printed(&mut session, ".schema users");
        let schema: Value = serde_json::from_str(&schema).unwrap();
        assert_eq!(schema["indexes"], json!([{"field": "id", "type": "unique"}]));
        assert_eq!(schema["schema"], json!({"age": "int"}));
        assert_eq!(printed(&mut session, ".export users"), "{\"age\":30,\"id\":\"1\",\"name\":\"Ana\"}\n{\"age\":25,\"id\":\"2\",\"name\":\"Beto\"}\n");

        printed(&mut session, ".create logs");
        assert_eq!(engine.list_collections().unwrap().len(), 2);
        printed(&mut session, ".drop logs");
        assert_eq!(engine.list_collections().unwrap(), ["users"]);
    }

    #[test]
    fn export_to_a_file_and_read_it_back() {
        let dir = Dir::new("files");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Csv);
        let file = format!("{}/users.csv", dir.0);

        printed(&mut session, &format!(".export users {file}"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "age,id,name\n30,1,Ana\n25,2,Beto\n");

        let script = format!("{}/script.sql", dir.0);
        std::fs::write(&script, ".mode ndjson\nSELECT name FROM users\n  WHERE id = '2';\n").unwrap();
        assert_eq!(printed(&mut session, &format!(".read {script}")), "{\"name\":\"Beto\"}\n");
    }

    #[test]
    fn quit_stops_a_script() {
        let dir = Dir::new("quit");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Json);
        let mut seen = 0;

        let outcome = session.run_script("SELECT id FROM users LIMIT 1;\n.quit\nSELECT name FROM users;", |_| seen += 1);

        assert_eq!(outcome, Ok(Outcome::Quit));
        assert_eq!(seen, 1);
    }

    #[test]
    fn mistakes_are_errors_that_stop_a_script() {
        let dir = Dir::new("errors");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Json);

        for (script, reason) in [
            ("SELECT DISTINCT name FROM users;", "Unsupported SQL"),
            ("SELECT * FROM nothing;", "not found"),
            (".mode xml", "Unknown mode"),
            (".frobnicate", "Unknown command"),
            (".export", "Wrong arguments"),
            (".read /nonexistent/file", "Cannot read"),
            (".schema nothing", "not found"),
        ] {
            let error = session.run_script(script, |_| {}).unwrap_err();
            assert!(error.contains(reason), "{script}: {error}");
        }

        let mut seen = 0;
        assert!(session.run_script("SELECT id FROM users LIMIT 1; SELECT DISTINCT a FROM users; SELECT name FROM users;", |_| seen += 1).is_err());
        assert_eq!(seen, 1);
    }

    #[test]
    fn engine_errors_carry_their_code() {
        let dir = Dir::new("code");
        let engine = seeded(&dir);
        let mut session = Session::new(&engine, Mode::Json);

        let error = session.run_script("SELECT DISTINCT a FROM users;", |_| {}).unwrap_err();

        assert!(error.ends_with("(code 1500)"), "{error}");
    }
}
