<p align="center">
  <img src="docs/logotipo.png" alt="AnvilDB" width="648">
</p>

<p align="center">
  <a href="LICENCE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT"></a>
  <a href="https://www.php.net/"><img src="https://img.shields.io/badge/PHP-%3E%3D%208.1-8892BF.svg" alt="PHP Version"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-stable-orange.svg" alt="Rust"></a>
  <a href="https://github.com/Kevinsillo/anvildb/actions/workflows/tests.yml"><img src="https://github.com/Kevinsillo/anvildb/actions/workflows/tests.yml/badge.svg" alt="Tests"></a>
  <a href="https://github.com/Kevinsillo/anvildb/actions/workflows/miri.yml"><img src="https://github.com/Kevinsillo/anvildb/actions/workflows/miri.yml/badge.svg" alt="Miri (memory safety)"></a>
  <a href="https://github.com/Kevinsillo/anvildb/releases/latest"><img src="https://img.shields.io/github/v/release/Kevinsillo/anvildb.svg?label=Release" alt="Latest release"></a>
  <a href="https://packagist.org/packages/kevinsillo/anvildb"><img src="https://img.shields.io/packagist/v/kevinsillo/anvildb.svg?label=Packagist" alt="Packagist version"></a>
</p>

<p align="center"><strong>Embedded JSON document database powered by a Rust core, with language wrappers via FFI or subprocess.</strong></p>

<p align="center">Zero external dependencies. No MySQL, PostgreSQL, SQLite, or PDO required. Just your filesystem and raw speed.</p>

---

## Motivation

AnvilDB was born out of a real need: working in environments where you have no installation permissions on the operating system. Without being able to install MySQL, PostgreSQL, or additional extensions, I needed a lightweight database with zero external dependencies that could run on the filesystem alone.

The goal was to have something fast for scaffolding projects and prototyping ideas without friction — an implementation that is often temporary, but needs to work from the very first moment with no configuration or infrastructure. Just copy, use, and move on.

## Features

- **Rust-powered core** compiled as a native shared library (`.so` / `.dylib` / `.dll`)
- **Joins** — INNER and LEFT joins across collections via hash join (O(n+m))
- **Shell** — `anvildb <dir>` opens an interactive SQL shell, like `sqlite3` ([docs](docs/cli.md))
- **SQL** — `SELECT`, `INSERT`, `UPDATE` and `DELETE` with `?` parameters, for every wrapper ([subset](docs/sql.md))
- **Multi-process safe** — writes are serialized with a file lock
- **Write buffering** — optional batched disk writes with configurable threshold and timer
- **Compression** — all data compressed on disk (deflate), transparent to the API
- **Encryption at rest** — optional AES-256-GCM, per-file nonce, key as hex string
- **Lazy loading** — collections loaded on first access, not at startup
- **Indexes** — unique constraints over one or several fields (hash and range indexes are declared but queries do not use them yet)
- **Patch and upsert** — atomic partial updates
- **Aggregations** — sum, avg, min, max, count with optional group_by
- **CSV export/import** for data portability
- **LRU cache** with automatic invalidation on writes
- **Atomic writes** via temp file + rename to prevent corruption
- **Durability on demand** — optional `fsync` to survive power failures
- **Schema validation** to enforce document structure
- **Bulk operations** for efficient batch inserts
- **Cross-platform** precompiled binaries (Linux, macOS, Windows / x86_64, aarch64)

## Wrappers

Everything the core does is a [JSON message](docs/protocol.md), sent through a five-function C API (`anvildb.h`) or to `anvildb-server` over pipes — any language can integrate via FFI or subprocess.

