# AnvilDB Documentation

## Getting Started

- [Development Guide](development.md) — Setup, project layout, building from source

## Core

- [Architecture](architecture.md) — Driver system (FFI + Process), storage, write buffer, compression, encryption, joins, indexes
- [Protocol Reference](protocol.md) — The JSON commands, their params and responses
- [Command-line shell](cli.md) — `anvildb`, an interactive SQL shell for a database directory
- [SQL](sql.md) — The subset of SQL the `sql` command understands, and where it differs from SQL
- [C API Reference](c-api.md) — The five `extern "C"` functions that carry them
- [Error Codes](error-codes.md) — Numeric error codes and warning system

## Contributing

- [Testing](testing.md) — Running and writing tests (Rust + PHP)
- [CI/CD](ci-cd.md) — GitHub Actions, releases, cross-compilation, subtree split
- [Wrapper Development](wrapper-development.md) — Creating wrappers for new languages
- [Contributing Guide](../CONTRIBUTING.md) — Issues, PRs, commit conventions, code style

## Wrapper Documentation

Each wrapper has its own documentation in its directory:

- [PHP Wrapper](../wrappers/php/README.md) — Installation, quick start, API reference
