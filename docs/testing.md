# Testing Guide

[< Back to index](index.md)

## Overview

The project has three test suites:

| Suite | Language | Tool | Location |
|-------|----------|------|----------|
| Rust unit tests | Rust | `cargo test` | `mod tests` at the end of each file in `core/src/` |
| Rust integration tests | Rust | `cargo test` | `core/tests/integration_test.rs` |
| SQL against SQLite | Rust | `cargo test --test sql_oracle` | `core/tests/sql_oracle.rs` |
| Shell (`anvildb`) | Rust | `cargo test --test cli` | `core/tests/cli.rs`, plus `mod tests` in `core/src/bin/anvildb/` |
| PHP integration tests | PHP | PHPUnit | `wrappers/php/tests/Integration/AnvilDbTest.php` |

## Running Tests

### All Tests

```bash
cargo test && cd wrappers/php && ./vendor/bin/phpunit
```

### Rust Tests Only

```bash
cargo test
```

Unit tests live next to the code they cover, in a `#[cfg(test)] mod tests` block. `engine.rs` holds the regression tests for multi-process writes, persistence of schema and indexes, atomic bulk operations and encryption.

Integration tests cover:
- Engine lifecycle (open, close, reopen)
- Collection CRUD (create, drop, insert, find, update, delete)
- Query engine (all filter operators, sort, limit, offset)
- Joins (inner, left, multiple, custom prefix, filters/sort/pagination on joined results, error cases)
- Write buffering (visibility before flush, threshold auto-flush, manual flush, shutdown flush, interaction with update/delete)
- Lazy loading (list without loading, partial loading, lazy join)
- Compression (transparent, file format verification)
- Encryption (encrypted DB, encrypt/decrypt existing, wrong key, key required)
- New operators (between, in, not_in)
- Aggregations (sum, avg, min, max, count, group_by with filters)
- Range indexes (create, persist, drop)
- Index operations (hash, unique, duplicate rejection)
- Schema validation (valid/invalid documents)
- Bulk insert
- List collections
- Count with filters

### PHP Tests Only

```bash
cd wrappers/php
composer install   # first time only
./vendor/bin/phpunit
```

The suite includes multi-process tests (`tests/Stress/ConcurrencyTest.php`). Run it with each driver using `ANVILDB_DRIVER=ffi` and `ANVILDB_DRIVER=process`. Load and recovery tests are slower and run apart:

```bash
./vendor/bin/phpunit --group stress
```

Tests cover:
- Full CRUD flow through the selected driver
- Patch, upsert and unique keys
- CSV import and export
- Query builder (where, orderBy, limit, offset, combined)
- Bulk insert
- Collection management (list, drop)
- Count operations
- Index create/drop
- Schema validation (accept/reject)
- Connection lifecycle

### Miri

Checks the unit tests for undefined behavior; CI runs it on every pull request.

```bash
MIRIFLAGS=-Zmiri-disable-isolation cargo +nightly miri test --lib
```

## Writing New Tests

### Rust

`core/tests/sql_oracle.rs` loads the same data into AnvilDB and SQLite and checks that the same statements give the same rows. A new SQL feature that behaves like SQL goes in its list of statements; one that differs goes in the pinned differences at the bottom, and in [sql.md](sql.md).

Add unit tests to the `mod tests` of the file you change. Tests of the public engine API go in `core/tests/integration_test.rs`.

```rust
#[test]
fn test_my_feature() {
    let path = temp_dir("my_feature");
    let engine = Engine::open(&path, None).unwrap();

    // test logic...

    cleanup(&path);
}
```

### PHP

Add test methods to `wrappers/php/tests/Integration/AnvilDbTest.php` or create new test classes in `wrappers/php/tests/`.

```php
public function testMyFeature(): void
{
    $this->db->createCollection('test');
    $collection = $this->db->collection('test');

    // test logic...

    $this->assertEquals($expected, $actual);
}
```

## Test Data

Both test suites use temporary directories created in `setUp`/test setup and cleaned up after each test. No persistent test data is needed.

## Environment

- The `.so` must be built before running PHP tests (`cargo build` from the project root)
- PHP FFI extension must be enabled (`ffi.enable=true`)
- No database or external service required
