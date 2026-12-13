<p align="center">
  <img src="docs/logotipo.png" alt="AnvilDB" width="648">
</p>

<p align="center">
  <a href="https://packagist.org/packages/kevinsillo/anvildb"><img src="https://img.shields.io/packagist/v/kevinsillo/anvildb.svg?label=Packagist" alt="Packagist version"></a>
  <a href="https://packagist.org/packages/kevinsillo/anvildb/stats"><img src="https://img.shields.io/packagist/dt/kevinsillo/anvildb.svg?label=Downloads" alt="Downloads"></a>
  <a href="https://www.php.net/"><img src="https://img.shields.io/badge/PHP-%3E%3D%208.1-8892BF.svg" alt="PHP >= 8.1"></a>
  <a href="LICENCE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT"></a>
  <a href="https://github.com/Kevinsillo/anvildb/actions/workflows/tests.yml"><img src="https://github.com/Kevinsillo/anvildb/actions/workflows/tests.yml/badge.svg" alt="Tests"></a>
  <a href="https://github.com/Kevinsillo/anvildb/actions/workflows/miri.yml"><img src="https://github.com/Kevinsillo/anvildb/actions/workflows/miri.yml/badge.svg" alt="Miri (memory safety)"></a>
</p>

<p align="center"><strong>High-performance embedded JSON database for PHP.</strong></p>

<p align="center">Zero external dependencies. No extensions required. Safe with several processes.</p>

---

## Requirements

- PHP >= 8.1

### Optional

- **FFI extension** — enables the FFI driver for maximum performance (web requests need `ffi.enable=true`; CLI works with the default). Without it, the wrapper falls back to the process driver (`anvildb-server` binary via `proc_open`). See [drivers](docs/behavior.md#drivers-and-deployment).

## Installation

```bash
composer require kevinsillo/anvildb
```

<details>
<summary>Install from the GitHub repository instead</summary>

Add the repository and require the package in your `composer.json`:

```json
{
    "repositories": [
        {
            "type": "vcs",
            "url": "https://github.com/kevinsillo/anvildb-php"
        }
    ],
    "require": {
        "kevinsillo/anvildb": "^0.12"
    }
}
```

Then run:

```bash
composer update
```

</details>

The package includes precompiled binaries for Linux (x86_64, aarch64), macOS (x86_64, aarch64) and Windows (x86_64). No Rust toolchain needed.

## Quick Start

```php
<?php

use AnvilDb\AnvilDb;

$db = new AnvilDb(__DIR__ . '/data');

$db->createCollection('users');
$users = $db->collection('users');

// Insert — returns document with auto-generated UUID
$user = $users->insert(['name' => 'Kevin', 'role' => 'admin', 'age' => 30]);

// Find, patch, replace, delete by ID
$found = $users->find($user['id']);
$users->patch($user['id'], ['city' => 'Madrid']); // keeps the other fields
$users->update($user['id'], ['name' => 'Kevin', 'role' => 'admin', 'age' => 31]);
$users->delete($user['id']);

// Query with filters
$admins = $users->where('role', '=', 'admin')
    ->where('age', '>', 25)
    ->orderBy('name', 'asc')
    ->limit(10)
    ->get();

// The same in SQL, with `?` parameters
$admins = $db->sql('SELECT * FROM users WHERE role = ? AND age > ? ORDER BY name LIMIT 10', ['admin', 25]);

// Insert or update by key
$users->upsert(['email' => 'ana@example.com'], ['name' => 'Ana']);

// Update/delete by filter
$users->where('role', '=', 'viewer')->update(['role' => 'contributor']);
$users->where('age', '<', 18)->delete();

$db->close();
```

## Documentation

- [Examples](docs/examples.md) — practical examples for every feature (queries, joins, aggregations, indexes, schemas, encryption, CSV, buffering)
- [Behavior and limitations](docs/behavior.md) — what it does and does not do: concurrency, nulls, indexes, drivers, storage
- [Upgrading](docs/upgrading.md) — what changes between versions
- [API Reference](docs/api-reference.md) — full API for AnvilDb, Collection, QueryBuilder, Exceptions
- [AnvilDB Core](https://github.com/kevinsillo/anvildb) — main repository with architecture docs and contributing guide

## License

[MIT](LICENCE)
