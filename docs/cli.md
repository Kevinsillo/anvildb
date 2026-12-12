# Command-line shell

`anvildb` is an interactive shell for a database directory, in the spirit of `sqlite3`.
It is a client of the [JSON protocol](protocol.md): every statement goes through the same
`sql`, `describe`, `list_collections`... commands a wrapper uses, so what you see is what
a wrapper would get. SQL support is documented in [sql.md](sql.md).

## Usage

```
anvildb [options] <directory> [SQL]
```

| Form | Behavior |
|------|----------|
| `anvildb data "SELECT ..."` | Runs the statement, prints the result and exits |
| `anvildb data < script.sql` | Runs the script read from standard input |
| `anvildb data` (terminal) | Interactive prompt (`anvildb> `) |

Options:

| Option | Meaning |
|--------|---------|
| `--mode table\|json\|ndjson\|csv` | Output format. Default: `table` on a terminal, `json` otherwise |
| `--create` | Create the directory if it does not exist (otherwise it is an error) |
| `-h`, `--help` / `-V`, `--version` | Help and version |

The encryption key of an encrypted database is read from the `ANVILDB_KEY` environment
variable (64 hex characters). It is never taken from an argument, so it stays out of the
shell history.

Statements end with `;` and may span several lines. Lines starting with `.` are shell
commands:

| Command | Action |
|---------|--------|
| `.help` | List the commands |
| `.quit`, `.exit` | Leave the shell |
| `.collections` | Collections and their document counts |
| `.schema [collection]` | Document count, indexes and schema of a collection (all if omitted) |
| `.mode [mode]` | Show or change the output format |
| `.export <collection> [file]` | Write every document of a collection (to the file, or the screen) in the current mode; in `table` mode it writes NDJSON |
| `.create <collection>`, `.drop <collection>` | Create or drop a collection |
| `.read <file>` | Run the statements of a file |

## Exit codes

| Code | Meaning |
|------|---------|
| 0 | Everything ran |
| 1 | A statement failed (the script stops at the first error). The engine error code is printed with the message, e.g. `(code 1500)` |
| 2 | Wrong usage (unknown option or mode, missing directory argument) |

Errors and warnings go to standard error, results to standard output, so the shell can be
used in pipelines: `anvildb data "SELECT * FROM users" | jq`.

## Notes

- Columns appear in alphabetical order, as in every protocol result.
- The shell ships next to `anvildb-server` in each release (`lib/<platform>/anvildb`).
