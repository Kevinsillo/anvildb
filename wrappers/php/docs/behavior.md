# Behavior and limitations

What AnvilDB does and does not do.

- [Limitations](#limitations)
- [Collections and documents](#collections-and-documents)
- [Queries](#queries)
- [Schema and indexes](#schema-and-indexes)
- [Concurrency and durability](#concurrency-and-durability)
- [Drivers and deployment](#drivers-and-deployment)
- [CSV](#csv)
- [Storage](#storage)

## Limitations

| Area | Limitation |
|------|------------|
| Transactions | None: each operation is atomic on its own, but two operations (or two collections) cannot be committed together |
| Schema | No migrations or versioning. A schema checks types only; there are no required fields |
| Indexes | They enforce uniqueness but do not speed up queries: queries scan the collection |
| Writes | Each write rewrites the whole collection file |
| Memory | Collections are held entirely in memory, about 1 KB per document. There is no hard size limit |

Cost of a collection by size, measured with compression and no encryption (see [Scale and limits](https://github.com/Kevinsillo/anvildb#scale-and-limits)):

| Documents | Single insert | Filter query | Open and count | Memory |
|---:|---:|---:|---:|---:|
| 10,000 | 20ms | 3.6ms | 6ms | — |
| 100,000 | 212ms | 43ms | 55ms | ~105 MB |
| 1,000,000 | 2.0s | 510ms | 650ms | ~1 GB |

Bulk operations write the file once: load large amounts with `bulkInsert()`.

## Collections and documents

| Case | Behavior |
|------|----------|
| `createCollection()` on an existing collection | Throws (`COLLECTION_ALREADY_EXISTS`), unless called with `ifNotExists: true` |
| `collection('x')` for a missing collection | Returns a handle; the first operation on it throws (`COLLECTION_NOT_FOUND`) |
| Collection names | Cannot be empty, start with `.` or contain `/` or `\` |
| `find()` of a missing id | Returns `null` |
| A collection outliving its `AnvilDb` variable | Works: the database stays open while any of its collections is in use. `close()` stops them all |
| `update()`, `patch()`, `delete()` of a missing id | Throws (`DOCUMENT_NOT_FOUND`) |
| Documents | Associative arrays. A list such as `['a', 'b']` is rejected |
| `null` values | Stored and returned as `null` |
| Ids | Random UUID v4 unless you provide `id`. They are not sortable by time |
| Order without `orderBy` | Insertion order. Updating a document keeps its place |

## Queries

- `where('f', '=', null)` matches documents where `f` is `null` **or** absent. `where('f', '!=', null)` matches those with a value. To tell them apart use `where('f', 'exists', true)`, which matches documents that have the key even if its value is `null`, or `false` for those that lack it.
- String comparisons, `contains` included, are case-sensitive.
- An unknown operator, sort direction, join type or aggregation function throws.
- Joins match nothing on a `null` or missing field, as in SQL.
- With `groupBy`, sorting, `limit` and `offset` apply to the groups, which otherwise come in order of first appearance.
- A query with `limit` and no `orderBy` stops reading as soon as it has the page, so `limit(1)` returns at the first match. If few documents match it still reads the whole collection, and any sort, grouping or `distinct` has to read every match first.
- `<`, `>`, `between` compare number with number or string with string. Dates stored as ISO 8601 text (`2026-01-31T09:00:00`) therefore compare correctly.
- Fields may be nested paths, `where('address.city', '=', 'Lima')`. A key literally named `address.city` takes precedence. `contains` also checks whether an array holds a value.
- `starts_with` and `ends_with` match the beginning or end of a string.

## Schema and indexes

- Schema and index declarations are saved with the collection and apply to every process.
- A schema validates later writes, not documents already stored.
- A unique index does not constrain documents where the field is `null` or absent, as in SQL. In a composite index, one such field is enough.
- Values of different types do not collide (`1` and `"1"` are different keys).
- A unique index can span several fields: `createIndex(['account', 'mailbox', 'uid'], 'unique')`. Field names cannot contain commas.
- `createIndex(..., 'unique')` on data that already has duplicates throws and creates nothing.

## Concurrency and durability

- Several processes can use the same data directory.
- Writes are serialized with an exclusive lock on `<dataPath>/.lock`; a writer waits until it is free.
- Reads take no lock and see the latest data written to disk.
- `patch()`, `upsert()`, `bulkInsert()` and `where(...)->update()` are atomic. A `find()` followed by `update()` is not: another process can write in between, so prefer `patch()`.
- By default every write is handed to the operating system before the call returns: it survives a crash of PHP, but a power failure can lose or empty recently written files.
- `$db->configureDurability()` makes later writes wait for the device (`fsync`), so they survive a power failure too. It costs under a millisecond per write on an SSD with ext4; slower disks cost more. On Windows the file is synced but not its directory.
- Files are replaced atomically: a process killed mid-write leaves the previous version.
- With `configureBuffer($maxDocs > 1)`, writes are kept in memory until flushed. The lock is held meanwhile, and a killed process loses them. `close()`, `shutdown()` and normal script end flush.
- `encrypt()` and `decrypt()` are all or nothing: if the process dies midway, the next open finishes or discards the change.
- A bug in the engine is reported as an exception with code `1900`; close the database and open it again.
- The lock relies on the filesystem; network filesystems may not honor it.

## Drivers and deployment

| Driver | Needs |
|--------|-------|
| `ffi` | FFI extension. With the default `ffi.enable=preload` it works in CLI (cron included) and preloaded files; web requests need `ffi.enable=true` |
| `process` | `proc_open` not listed in `disable_functions`. Starts one `anvildb-server` per `AnvilDb` instance, which ends on `close()` or when the instance and its collections are no longer used |

- `ffi` is used when available, otherwise `process`, without notice. `getDriverName()` tells which one is in use.
- Environment variables: `ANVILDB_DRIVER` (`ffi` or `process`) forces a driver; `ANVILDB_LIB_PATH` and `ANVILDB_BIN_PATH` point to a library or server binary elsewhere.
- Binaries included: `x86_64-linux`, `aarch64-linux`, `x86_64-darwin`, `aarch64-darwin`, `x86_64-windows`.
- `anvildb-server` needs the execute bit. If your deployment drops it, the `process` driver fails naming the file; run `chmod +x lib/*/anvildb-server`.
- `lib/<platform>/anvildb` is an interactive SQL shell for a database directory (`lib/x86_64-linux/anvildb data`). The wrapper never starts it; see the [shell docs](https://github.com/Kevinsillo/anvildb/blob/main/docs/cli.md).
- Every user that writes to a database needs write permission on its directory and subdirectories.
- A wrong encryption key fails on open. Databases encrypted before 0.8 and holding no collections cannot tell.

## CSV

CSV has no types, so a round trip is not exact:

- `exportCsv()` writes every field found in any document; `null` and missing become an empty cell, and an empty string too.
- `importCsv()` turns JSON numbers, `true`, `false`, `null`, arrays and objects into values, even if they were exported from a string (`"41"` comes back as `41`). `007`, `+34600000000` and `id` stay text.

## Storage

| Path | Content |
|------|---------|
| `metadata.json` | Format version and whether the database is encrypted |
| `collections/<name>.anvil` | One JSON document per line, compressed with raw deflate, then AES-256-GCM if encrypted (12-byte nonce first) |
| `collections/<name>.def` | Schema and index declarations (JSON) |
| `indexes/` | Index snapshots, not read back. Removed when encryption changes |
| `.lock` | Write lock, always empty |

To inspect a database without PHP, use the [`anvildb` shell](https://github.com/Kevinsillo/anvildb/blob/main/docs/cli.md) (`lib/<platform>/anvildb data`). To read a single unencrypted collection file by hand:

```bash
python3 -c "import zlib,sys; print(zlib.decompress(open(sys.argv[1],'rb').read(), -15).decode())" data/collections/users.anvil
```

**Backups.** Copying a database in use is safe per file, since files are replaced atomically, but different collections may be captured at different moments. Stop writers for a consistent copy, and flush first if buffering.

**Versions.** While in 0.x, minor versions may contain breaking changes: see [Upgrading](upgrading.md). Older `.json` and `.ndjson` collections are converted on open.
