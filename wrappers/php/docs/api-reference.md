# API Reference (PHP)

[< Back to README](../README.md)

Complete reference of the public API of the PHP wrapper. For what the database does and does not do (concurrency, nulls, indexes, storage), see [Behavior and limitations](behavior.md).

## Contents

- [AnvilDb](#anvildb) — opens the database and manages collections
- [Collection](#collection-1) — documents, indexes, schema and CSV of one collection
- [QueryBuilder](#querybuilder) — filters, joins, aggregations and bulk changes
- [Exceptions](#exceptions)
- [Error codes](#error-codes)
- [Concurrency](#concurrency)

---

## AnvilDb

```php
use AnvilDb\AnvilDb;
```

The entry point. One instance is one open database.

| Group | Methods |
|-------|---------|
| Lifecycle | [`__construct`](#__construct), [`getDriverName`](#getdrivername), [`close`](#close), [`shutdown`](#shutdown) |
| Collections | [`collection`](#collection), [`createCollection`](#createcollection), [`dropCollection`](#dropcollection), [`listCollections`](#listcollections) |
| SQL | [`sql`](#sql) |
| Writing | [`configureBuffer`](#configurebuffer), [`configureDurability`](#configuredurability), [`flush`](#flush) |
| Security and memory | [`encrypt`](#encrypt), [`decrypt`](#decrypt), [`clearCache`](#clearcache) |

### `__construct`

```php
new AnvilDb(string $dataPath, ?string $encryptionKey = null)
```

Opens the database engine and creates the data directory if it does not exist.

| Parameter | Type | Description |
|-----------|------|-------------|
| `$dataPath` | `string` | Data directory |
| `$encryptionKey` | `?string` | 64 hex characters (32 bytes) to open an encrypted database |

```php
$db = new AnvilDb('/path/to/data');
$db = new AnvilDb('/path/to/data', 'aabbccdd...64chars...');
```

### `getDriverName`

```php
getDriverName(): string
```

Returns the driver in use: `ffi` or `process`.

### `close`

```php
close(): void
```

Flushes pending writes, closes the engine and frees resources. Collections of this instance stop working. It also happens by itself once the instance and its collections are no longer used.

### `shutdown`

```php
shutdown(): void
```

Flushes all pending write buffers and closes the engine. The handle is not usable afterwards.

### `collection`

```php
collection(string $name): Collection
```

Returns the [`Collection`](#collection-1) with that name. The collection must exist before you operate on it.

### `createCollection`

```php
createCollection(string $name, bool $ifNotExists = false): void
```

Creates a collection. Throws `AnvilDbException` on failure, including when it already exists, unless `$ifNotExists` is `true`.

### `dropCollection`

```php
dropCollection(string $name): void
```

Drops a collection and deletes its data file.

### `listCollections`

```php
listCollections(): array
```

Returns the collection names.

### `sql`

```php
sql(string $query, array $params = []): array
```

Runs one SQL statement of the [supported subset](https://github.com/kevinsillo/anvildb/blob/main/docs/sql.md). `?` placeholders take `$params` in order.

| Statement | Returns |
|-----------|---------|
| `SELECT` | The rows |
| `INSERT` | `['affected' => n, 'ids' => [...]]` |
| `UPDATE`, `DELETE` | `['affected' => n]`; both need a `WHERE` |

Throws with the reason if the statement is invalid or uses something outside the subset.

```php
$rows = $db->sql('SELECT name, age FROM users WHERE age >= ? ORDER BY name', [18]);
```

### `configureBuffer`

```php
configureBuffer(int $maxDocs = 100, int $flushIntervalSecs = 5): void
```

By default every write goes to disk immediately. With `$maxDocs > 1`, writes are batched until the per-collection threshold or the timer is reached. Until then the database stays locked for other processes (see [Concurrency](#concurrency)).

| Parameter | Description |
|-----------|-------------|
| `$maxDocs` | Documents per collection that trigger a flush |
| `$flushIntervalSecs` | Seconds after which pending writes are flushed |

```php
$db->configureBuffer(200, 10); // flush every 200 docs or 10 seconds
```

### `configureDurability`

```php
configureDurability(bool $fsync = true): void
```

With `$fsync`, later writes wait until the data is on the device. See [durability](behavior.md#concurrency-and-durability).

### `flush`

```php
flush(): void
```

Writes every pending buffered write, of all collections, to disk.

### `encrypt`

```php
encrypt(string $key): void
```

Encrypts an unencrypted database by rewriting all collection files with AES-256-GCM. `$key` is 64 hex characters (32 bytes).

### `decrypt`

```php
decrypt(string $key): void
```

Decrypts an encrypted database by rewriting all files without encryption. Throws if `$key` is not the current one.

### `clearCache`

```php
clearCache(): void
```

Clears the internal LRU cache.

---

## Collection

```php
use AnvilDb\Collection\Collection;
```

Obtained with [`AnvilDb::collection()`](#collection).

| Group | Methods |
|-------|---------|
| Documents | [`insert`](#insert), [`bulkInsert`](#bulkinsert), [`find`](#find), [`update`](#update), [`patch`](#patch), [`upsert`](#upsert), [`delete`](#delete), [`all`](#all), [`count`](#count) |
| Start a query | [`where`](#query-shortcuts), [`whereBetween`](#query-shortcuts), [`whereIn`](#query-shortcuts), [`whereNotIn`](#query-shortcuts), [`join`](#query-shortcuts), [`leftJoin`](#query-shortcuts), [`sum`](#query-shortcuts), [`avg`](#query-shortcuts), [`min`](#query-shortcuts), [`max`](#query-shortcuts), [`groupBy`](#query-shortcuts), [`orderBy`](#query-shortcuts), [`select`](#query-shortcuts), [`distinct`](#query-shortcuts) |
| Structure | [`createIndex`](#createindex), [`dropIndex`](#dropindex), [`setSchema`](#setschema) |
| CSV | [`exportCsv`](#exportcsv), [`importCsv`](#importcsv) |
| Other | [`getName`](#getname), [`flush`](#flush-1) |

### `insert`

```php
insert(array $document): array
```

Inserts a document. A UUID `id` is generated if you do not give one. Returns the inserted document, with its `id`.

```php
$doc = $collection->insert(['name' => 'Alice', 'age' => 25]);
echo $doc['id']; // "550e8400-e29b-41d4-a716-446655440000"
```

### `bulkInsert`

```php
bulkInsert(array $documents): array
```

Inserts several documents in one operation. Returns them with their IDs.

```php
$docs = $collection->bulkInsert([
    ['name' => 'Alice'],
    ['name' => 'Bob'],
]);
```

### `find`

```php
find(string $id): ?array
```

Returns the document with that ID, or `null` if there is none.

### `update`

```php
update(string $id, array $data): bool
```

Replaces the document with `$data`, keeping its ID. Returns `true` on success. To change only some fields use [`patch`](#patch).

### `patch`

```php
patch(string $id, array $fields, bool $onlyEmpty = false): array
```

Sets the given fields and keeps the rest. Returns the resulting document. With `$onlyEmpty`, only fields that are missing or `null` are filled. Atomic across processes.

### `upsert`

```php
upsert(array $match, array $fields = []): array
```

Updates the document whose fields equal `$match`, merging `$fields`, or inserts one made of both. Throws if several documents match. Atomic across processes.

```php
$mails->upsert(['account' => 'a@b.com', 'uid' => 7], ['subject' => 'Hi']);
```

### `delete`

```php
delete(string $id): bool
```

Deletes the document with that ID. Returns `true` on success.

### `all`

```php
all(): array
```

Returns every document of the collection.

### `count`

```php
count(): int
```

Returns the number of documents.

### Query shortcuts

`where`, `whereBetween`, `whereIn`, `whereNotIn`, `join`, `leftJoin`, `sum`, `avg`, `min`, `max`, `groupBy`, `orderBy`, `select` and `distinct` start a [`QueryBuilder`](#querybuilder) on this collection and take the same arguments as the methods of that name there.

```php
$collection->where('age', '>=', 18)->orderBy('name')->limit(10)->get();
$collection->join('users', 'user_id', 'id', 'inner', 'user_')->get();
```

### `createIndex`

```php
createIndex(string|array $field, string $type = 'hash'): void
```

| Parameter | Description |
|-----------|-------------|
| `$field` | A field, or a list of fields for a composite `unique` index (`['agency', 'ref']`) |
| `$type` | `hash`, `unique` or `range` |

A `unique` index rejects duplicates. Queries do not use indexes yet (see [limitations](behavior.md#limitations)).

### `dropIndex`

```php
dropIndex(string|array $field): void
```

Drops an index, given the same field or fields used to create it.

### `setSchema`

```php
setSchema(array $schema): void
```

Sets a validation schema. Types: `string`, `int`, `float`, `bool`, `array`, `object`.

```php
$collection->setSchema([
    'name' => 'string',
    'age'  => 'int',
]);
```

### `exportCsv`

```php
exportCsv(string $filePath, ?array $fields = null): int
```

Exports the collection to a CSV file and returns the number of documents written. If `$fields` is `null`, every field found in any document is used.

### `importCsv`

```php
importCsv(string $filePath): int
```

Imports documents from a CSV file, where the first row holds the headers. Returns the number of imported documents. It inserts in batches of 1000. See [CSV](behavior.md#csv) for how cells are converted.

### `getName`

```php
getName(): string
```

Returns the collection name.

### `flush`

```php
flush(): void
```

Writes the pending buffered writes of this collection to disk.

---

## QueryBuilder

```php
use AnvilDb\Query\QueryBuilder;
```

A chainable query. Every method that builds the query returns the same builder; [`get`](#get), [`count`](#count-1), [`update`](#update-1) and [`delete`](#delete-1) run it.

| Group | Methods |
|-------|---------|
| Filters | [`where`](#where), [`whereBetween`](#wherebetween), [`whereIn`](#wherein), [`whereNotIn`](#wherenotin) |
| Joins | [`join`](#join), [`leftJoin`](#leftjoin) |
| Aggregations | [`sum`, `avg`, `min`, `max`](#sum-avg-min-max), [`groupBy`](#groupby) |
| Shape of the result | [`select`](#select), [`distinct`](#distinct) |
| Order and paging | [`orderBy`](#orderby), [`limit`](#limit), [`offset`](#offset) |
| Run | [`get`](#get), [`first`](#first), [`exists`](#exists), [`count`](#count-1), [`update`](#update-1), [`delete`](#delete-1) |

### `where`

```php
where(string $field, string $operator, mixed $value): self
```

Adds a filter. Filters added one after another must all match.

| Operator | Matches |
|----------|---------|
| `=`, `!=` | Equal, not equal |
| `>`, `<`, `>=`, `<=` | Comparison |
| `contains` | The field contains the value |
| `starts_with`, `ends_with` | The field starts or ends with the value |
| `between` | Within `[min, max]`, inclusive |
| `in`, `not_in` | The field is, or is not, one of the values in the array |
| `exists` | With `true`, the document has the field (even if it is `null`); with `false`, it does not |

### `whereBetween`

```php
whereBetween(string $field, mixed $min, mixed $max): self
```

Shorthand for `where($field, 'between', [$min, $max])`. Inclusive at both ends.

### `whereIn`

```php
whereIn(string $field, array $values): self
```

The field value is in the array.

### `whereNotIn`

```php
whereNotIn(string $field, array $values): self
```

The field value is not in the array.

### `join`

```php
join(string $collection, string $leftField, string $rightField, string $type = 'inner', ?string $prefix = null): self
```

Adds a join. Several joins can be chained.

| Parameter | Description |
|-----------|-------------|
| `$collection` | Collection to join |
| `$leftField` | Field of the current collection |
| `$rightField` | Field of the joined collection |
| `$type` | `inner` or `left` |
| `$prefix` | Prefix of the joined fields. Defaults to `{collection}_` |

```php
$qb->join('users', 'user_id', 'id', 'inner', 'u_')
    ->join('products', 'product_id', 'id', 'inner', 'p_')
    ->where('u_status', '=', 'active')
    ->get();
```

Filters, sorting and paging apply **after** all joins, so you can reference prefixed fields.

### `leftJoin`

```php
leftJoin(string $collection, string $leftField, string $rightField, ?string $prefix = null): self
```

Shorthand for `join()` with `$type = 'left'`. Unmatched left rows are kept, without right-side fields.

### `sum`, `avg`, `min`, `max`

```php
sum(string $field, ?string $alias = null): self
avg(string $field, ?string $alias = null): self
min(string $field, ?string $alias = null): self
max(string $field, ?string $alias = null): self
```

Adds an aggregation. With any aggregation present, `get()` returns a single result object with the computed values instead of document rows.

### `groupBy`

```php
groupBy(string|array $fields, array $aggregations = []): self
```

Groups the results by one or more fields and applies the aggregations to each group. Each aggregation is `['function' => '...', 'field' => '...', 'alias' => '...']`.

### `orderBy`

```php
orderBy(string $field, string $direction = 'asc'): self
```

Sets the sort order. Direction: `asc` or `desc`.

### `select`

```php
select(array $fields): self
```

Keeps only some fields in each result. Each item is a field name (dot notation reaches nested fields) or `['field' => 'address.city', 'as' => 'city']` to rename it. A field a document lacks comes out `null`. It cannot be combined with aggregations or `groupBy()`.

```php
$collection->select(['name', ['field' => 'address.city', 'as' => 'city']])->get();
```

### `distinct`

```php
distinct(): self
```

Removes repeated rows from the result, keeping the first of each, before `offset()` and `limit()` apply. Use it with `select()`: without it every document is compared whole, and each one has its own `id`. A missing field equals `null`, and `30` equals `30.0`. It cannot be combined with aggregations or `groupBy()`.

```php
$roles = $collection->select(['role'])->distinct()->orderBy('role')->get();
```

### `limit`

```php
limit(int $limit): self
```

Limits the number of results.

### `offset`

```php
offset(int $offset): self
```

Skips the first N results.

### `get`

```php
get(): array
```

Runs the query and returns the matching documents.

### `first`

```php
first(): ?array
```

Returns the first matching document, or `null` if there is none. It stops reading at the first match, unless the query is sorted, grouped or `distinct`.

```php
$admin = $collection->where('role', '=', 'admin')->first();
```

### `exists`

```php
exists(): bool
```

Whether any document matches. Like `first()`, it stops at the first match.

```php
if ($collection->where('email', '=', $email)->exists()) { /* ... */ }
```

### `count`

```php
count(): int
```

Returns the number of matching documents.

### `update`

```php
update(array $data): int
```

Merges `$data` into every document that matches the filters, keeping `id` and the other fields. Returns the number of updated documents. It needs at least one filter: an empty query is rejected to prevent accidental mass updates.

```php
$affected = $collection->where('status', '=', 'inactive')
    ->update(['status' => 'archived']);
// $affected = 15

$affected = $collection->where('role', '=', 'guest')
    ->where('last_login', '<', '2025-01-01')
    ->update(['role' => 'inactive']);
```

### `delete`

```php
delete(): int
```

Deletes every document that matches the filters and returns how many. It needs at least one filter, for the same reason as `update()`.

```php
$deleted = $collection->where('age', '<', 18)->delete();
// $deleted = 3
```

---

## Exceptions

| Class | Thrown when |
|-------|-------------|
| `AnvilDb\Exception\AnvilDbException` | Base class of every database error: validation failures, missing documents, and so on |
| `AnvilDb\Exception\FFIException` | The FFI bridge cannot load (missing `.so`, FFI disabled, unsupported platform) or the database cannot be opened with it |
| `AnvilDb\Exception\ProcessException` | `anvildb-server` cannot be started, is not executable, or stops responding |

## Error codes

Engine errors throw `AnvilDbException`, and `getCode()` tells the cause.

| Constant | Code |
|----------|-----:|
| `COLLECTION_NOT_FOUND` | 1200 |
| `COLLECTION_ALREADY_EXISTS` | 1201 |
| `DOCUMENT_NOT_FOUND` | 1300 |
| `DUPLICATE_KEY` | 1301 |
| `VALIDATION` | 1400 |

All codes are listed in the [core documentation](https://github.com/kevinsillo/anvildb/blob/main/docs/error-codes.md).

## Concurrency

Several processes can use the same data directory. See [Behavior and limitations](behavior.md#concurrency-and-durability).

Each write rewrites the whole collection file, so single writes get slower as the collection grows. Prefer `bulkInsert()` and bulk updates, or enable buffering for loops of single writes.
