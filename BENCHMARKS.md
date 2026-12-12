# Benchmarks

Performance evolution of AnvilDB across versions.

Run benchmarks yourself:

```bash
php benchmarks/benchmark.php 10000
```

---

## v0.12.0 — `exists`, `distinct` and early stop at `limit`

> 2026-12-12 | PHP 8.4.28 | Rust stable | Linux x86_64 | 10,000 records | FFI driver | median of 7 runs, v0.11.0 and v0.12.0 alternated

**CRUD**

| Operation | v0.11.0 | v0.12.0 |
|---|---:|---:|
| Bulk insert (10x1000) | 134ms | 134ms |
| Read all (10k docs) | 14.1ms | 14.3ms |

**Queries**

| Operation | v0.11.0 | v0.12.0 |
|---|---:|---:|
| Filter (`=` admin) | 4.4ms | 4.4ms |
| Filter + sort + limit(100) | 3.1ms | 3.0ms |
| whereBetween(age, 30, 50) | 3.6ms | 3.5ms |
| whereIn(role, 2 values) | 6.5ms | 6.6ms |
| Count with filter | 0.3ms | 0.3ms |

**Aggregations**

| Operation | v0.11.0 | v0.12.0 |
|---|---:|---:|
| sum + avg + min + max | 3.5ms | 3.4ms |
| group_by(role) + count + avg | 5.6ms | 5.7ms |

Nothing above changes beyond the noise of the measurement, as expected: a query without `limit`, or with a sort, grouping or `distinct`, takes the same path as before. A first run of both versions one after the other showed everything 3-9% slower in the second, including bulk inserts, which this version does not touch, so the machine drifts between runs; hence the alternation.

**Queries with `limit` and no sort** (100,000 documents, a different filter in each run so the result cache does not answer)

| Operation | v0.11.0 | v0.12.0 |
|---|---:|---:|
| Filter (`=` admin, 25,000 match) + limit(1) | 16.6ms | 0.09ms |
| Filter (`=` admin) + limit(100) | 16.5ms | 0.16ms |
| Filter matching nothing + limit(1) | 9.4ms | 10.2ms |
| Filter (`=` admin), no limit | 32.0ms | 32.1ms |

The query stops reading once it has the page. When few documents match, it still reads the whole collection.

### Changes

- `exists` operator: the document has the field, even holding `null`
- `distinct` in queries, and `SELECT DISTINCT` in SQL
- Queries with `limit` and no sort stop at the end of the page
- PHP: `select()`, `distinct()`, `first()` and `exists()` in the query builder

---

## v0.11.0 — OR/NOT conditions, SQL and the `anvildb` shell

> 2026-12-12 | PHP 8.4.28 | Rust stable | Linux x86_64 | 10,000 records | FFI driver | median of 5 runs

**CRUD**

| Operation | Time | Throughput |
|---|---:|---|
| Bulk insert (10x1000) | 131ms | ~76k docs/s |
| Read all (10k docs) | 14ms | ~714k docs/s |

**Queries**

| Operation | Time | Results |
|---|---:|---|
| Filter (`=` admin) | 3.9ms | 2,500 |
| Filter + sort + limit(100) | 2.8ms | 100 |
| whereBetween(age, 30, 50) | 3.4ms | 2,625 |
| whereIn(role, 2 values) | 6.4ms | 5,000 |
| Count with filter | 0.2ms | 6,666 |

**Aggregations**

| Operation | Time |
|---|---:|
| sum + avg + min + max | 3.0ms |
| group_by(role) + count + avg | 5.2ms |

Same machine and settings as v0.8.0, which was measured again in the same session: no operation differs by more than the noise of the measurement (about 0.2ms). Nothing in these versions was meant to change speed.

### Changes

- Conditions with `or`/`and`/`not`, nested field paths, `select`, multi-key `order_by`, `starts_with`/`ends_with`
- `sql` command: `SELECT`, `INSERT`, `UPDATE` and `DELETE` translated to the same queries as above
- `anvildb` shell, and the `describe` command
- Binary size grew because of the SQL parser: `libanvildb.so` 1.1 MB to 4.3 MB, `anvildb-server` 1.1 MB to 3.6 MB

---

## v0.8.0 — Multi-process integrity, single JSON protocol

> 2026-12-11 | PHP 8.4.28 | Rust stable | Linux x86_64 | 10,000 records | FFI driver | median of 5 runs

**CRUD**

| Operation | Time | Throughput |
|---|---:|---|
| Bulk insert (10x1000) | 132ms | ~76k docs/s |
| Read all (10k docs) | 14ms | ~714k docs/s |

**Queries**

| Operation | Time | Results |
|---|---:|---|
| Filter (`=` admin) | 4.0ms | 2,500 |
| Filter + sort + limit(100) | 2.7ms | 100 |
| whereBetween(age, 30, 50) | 3.3ms | 2,625 |
| whereIn(role, 2 values) | 6.4ms | 5,000 |
| Count with filter | 0.2ms | 6,666 |

**Aggregations**

| Operation | Time |
|---|---:|
| sum + avg + min + max | 3.0ms |
| group_by(role) + count + avg | 5.3ms |

