# Architecture

[< Back to index](index.md)

## Communication Modes

There is one way into the engine, the JSON [protocol](protocol.md) (`core/src/protocol.rs`), and two thin transports for it:

```
AnvilDb / Collection / QueryBuilder
              │
        AbstractDriver                  builds requests, reads responses
          /        \
    FFIDriver    ProcessDriver          transport only
        │              │
     ffi.rs      anvildb-server         transport only
          \        /
         protocol.rs ── Engine
```

- **FFI driver (default)**: in-process calls to `anvildb_call` ([C API](c-api.md))
- **Process driver (fallback)**: `anvildb-server` as a subprocess, one JSON message per line. It lives as long as the `AnvilDb` instance

### Driver Selection

`DriverFactory` selects the driver automatically:

1. If env var `ANVILDB_DRIVER=ffi` or `process` → use that driver explicitly
2. If `ext-ffi` is usable → `FFIDriver`
3. Otherwise → `ProcessDriver`

## Memory Management

In FFI mode, strings returned by the engine must be freed with `anvildb_free_string()`; `FFIDriver` does it. In process mode there is nothing to free on the PHP side.

## Engine Lifecycle

1. `anvildb_open(path, key)` — creates an `Engine`, discovers collections (lazy), boxed as `*mut Engine`
2. Every request goes through `anvildb_call(handle, request)`
3. `anvildb_close(handle)` — drops the engine, which flushes pending writes

## Lazy Loading

Collections are discovered on `open()` but not loaded from disk. Each one starts as `LazyCollection::Unloaded` and becomes `LazyCollection::Loaded` on first use, in `Store::refresh` (`core/src/store.rs`), which also reloads it when its files changed.

## Concurrency

Implemented in `core/src/store.rs`:

- **Between processes**: files are only modified while holding an exclusive lock on `data/.lock`
- **Freshness**: before using a collection, its files are compared with what was last loaded and re-read if they changed
- **Reads** take no lock: files are replaced atomically (temp file + rename)
- **Within a process**: `RwLock` around the collections map protects in-memory state

## Storage

Collections are stored as compressed binary files in `data/collections/{name}.anvil`. The codec pipeline:
- **Write**: NDJSON bytes → deflate compress → (optional) AES-256-GCM encrypt → disk
- **Read**: disk → (optional) decrypt → decompress → parse NDJSON → `Vec<Value>`

All writes are full rewrites via atomic temp file + rename. A `metadata.json` in the DB root tracks the format version, the encryption state and a value to recognize a wrong key.

Writes are handed to the operating system; with `configure_durability` they also wait for the device (`fsync`). Metadata and encryption changes always do.

## Write Buffer

The buffer (`core/src/buffer.rs`) tracks which collections have pending (unflushed) writes as a dirty set. By default (`max_docs = 1`) every operation is written immediately. With a higher threshold, documents are visible immediately to this engine, disk writes are batched, and the database lock is held until nothing is pending:

- **Threshold flush**: when a collection's dirty count reaches `max_docs` (default 1), it's rewritten synchronously
- **Timer flush**: a background thread rewrites all dirty collections every `flush_interval_secs` (default 5s)
- **Drop/shutdown**: the `Drop` impl stops the thread and flushes remaining dirty collections

Changing the encryption rewrites every file in two phases (`core/src/storage/rekey.rs`): new files are staged, then a `rekey.json` marker commits the change. Whoever finds the marker (on open or before writing) finishes the replacement.

## Compression + Encryption

The codec (`core/src/storage/codec.rs`) handles all data encoding/decoding:
- **Compression**: always active, using `miniz_oxide` (pure Rust deflate). Reduces file sizes 5-10x for typical JSON data.
- **Encryption**: opt-in AES-256-GCM via `aes-gcm` (pure Rust). Each file gets a unique 12-byte random nonce prepended to the ciphertext. Key is a 32-byte value passed as 64-char hex string in the protocol.

## Joins

The query engine (`core/src/query/engine.rs`) supports INNER and LEFT joins via hash join:

1. Build a `HashMap` on the right collection's join field — O(m)
2. Probe each left document against the map — O(1) per doc
3. Merge matched documents with prefixed field names
4. Apply filters, sort, limit/offset on the merged result set

Multiple joins are applied sequentially (left-to-right).

## Indexes

- **Hash**: `HashMap<String, Vec<usize>>` — equality lookups
- **Unique**: `HashMap<String, usize>` — equality with uniqueness enforcement
- **Range**: `BTreeMap<String, Vec<usize>>` — ordered lookups (>, <, >=, <=, between)

The query engine does not consult indexes yet: only unique constraints (single or composite) have an effect.

The declared indexes and schema are persisted in `data/collections/{collection}.def`. Index contents are rebuilt from the documents when the collection is loaded. A snapshot of each index is also written to `data/indexes/` when it is created, but it is not read back.
