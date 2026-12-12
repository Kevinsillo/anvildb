# Development Guide

[< Back to index](index.md)

## Prerequisites

- PHP >= 8.1 with FFI extension
- Rust toolchain, 1.89 or later — install from https://rustup.rs
- Composer

## Setup

```bash
git clone https://github.com/Kevinsillo/anvildb.git
cd anvildb
cargo build
cd wrappers/php && composer install
```

## Project Layout

| Directory | Language | Purpose |
|-----------|----------|---------|
| `core/src/` | Rust | Core engine — protocol, storage, indexing, queries, cache, validation |
| `core/tests/` | Rust | Rust integration tests |
| `wrappers/php/src/` | PHP | Wrapper — fluent API over the FFI or process driver |
| `wrappers/php/tests/` | PHP | PHPUnit integration tests |
| `benchmarks/` | PHP | Benchmark scripts |
| `docs/` | — | Documentation |
| `scripts/` | PHP | Manual test scripts |

This is a **monorepo** — the Rust core and all language wrappers live in the same repository. Each wrapper is published independently via subtree split (see [CI/CD](ci-cd.md)).

## Building

### Debug

```bash
cargo build
```

Output: `target/debug/libanvildb.so`

### Release

```bash
cargo build --release
```

Output: `target/release/libanvildb.so` (optimized with LTO, stripped), `target/release/anvildb-server` and `target/release/anvildb` (the [shell](cli.md))

The PHP wrapper looks in `target/release/` before `target/debug/`: remove or rebuild an old release build, or it will be used instead of your debug one.

### Debug Logs

By default, the release build has no logging output. To enable Rust log messages (useful for debugging FFI calls), build with the `debug-logs` feature:

```bash
cargo build --features debug-logs
```

Then run your PHP script with:

```bash
RUST_LOG=debug php your_script.php
```

Log levels: `error`, `warn`, `info`, `debug`, `trace`.

### Custom Library Path

Set the `ANVILDB_LIB_PATH` environment variable to override auto-detection:

```bash
export ANVILDB_LIB_PATH=/path/to/libanvildb.so
```

## Adding an operation

The C API and `anvildb-server` only carry [protocol](protocol.md) messages, so neither changes:

1. Add the logic to `core/src/engine.rs`
2. Add the command and its params to `core/src/protocol.rs`
3. Expose it in the PHP wrapper with `$this->driver->call(...)`
4. Document it in [protocol.md](protocol.md)
5. Add tests in Rust and PHP

## Next

- [Architecture](architecture.md) — how the engine works internally
- [Testing](testing.md) — running and writing tests
- [CI/CD](ci-cd.md) — workflows, releases, subtree split