| Language | Package | Status |
|----------|---------|--------|
| PHP | [anvildb-php](https://github.com/kevinsillo/anvildb-php) | Available |

Want to create a wrapper for another language? See the [Wrapper Development Guide](docs/wrapper-development.md).

## Architecture

```mermaid
graph TD
    App[Application] --> Wrapper[Language Wrapper]

    Wrapper -->|FFI · direct| Core[Rust Core Engine]
    Wrapper -->|Subprocess · stdin/stdout| Server[anvildb-server] --> Core

    Core --> FS[("Filesystem (.anvil)")]
```

**Core internals:** Write Buffer · LRU Cache · In-memory Indexes (Hash, Unique, Range) · Query Engine (filter, join, sort, paginate) · Schema Validation · Codec (deflate + AES-256-GCM) · Atomic Storage

## Performance

10,000 records | PHP 8.4 | Linux x86_64 | FFI driver

| Operation | Time | Throughput |
|---|---:|---|
| Bulk insert (10x1000) | 132ms | ~76k docs/s |
| Read all (10k docs) | 14ms | ~714k docs/s |
| Filter query | 4.0ms | — |
| Filter + sort + limit | 2.7ms | — |
| Count with filter | 0.2ms | — |

Compression and atomic writes are always on; these runs use no encryption, schema or `fsync`. Single writes rewrite the collection file, so they cost about 18ms with 10k documents: prefer bulk operations.

Full benchmark history: [BENCHMARKS.md](BENCHMARKS.md)

## Scale and limits

AnvilDB suits prototypes and small projects: collections of up to some tens of thousands of documents, with a few writers. Each write rewrites the whole collection file, queries scan the collection, and every collection you use lives in memory. Cost grows in proportion to the number of documents:

| Documents | File | Single insert | Filter query | Open and count | Engine memory |
|---:|---:|---:|---:|---:|---:|
| 10,000 | 0.3 MB | 20ms | 3.6ms | 6ms | — |
| 100,000 | 3.4 MB | 212ms | 43ms | 55ms | ~105 MB |
| 1,000,000 | 33.9 MB | 2.0s | 510ms | 650ms | ~1 GB |

Same machine and documents as the benchmark above, with compression and no encryption. Bulk operations write the file once, so load large amounts with `bulkInsert()`. There are no transactions across collections. See [Behavior and limitations](wrappers/php/docs/behavior.md#limitations).

## Project Structure

```
anvildb/
├── core/                # Rust core engine
│   ├── src/             #   Engine, protocol, C API, storage, query, indexing
│   └── tests/           #   Rust integration tests
├── wrappers/php/        # PHP wrapper (FFI or process driver)
│   ├── src/             #   AnvilDb, Collection, Query, Driver, FFI, Exception
│   ├── tests/           #   PHPUnit tests
│   └── docs/            #   PHP-specific documentation
├── docs/                # Core documentation
├── benchmarks/          # Benchmark scripts
└── Cargo.toml           # Workspace root
```

## Documentation

Full documentation at [docs/index.md](docs/index.md) — development, architecture, protocol, C API, error codes, testing, CI/CD, wrapper development.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines.

## Acknowledgments

AnvilDB is built on top of these excellent open-source projects:

| Crate | Description | License |
|-------|-------------|---------|
| [serde](https://github.com/serde-rs/serde) / [serde_json](https://github.com/serde-rs/json) | Serialization framework & JSON support | MIT / Apache-2.0 |
| [uuid](https://github.com/uuid-rs/uuid) | UUID generation (v4) | MIT / Apache-2.0 |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide) | Pure Rust deflate compression | MIT / Apache-2.0 |
| [aes-gcm](https://github.com/RustCrypto/AEADs) | AES-256-GCM authenticated encryption | MIT / Apache-2.0 |
| [log](https://github.com/rust-lang/log) | Logging facade | MIT / Apache-2.0 |
| [env_logger](https://github.com/rust-cli/env_logger) | Log output to stderr (optional, dev only) | MIT / Apache-2.0 |
| [getrandom](https://github.com/rust-random/getrandom) | OS-level random number generation | MIT / Apache-2.0 |
| [sqlparser](https://github.com/apache/datafusion-sqlparser-rs) | SQL parser behind the `sql` command | Apache-2.0 |
| [rusqlite](https://github.com/rusqlite/rusqlite) / [SQLite](https://www.sqlite.org) | Reference to check the SQL results (tests only) | MIT / Public domain |

## License

[MIT](LICENCE)