Includes compression and atomic writes; no encryption, schema or `fsync`. The machine and PHP version differ from earlier entries, so do not read the difference as a speed-up of the engine.

### Changes

- Every write is on disk when the call returns; buffering is opt-in. A single insert into 10,000 documents takes about 18ms
- The C API and `anvildb-server` share one JSON protocol
- Queries never used indexes, so the range index figures of earlier entries only measured a scan

---

## v0.4.0 — New operators, aggregations, range indexes, CSV

> 2026-03-16 | PHP 8.4.18 | Rust stable | Linux x86_64 | 10,000 records

**CRUD**

| Operation | Time | Throughput |
|---|---:|---|
| Bulk insert (10x1000) | 214ms | ~47k docs/s |
| Read all (10k docs) | 22ms | ~448k docs/s |

**Queries**

| Operation | Time | Results |
|---|---:|---|
| Filter (`=` admin) | 4.6ms | 2,500 |
| Filter + sort + limit(100) | 3.6ms | 100 |
| whereBetween(age, 30, 50) | 5.1ms | 2,625 |
| whereIn(role, 2 values) | 9.2ms | 5,000 |
| whereRegex(name, pattern) | 71.6ms | 100 |
| Count with filter | 0.4ms | 6,666 |

**Aggregations**

| Operation | Time |
|---|---:|
| sum + avg + min + max | 4.1ms |
| group_by(role) + count + avg | 7.9ms |

**Indexes**

| Operation | Time |
|---|---:|
| Create range index | 5.4ms |
| whereBetween with range index | 4.6ms |

All operations include compression, atomic writes, schema validation, and index enforcement.

### Changes

- New query operators: `between`, `in`, `not_in`
- Aggregations: `sum`, `avg`, `min`, `max`, `count` with optional `group_by`
- Range indexes (`BTreeMap`) for ordered lookups on `>`, `<`, `>=`, `<=`, `between`
- CSV export/import
- Updates and deletes now buffered (mark dirty + background flush)

---

## v0.3.0 — Compression, encryption, joins, lazy loading

> 2026-03-16 | PHP 8.4.18 | Rust stable | Linux x86_64 | 10,000 records

| Operation | Time | Throughput | vs v0.2.0 |
|---|---:|---|---|
| Bulk insert (10x1000) | 199ms | ~50k docs/s | ~same |
| Read all (10k docs) | 23ms | ~441k docs/s | **5.4x faster** |
| Filter (`=` admin) | 4.3ms | — | **7.9x faster** |
| Filter + sort + limit | 3.4ms | — | **4.6x faster** |
| Count with filter | 0.2ms | — | **9x faster** |

All operations include compression, atomic writes, schema validation, and index enforcement.

### Changes

- Deflate compression on all collection and index files (`.anvil` format)
- Optional AES-256-GCM encryption at rest
- INNER and LEFT joins across collections (hash join)
- Lazy loading — collections loaded on first access, not at startup
- Write buffer simplified to dirty-set tracking with full rewrite on flush
- FFI functions moved from `lib.rs` to `ffi.rs`

### Impact

- **Read/query performance dramatically improved** — lazy loading + compressed format means less I/O
- Insert throughput maintained despite switching from append to full rewrite (compression reduces file size)

---

## v0.2.0 — NDJSON append-only storage

> 2026-03-15 | PHP 8.4.18 | Rust stable | Linux x86_64 | 10,000 records

| Operation | Time | Throughput | vs v0.1.0 |
|---|---:|---|---|
| Bulk insert (10x1000) | 222ms | ~45k docs/s | **4.9x faster** |
| Read all (10k docs) | 125ms | ~80k docs/s | ~same |
| Filter (`=` admin) | 34ms | — | ~same |
| Filter + sort + limit | 16ms | — | ~same |
| Count with filter | 1.8ms | — | ~same |

All operations include atomic writes, compression, schema validation, and index enforcement.

### Changes

- Storage migrated from JSON array to NDJSON (one JSON object per line)
- Inserts use `append` mode — O(1) per document instead of O(n) full rewrite
- Automatic migration from legacy format on first open

### Impact

- **Bulk insert 4.9x faster** (1085ms → 222ms)
- Read/query performance unchanged (expected — reads still parse full file)

---

## v0.1.0 — JSON array storage + atomic read-modify-write

> 2026-03-15 | PHP 8.4.18 | Rust stable | Linux x86_64 | 10,000 records

| Operation | Time | Throughput |
|---|---:|---|
| Bulk insert (10x1000) | 1085ms | ~9k docs/s |
| Read all (10k docs) | 123ms | ~81k docs/s |
| Filter (`=` admin) | 33ms | — |
| Filter + sort + limit | 14ms | — |
| Count with filter | 1.5ms | — |

### Notes

- Every write operation uses atomic read-modify-write (exclusive file lock + temp file + rename), re-reading and re-writing the entire JSON array per batch
- This guarantees multi-process safety at the cost of write throughput
- Write performance was the main bottleneck, addressed in v0.2.0 with NDJSON
