# Architecture

[< Back to index](index.md)

## Communication Modes

The PHP wrapper supports two communication modes with the Rust core, selected automatically:

### FFI Driver (default)

Direct in-process calls via PHP's FFI extension. Data crosses the boundary as:
- **JSON strings** for documents and query results
- **Opaque pointer** (`void*`) for the engine handle
- **`int32_t`/`int64_t`** for status codes and counts

The C API is defined in `wrappers/php/src/FFI/anvildb.h`, with Rust implementations in `core/src/ffi.rs`. See the full function list in the [C API Reference](c-api.md).

### Process Driver (fallback)

When `ext-ffi` is not available, the wrapper spawns `anvildb-server` as a long-running subprocess and communicates via stdin/stdout using a JSON line-delimited protocol:

```
PHP (ProcessDriver)          anvildb-server
     │                            │
     │── {"cmd":"insert",...}\n ──>│
     │<── {"ok":true,"data":...}──│
     │                            │
```

Each command is a single JSON line on stdin; each response is a single JSON line on stdout. The process stays alive for the lifetime of the `AnvilDb` instance and is terminated on `close()`/`shutdown()` or `__destruct()`.

### Driver Selection

`DriverFactory` selects the driver automatically:

1. If env var `ANVILDB_DRIVER=ffi` or `process` → use that driver explicitly
2. If `ext-ffi` is loaded → `FFIDriver`
3. Otherwise → `ProcessDriver`

### Driver Architecture

```
AnvilDb / Collection / QueryBuilder
              │
        DriverInterface
          /        \
    FFIDriver    ProcessDriver
        │              │
    Bridge.php    anvildb-server (stdin/stdout)
        │              │
    libanvildb.so   Rust Engine
```

## Memory Management

In FFI mode, Rust-allocated strings returned to PHP must be freed with `anvildb_free_string()`. The `FFIDriver` handles this automatically. On PHP 8.4+, FFI may return native PHP strings instead of `CData` pointers — the driver handles both cases.

In Process mode, memory management is handled entirely by the server process — no manual cleanup needed on the PHP side.

## Engine Lifecycle

1. `anvildb_open(path, key)` — creates an `Engine` instance, discovers collections (lazy), boxed as `*mut Engine`
2. All operations receive the engine handle
3. `anvildb_close(handle)` — reconstructs the `Box<Engine>` and drops it
4. `anvildb_shutdown(handle)` — flushes all write buffers before close (via `Drop`)

## Lazy Loading

Collections are discovered on `open()` but not loaded from disk. Each collection starts as `LazyCollection::Unloaded` and transitions to `LazyCollection::Loaded` on first access via `ensure_loaded()`. This uses a double-check locking pattern: read lock to check, write lock to load.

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

All writes are full rewrites via atomic temp file + rename. A `metadata.json` in the DB root tracks the format version and encryption state.

## Write Buffer

The buffer (`core/src/buffer.rs`) tracks which collections have pending (unflushed) writes as a dirty set. By default (`max_docs = 1`) every operation is written immediately. With a higher threshold, documents are visible immediately to this engine, disk writes are batched, and the database lock is held until nothing is pending:

- **Threshold flush**: when a collection's dirty count reaches `max_docs` (default 1), it's rewritten synchronously
- **Timer flush**: a background thread rewrites all dirty collections every `flush_interval_secs` (default 5s)
- **Drop/shutdown**: the `Drop` impl stops the thread and flushes remaining dirty collections

## Compression + Encryption

The codec (`core/src/storage/codec.rs`) handles all data encoding/decoding:
- **Compression**: always active, using `miniz_oxide` (pure Rust deflate). Reduces file sizes 5-10x for typical JSON data.
- **Encryption**: opt-in AES-256-GCM via `aes-gcm` (pure Rust). Each file gets a unique 12-byte random nonce prepended to the ciphertext. Key is a 32-byte value passed as 64-char hex string through the FFI boundary.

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
