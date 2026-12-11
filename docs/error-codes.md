# Error Codes

[< Back to index](index.md)

A failed command is answered with `{"ok": false, "error": "...", "error_code": n}` (see [Protocol](protocol.md)). In PHP they reach you as `AnvilDbException`, with the code in `getCode()`.

## Error code ranges

| Range | Category | Description |
|-------|----------|-------------|
| `1000` | IO | Filesystem read/write errors |
| `1100` | JSON | Serialization or deserialization failures |
| `1200–1201` | Collection | Collection-level errors |
| `1300–1301` | Document | Document-level errors |
| `1400` | Validation | Schema validation failures |
| `1500` | Query | Malformed query specification |
| `1600` | Lock | Internal concurrency errors |
| `1700–1702` | Encryption | Encryption and decryption errors |
| `1800` | Argument | Invalid argument passed to the engine |
| `1900` | Internal | A bug in the engine |

## Error codes in detail

### IO errors — `1000`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1000` | `Io` | `IO error: {details}` | Any command that reads/writes disk: `open`, `flush`, `flush_collection`, `create_collection`, `drop_collection`, `encrypt`, `decrypt`, `create_index`, `insert`, `bulk_insert` |

### JSON errors — `1100`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1100` | `Json` | `JSON error: {details}` | `bulk_insert` (`documents` is not an array); a corrupt collection or definition file |

### Collection errors — `1200–1201`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1200` | `CollectionNotFound` | `Collection not found: {name}` | Every command on a collection except `create_collection` |
| `1201` | `CollectionAlreadyExists` | `Collection already exists: {name}` | `create_collection` |

### Document errors — `1300–1301`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1300` | `DocumentNotFound` | `Document not found: {id}` | `update`, `patch`, `delete` (`find_by_id` answers `null` instead) |
| `1301` | `DuplicateKey` | `Duplicate key on field '{field}': {value}` | `insert`, `bulk_insert`, `update`, `patch`, `upsert`, `update_where`, `create_index` (on data with duplicates) |

### Validation errors — `1400`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1400` | `ValidationError` | `Validation error: {details}` | `insert`, `bulk_insert`, `update`, `patch`, `upsert`, `update_where` (document is not an object or breaks the schema), `set_schema` |

### Query errors — `1500`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1500` | `InvalidQuery` | `Invalid query: {details}` | `query`, `count`, `upsert`, `update_where`, `delete_where` |

### Lock errors — `1600`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1600` | `LockError` | `Lock error: {details}` | Any command (internal `RwLock`/`Mutex` poisoning — should not happen under normal conditions) |

### Encryption errors — `1700–1702`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1700` | `EncryptionRequired` | `Database is encrypted — encryption key required` | `open`, and writes after another process encrypted the database |
| `1701` | `EncryptionError` | `Encryption error: {details}` | `encrypt` (e.g. already encrypted) |
| `1702` | `DecryptionFailed` | `Decryption failed: {details}` | `open` (wrong key), `decrypt` (not the current key), writes after another process changed the key |

### Argument errors — `1800`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1800` | `InvalidArgument` | `Invalid argument: {details}` | Malformed request, unknown command or param, malformed key (`open`, `encrypt`, `decrypt`), invalid collection or index names, unknown index type, `configure_buffer` below 1 |

### Internal errors — `1900`

| Code | Error | Message format | Triggered by |
|------|-------|----------------|--------------|
| `1900` | `Internal` | `Internal error, close and reopen the database: {details}` | A panic inside the engine, reported instead of killing the host process |

## Usage example (PHP)

```php
try {
    $users->insert(['email' => 'a@example.com']);
} catch (AnvilDbException $e) {
    if ($e->getCode() !== AnvilDbException::DUPLICATE_KEY) {
        throw $e;
    }
}
```

## Warnings

Warnings are non-fatal messages. They arrive in the `warnings` array of a response and do not change its outcome.

Current warning conditions:

| Warning | Condition |
|---------|-----------|
| `Encryption key provided but database is not encrypted` | A database created without encryption was opened with a key; the warning comes with the first command |
