# API Reference (PHP)

[< Back to README](../README.md)

## AnvilDb (Main Facade)

```php
use AnvilDb\AnvilDb;
```

### `__construct(string $dataPath, ?string $encryptionKey = null)`

Opens the database engine. Creates the data directory if it doesn't exist. Pass a 64-character hex string to open an encrypted database.

```php
$db = new AnvilDb('/path/to/data');
$db = new AnvilDb('/path/to/data', 'aabbccdd...64chars...');
```

### `getDriverName(): string`

Returns the driver in use: `ffi` or `process`.

### `close(): void`

Flushes pending writes, closes the engine and frees resources; collections of this instance stop working. Otherwise it happens by itself once the instance and its collections are no longer used.

### `shutdown(): void`

Flushes all pending write buffers and closes the engine. The handle is no longer usable after this call.

### `flush(): void`

Flushes all pending buffered writes to disk across all collections.

### `configureBuffer(int $maxDocs = 100, int $flushIntervalSecs = 5): void`

Configures the write buffer. By default every write goes to disk immediately. With `$maxDocs > 1`, writes are batched until the per-collection threshold or the `$flushIntervalSecs` timer is reached; until then the database stays locked for other processes (see [Concurrency](#concurrency)).

```php
$db->configureBuffer(200, 10); // flush every 200 docs or 10 seconds
```

### `collection(string $name): Collection`

Returns a `Collection` instance for the given name. The collection must exist before operating on it.

### `createCollection(string $name, bool $ifNotExists = false): void`

Creates a new collection. Throws `AnvilDbException` on failure, also if it already exists unless `$ifNotExists` is `true`.

### `configureDurability(bool $fsync = true): void`

With `$fsync`, later writes wait until the data is on the device. See [durability](behavior.md#concurrency-and-durability).

### `dropCollection(string $name): void`

Drops a collection and deletes its data file.

### `listCollections(): array`

Returns an array of collection names.

### `sql(string $query, array $params = []): array`

Runs one SQL statement of the [supported subset](https://github.com/kevinsillo/anvildb/blob/main/docs/sql.md). `?` placeholders take `$params` in order. `SELECT` returns the rows; `INSERT` returns `['affected' => n, 'ids' => [...]]`; `UPDATE` and `DELETE` return `['affected' => n]` and need a `WHERE`. Throws with the reason if the statement is invalid or uses something outside the subset.

```php
$rows = $db->sql('SELECT name, age FROM users WHERE age >= ? ORDER BY name', [18]);
```

### `encrypt(string $key): void`

Encrypts an unencrypted database. Rewrites all collection files with AES-256-GCM. `$key` is a 64-character hex string (32 bytes).

### `decrypt(string $key): void`

Decrypts an encrypted database. Rewrites all files without encryption. Throws if `$key` is not the current one.

### `clearCache(): void`

Clears the internal LRU cache.

---

## Collection

```php
use AnvilDb\Collection\Collection;
```

### `insert(array $document): array`

Inserts a document. Auto-generates a UUID `id` if not provided. Returns the inserted document with `id`.

```php
$doc = $collection->insert(['name' => 'Alice', 'age' => 25]);
echo $doc['id']; // "550e8400-e29b-41d4-a716-446655440000"
```

### `bulkInsert(array $documents): array`

Inserts multiple documents. Returns array of inserted documents with IDs.

```php
$docs = $collection->bulkInsert([
    ['name' => 'Alice'],
    ['name' => 'Bob'],
]);
```

### `find(string $id): ?array`

Finds a document by ID. Returns `null` if not found.

### `update(string $id, array $data): bool`

Replaces the document with the given data (preserving the ID). Returns `true` on success.

### `delete(string $id): bool`

Deletes a document by ID. Returns `true` on success.

### `patch(string $id, array $fields, bool $onlyEmpty = false): array`

Sets the given fields and keeps the rest; returns the resulting document. With `$onlyEmpty`, only fields that are missing or `null` are filled. Atomic across processes.

### `upsert(array $match, array $fields = []): array`

Updates the document whose fields equal `$match`, merging `$fields`, or inserts one made of both. Throws if several documents match. Atomic across processes.

```php
$mails->upsert(['account' => 'a@b.com', 'uid' => 7], ['subject' => 'Hi']);
```

### `flush(): void`

Flushes pending buffered writes for this collection to disk.

### `join(string $collection, string $leftField, string $rightField, string $type = 'inner', ?string $prefix = null): QueryBuilder`

Starts a query chain with a join. Joined fields are prefixed (defaults to `{collection}_`).

```php
$collection->join('users', 'user_id', 'id', 'inner', 'user_')->get();
```

### `leftJoin(string $collection, string $leftField, string $rightField, ?string $prefix = null): QueryBuilder`

Shorthand for `join()` with `$type = 'left'`.

### `where(string $field, string $operator, mixed $value): QueryBuilder`

Starts a query chain with a filter condition.

### `orderBy(string $field, string $direction = 'asc'): QueryBuilder`

Starts a query chain with sorting.

### `getName(): string`

Returns the collection name.

### `all(): array`

Returns all documents in the collection.

### `count(): int`

Returns the total number of documents.

### `exportCsv(string $filePath, ?array $fields = null): int`

Exports the collection to a CSV file. Returns the number of exported documents. If `$fields` is null, uses every field found in any document.

### `importCsv(string $filePath): int`

Imports documents from a CSV file (first row = headers). Returns the number of imported documents. Inserts in batches of 1000. See [CSV](behavior.md#csv) for how cells are converted.

### `createIndex(string|array $field, string $type = 'hash'): void`

Creates an index. Types: `hash`, `unique`, `range`. A `unique` index may span several fields (`['agency', 'ref']`) and rejects duplicates; queries do not use indexes yet (see [limitations](behavior.md#limitations)).

### `dropIndex(string|array $field): void`

Drops an index, given the same field or fields used to create it.

### `setSchema(array $schema): void`

Sets a validation schema. Types: `string`, `int`, `float`, `bool`, `array`, `object`.

```php
$collection->setSchema([
    'name' => 'string',
    'age' => 'int',
]);
```

---

## QueryBuilder

```php
use AnvilDb\Query\QueryBuilder;
```

### `join(string $collection, string $leftField, string $rightField, string $type = 'inner', ?string $prefix = null): self`

Adds a join clause. Multiple joins can be chained. `$type` is `inner` or `left`. `$prefix` defaults to `{collection}_`.

```php
$qb->join('users', 'user_id', 'id', 'inner', 'u_')
    ->join('products', 'product_id', 'id', 'inner', 'p_')
    ->where('u_status', '=', 'active')
    ->get();
```

Filters, sorting, and pagination apply **after** all joins, so you can reference prefixed fields.

### `leftJoin(string $collection, string $leftField, string $rightField, ?string $prefix = null): self`

Shorthand for `join()` with `$type = 'left'`. Unmatched left rows are included without right-side fields.

### `where(string $field, string $operator, mixed $value): self`

Adds a filter. Chainable. Operators: `=`, `!=`, `>`, `<`, `>=`, `<=`, `contains`, `starts_with`, `ends_with`, `between`, `in`, `not_in`.

### `whereBetween(string $field, mixed $min, mixed $max): self`

Shorthand for `where($field, 'between', [$min, $max])`. Inclusive on both ends.

### `whereIn(string $field, array $values): self`

Matches documents where the field value is in the given array.

### `whereNotIn(string $field, array $values): self`

Matches documents where the field value is NOT in the given array.

### `sum(string $field, ?string $alias = null): self`
### `avg(string $field, ?string $alias = null): self`
### `min(string $field, ?string $alias = null): self`
### `max(string $field, ?string $alias = null): self`

Adds an aggregation. When any aggregation is present, `get()` returns a single result object with the computed values instead of document rows.

### `groupBy(string|array $fields, array $aggregations = []): self`

Groups results by the given field(s) and applies aggregations per group. Each aggregation is `['function' => '...', 'field' => '...', 'alias' => '...']`.

### `orderBy(string $field, string $direction = 'asc'): self`

Sets sort order. Direction: `asc` or `desc`.

### `limit(int $limit): self`

Limits the number of results.

### `offset(int $offset): self`

Skips the first N results.

### `get(): array`

Executes the query and returns matching documents.

### `update(array $data): int`

Updates all documents matching the current filters. Merges the given fields into each matching document (preserving `id` and other existing fields). Returns the number of documents updated.

Requires at least one filter — empty filters are rejected to prevent accidental mass updates.

```php
$affected = $collection->where('status', '=', 'inactive')
    ->update(['status' => 'archived']);
// $affected = 15

$affected = $collection->where('role', '=', 'guest')
    ->where('last_login', '<', '2025-01-01')
    ->update(['role' => 'inactive']);
```

### `delete(): int`

Deletes all documents matching the current filters. Returns the number of documents deleted.

Requires at least one filter — empty filters are rejected to prevent accidental mass deletes.

```php
$deleted = $collection->where('age', '<', 18)->delete();
// $deleted = 3
```

### `count(): int`

Returns the count of matching documents.

---

## Exceptions

### `AnvilDb\Exception\AnvilDbException`

Base exception for all database errors (validation failures, missing documents, etc.).

### `AnvilDb\Exception\FFIException`

Thrown when the FFI bridge fails to load (missing `.so`, FFI disabled, unsupported platform) or the database cannot be opened with it.

### `AnvilDb\Exception\ProcessException`

Thrown when `anvildb-server` cannot be started or stops responding.

## Error codes

Engine errors throw `AnvilDbException`, and `getCode()` identifies the cause. Constants: `COLLECTION_NOT_FOUND`, `COLLECTION_ALREADY_EXISTS`, `DOCUMENT_NOT_FOUND`, `DUPLICATE_KEY`, `VALIDATION`. All codes are listed in the [core documentation](https://github.com/kevinsillo/anvildb/blob/main/docs/error-codes.md).

## Concurrency

Several processes can use the same data directory. See [Behavior and limitations](behavior.md#concurrency-and-durability).

Each write rewrites the whole collection file, so single writes get slower as the collection grows. Prefer `bulkInsert()` and bulk updates, or enable buffering for loops of single writes.
