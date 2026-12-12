//! `anvildb`: a shell for an AnvilDB database, in the spirit of `sqlite3`.
//!
//! It is a client of the [protocol](anvildb::protocol) like any wrapper: it opens
//! a database, sends the `sql` command and a few others, and writes the answers.

mod format;
mod session;
mod statements;

use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use anvildb::protocol;

use format::Mode;
use session::{Outcome, Session};
use statements::Splitter;

const USAGE: &str = "\
Usage: anvildb [options] <database directory> [SQL]

With SQL, runs it and exits. Without it, reads statements from standard input
(or, in a terminal, starts an interactive session).

Options:
  --mode <table|json|ndjson|csv>  How results are written (default: table in a
                                  terminal, json otherwise)
  --create                        Create the directory if it does not exist
  -h, --help                      Show this help
  -V, --version                   Show the version

An encrypted database needs its key in the ANVILDB_KEY environment variable.
";

struct Options {
    path: String,
    sql: Option<String>,
    mode: Option<Mode>,
    create: bool,
}

enum Parsed {
    Run(Options),
    Exit(String),
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Parsed, String> {
    let mut args = args.peekable();
    let (mut mode, mut create) = (None, false);
    let mut positional = Vec::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Parsed::Exit(USAGE.to_string())),
            "-V" | "--version" => return Ok(Parsed::Exit(format!("anvildb {}\n", env!("CARGO_PKG_VERSION")))),
            "--create" => create = true,
            "--mode" => {
                let name = args.next().ok_or("--mode needs a value")?;
                mode = Some(Mode::parse(&name).ok_or_else(|| format!("Unknown mode '{}': use {}", name, Mode::NAMES))?);
            }
            flag if flag.starts_with('-') && flag.len() > 1 => return Err(format!("Unknown option {}", flag)),
            _ => positional.push(arg),
        }
    }

    let mut positional = positional.into_iter();
    let path = positional.next().ok_or("A database directory is needed")?;
    let sql = positional.next();
    if positional.next().is_some() {
        return Err("Too many arguments: quote the SQL".into());
    }
    Ok(Parsed::Run(Options { path, sql, mode, create }))
}

fn main() -> ExitCode {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(Parsed::Run(options)) => options,
        Ok(Parsed::Exit(text)) => {
            print!("{}", text);
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("anvildb: {}\nTry 'anvildb --help'.", message);
            return ExitCode::from(2);
        }
    };

    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("Error: {}", message);
            ExitCode::from(1)
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    if !Path::new(&options.path).is_dir() && !options.create {
        return Err(format!("'{}' is not a directory; --create makes a new database there", options.path));
    }
    let key = std::env::var("ANVILDB_KEY").ok();
    let engine = protocol::open(&options.path, key.as_deref()).map_err(|e| e.to_string())?;

    let stdout_is_terminal = io::stdout().is_terminal();
    let mode = options.mode.unwrap_or(if stdout_is_terminal { Mode::Table } else { Mode::Json });
    let mut session = Session::new(&engine, mode);

    let result = match options.sql {
        Some(sql) => run_script(&mut session, &sql),
        None if io::stdin().is_terminal() => interactive(&mut session),
        None => {
            let mut script = String::new();
            io::stdin().read_to_string(&mut script).map_err(|e| e.to_string())?;
            run_script(&mut session, &script)
        }
    };
    print_warnings(&mut session);
    result
}

fn print(text: &str) {
    let mut stdout = io::stdout().lock();
    // A closed pipe (`| head`) ends the output quietly
    let _ = stdout.write_all(text.as_bytes()).and_then(|_| stdout.flush());
}

fn print_warnings(session: &mut Session) {
    for warning in session.take_warnings() {
        eprintln!("Warning: {}", warning);
    }
}

fn run_script(session: &mut Session, script: &str) -> Result<(), String> {
    session.run_script(script, print).map(|_| ())
}

/// Read statements typed at a prompt. A mistake is reported and the session goes on.
fn interactive(session: &mut Session) -> Result<(), String> {
    println!("AnvilDB {} — type .help for help, .quit to leave", env!("CARGO_PKG_VERSION"));
    let mut splitter = Splitter::default();
    let mut lines = io::stdin().lock().lines();

    loop {
        print(if splitter.is_idle() { "anvildb> " } else { "     ...> " });
        let Some(line) = lines.next() else { break };
        let line = line.map_err(|e| e.to_string())?;

        for input in splitter.push_line(&line) {
            match session.run(&input) {
                Ok(Outcome::Print(text)) => print(&text),
                Ok(Outcome::Quit) => return Ok(()),
                Err(message) => eprintln!("Error: {}", message),
            }
            print_warnings(session);
        }
    }

    if let Some(input) = splitter.finish() {
        match session.run(&input) {
            Ok(Outcome::Print(text)) => print(&text),
            Ok(Outcome::Quit) => {}
            Err(message) => eprintln!("Error: {}", message),
        }
    }
    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Parsed, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn a_database_and_optional_sql_are_read() {
        let Ok(Parsed::Run(options)) = parse(&["--mode", "csv", "data", "SELECT 1", "--create"]) else {
            panic!("did not parse")
        };

        assert_eq!((options.path.as_str(), options.sql.as_deref()), ("data", Some("SELECT 1")));
        assert_eq!(options.mode, Some(Mode::Csv));
        assert!(options.create);
    }

    #[test]
    fn mistakes_in_the_arguments_are_explained() {
        for (args, reason) in [
            (&[][..], "database directory"),
            (&["--mode"], "needs a value"),
            (&["--mode", "xml", "d"], "Unknown mode"),
            (&["--what", "d"], "Unknown option"),
            (&["d", "SELECT 1", "extra"], "Too many"),
        ] {
            let Err(error) = parse(args) else { panic!("{args:?} was accepted") };
            assert!(error.contains(reason), "{args:?}: {error}");
        }
    }

    #[test]
    fn help_and_version_exit_early() {
        assert!(matches!(parse(&["--help", "ignored"]), Ok(Parsed::Exit(text)) if text.contains("Usage")));
        assert!(matches!(parse(&["-V"]), Ok(Parsed::Exit(text)) if text.starts_with("anvildb ")));
    }
}
