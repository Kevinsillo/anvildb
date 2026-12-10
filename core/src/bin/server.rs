//! `anvildb-server`: a transport for [`anvildb::protocol`] over stdin/stdout,
//! one JSON message per line. `open` and `close` manage the single database.

use std::io::{self, BufRead, Write};

use serde::Deserialize;
use serde_json::Value;

use anvildb::engine::Engine;
use anvildb::error::{DbError, DbResult};
use anvildb::protocol::{self, Request};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
    encryption_key: Option<String>,
}

fn open(request: &Request) -> DbResult<Engine> {
    let params: Open = request.params()?;
    protocol::open(&params.path, params.encryption_key.as_deref())
}

/// Answer one line. Returns the response and whether the session is over.
fn serve(engine: &mut Option<Engine>, line: &str) -> (String, bool) {
    let request = match Request::parse(line) {
        Ok(request) => request,
        Err(e) => return (protocol::response(Err(e), Vec::new()), false),
    };

    match request.cmd.as_str() {
        // Warnings raised while opening stay queued for the next command
        "open" => {
            let result = open(&request).map(|opened| {
                *engine = Some(opened);
                Value::Null
            });
            (protocol::response(result, Vec::new()), false)
        }
        // Dropping the engine flushes pending writes
        "close" => {
            *engine = None;
            (protocol::response(Ok(Value::Null), Vec::new()), true)
        }
        _ => match engine {
            Some(engine) => (protocol::handle(engine, line), false),
            None => {
                let closed = DbError::InvalidArgument("Database is not open".into());
                (protocol::response(Err(closed), Vec::new()), false)
            }
        },
    }
}

fn main() -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let mut engine = None;

    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let (response, done) = serve(&mut engine, &line);
        writeln!(stdout, "{}", response)?;
        stdout.flush()?;

        if done {
            break;
        }
    }

    Ok(())
}
