# Wrapper Development Guide

[< Back to index](index.md)

How to create an AnvilDB wrapper for a new programming language. The core engine exposes a C-compatible API — any language with FFI support can integrate.

## What a Wrapper Does

A wrapper can use either of two communication modes:

### Option A: FFI (recommended for performance)

1. **Loads** the native shared library (`libanvildb.so` / `.dylib` / `.dll`)
2. **Calls** the C functions (see [C API Reference](c-api.md))
3. **Handles** memory management (freeing Rust-allocated strings via `anvildb_free_string`)

### Option B: Process (recommended for zero-dependency wrappers)

1. **Spawns** the `anvildb-server` binary as a long-running subprocess
2. **Sends** commands as JSON lines to stdin
3. **Reads** responses as JSON lines from stdout

This mode requires no FFI support in the target language — just the ability to run a process and read/write its pipes.

Both options expose the same functionality. The wrapper should:
- **Expose** an idiomatic API in the target language
- **Auto-detect** which mode is available (prefer FFI, fall back to process)

The wrapper does NOT need to understand Rust internals — only the C API or JSON protocol contract.

## Naming Conventions

- Package name: `anvildb` or `anvildb-<language>`
- Main class/module: `AnvilDb` or `AnvilDB` (follow language conventions)
- Namespace: language-appropriate (e.g. `AnvilDb\` in PHP, `anvildb` in Python)

## Required Features

Every wrapper MUST expose:

- [ ] Open / close / shutdown
- [ ] Create / drop / list collections
- [ ] Insert / find / update / delete / bulk insert
- [ ] Bulk mutations (update_where / delete_where)
- [ ] Query with filters, sorting, limit, offset
- [ ] Joins (inner, left)
- [ ] Count (with optional filter)
- [ ] Index create / drop
- [ ] Schema validation
- [ ] Flush / configure buffer
- [ ] Encrypt / decrypt
- [ ] Error handling (codes + messages)
- [ ] Automatic string cleanup (`anvildb_free_string`)

## Library / Binary Detection

The wrapper should look for the native artifacts in this order:

1. **Environment variable** `ANVILDB_LIB_PATH` / `ANVILDB_BIN_PATH` (explicit paths)
2. **Build output** `target/release/` or `target/debug/` (development)
3. **Bundled artifact** `lib/<platform>/` (distributed package)

Platform map:

| Platform | Library | Binary |
|----------|---------|--------|
| `x86_64-linux` | `libanvildb.so` | `anvildb-server` |
| `aarch64-linux` | `libanvildb.so` | `anvildb-server` |
| `x86_64-darwin` | `libanvildb.dylib` | `anvildb-server` |
| `aarch64-darwin` | `libanvildb.dylib` | `anvildb-server` |
| `x86_64-windows` | `anvildb.dll` | `anvildb-server.exe` |

## Minimum Tests

- Full CRUD cycle (insert, find, update, delete)
- Query builder (filters, sort, limit, offset)
- Bulk operations
- Collection management (create, drop, list)
- Index operations
- Schema validation
- Connection lifecycle (open, close, reopen)

## Directory Structure

```
wrappers/<language>/
├── src/           # or lib/, pkg/, etc.
├── tests/
├── <manifest>     # composer.json, setup.py, package.json, etc.
└── README.md      # optional
```

## Publishing

Each wrapper is distributed via subtree split (see [CI/CD](ci-cd.md)):

1. Create an empty read-only repo: `kevinsillo/anvildb-<language>`
2. CI splits `wrappers/<language>/` and pushes to that repo
3. CI injects precompiled binaries into `lib/` before pushing
4. Register in the target package manager (Packagist, PyPI, npm, etc.)

## Example

A minimal Python wrapper showing the pattern:

```python
import ctypes, json

class AnvilDb:
    def __init__(self, path, key=None):
        self._lib = ctypes.CDLL("libanvildb.so")
        self._handle = self._lib.anvildb_open(path.encode(), key.encode() if key else None)

    def insert(self, collection, doc):
        result = self._lib.anvildb_insert(self._handle, collection.encode(), json.dumps(doc).encode())
        if not result:
            raise RuntimeError(self._get_error())
        parsed = json.loads(ctypes.string_at(result).decode())
        self._lib.anvildb_free_string(result)
        return parsed

    def close(self):
        self._lib.anvildb_close(self._handle)
```

A production wrapper should define proper `argtypes`/`restype` for all functions and handle all error cases.

## Process Protocol Reference

For wrappers using the process driver (`anvildb-server`), here is the JSON protocol:

### Request format

One JSON object per line on stdin:

```json
{"cmd": "<command>", "params": { ... }}
```

### Response format

One JSON object per line on stdout:

```json
{"ok": true, "data": <result>, "warnings": ["..."]}
{"ok": false, "error": "<message>", "error_code": 1200, "warnings": []}
```

### Commands

| Command | Params | Response `data` |
|---------|--------|-----------------|
| `open` | `path`, `encryption_key?` | `null` |
| `close` / `shutdown` | — | `null` |
| `create_collection` | `name` | `null` |
| `drop_collection` | `name` | `null` |
| `list_collections` | — | `["col1", ...]` |
| `insert` | `collection`, `document` (JSON string) | `{...doc with id...}` |
| `find_by_id` | `collection`, `id` | `{...doc...}` or `null` |
| `update` | `collection`, `id`, `document` (JSON string) | `null` |
| `delete` | `collection`, `id` | `null` |
| `bulk_insert` | `collection`, `documents` (JSON string) | `[...docs...]` |
| `patch` | `collection`, `id`, `document` (JSON string), `only_empty?` (bool) | `{...doc...}` |
| `upsert` | `collection`, `match` (JSON string), `document` (JSON string) | `{...doc...}` |
| `update_where` | `collection`, `filter` (JSON string), `document` (JSON string) | `5` (affected count) |
| `delete_where` | `collection`, `filter` (JSON string) | `3` (deleted count) |
| `query` | `spec` (JSON string) | `[...results...]` |
| `count` | `collection`, `filter?` (JSON string) | `42` |
| `create_index` | `collection`, `field`, `index_type?` | `null` |
| `drop_index` | `collection`, `field` | `null` |
| `set_schema` | `collection`, `schema` (JSON string) | `null` |
| `flush` | — | `null` |
| `flush_collection` | `collection` | `null` |
| `configure_buffer` | `max_docs`, `flush_interval_secs` | `null` |
| `encrypt` | `encryption_key` | `null` |
| `decrypt` | `encryption_key` | `null` |
| `clear_cache` | — | `null` |

### Notes

- `open` must be the first command after spawning the process
- `document`, `documents`, `spec`, `schema`, and `filter` params are JSON strings (double-encoded)
- The process exits after `close`, `shutdown`, or stdin EOF
- Logs go to stderr, responses only to stdout
- Always flush stdout after writing a command; the server flushes stdout after each response
