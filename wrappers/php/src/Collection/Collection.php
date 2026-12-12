<?php

declare(strict_types=1);

namespace AnvilDb\Collection;

use AnvilDb\Driver\DriverInterface;
use AnvilDb\Exception\AnvilDbException;
use AnvilDb\Query\QueryBuilder;

/**
 * Represents a document collection within an AnvilDB database.
 */
class Collection
{
    private DriverInterface $driver;
    private string $name;

    /**
     * @param DriverInterface $driver Database engine driver
     * @param string          $name   Collection name
     */
    public function __construct(DriverInterface $driver, string $name)
    {
        $this->driver = $driver;
        $this->name = $name;
    }

    /**
     * Insert a single document into the collection.
     *
     * A UUID `id` field is auto-generated if not provided in the document.
     *
     * @param array<string, mixed> $document Document data as an associative array.
     *                                       Supports nested arrays and scalar types (string, int, float, bool, null).
     *
     * @return array<string, mixed> The inserted document including the generated `id` field
     *
     * @throws AnvilDbException If the insert fails (e.g. schema validation error)
     * @throws \JsonException   If encoding/decoding fails
     *
     * ```php
     * $doc = $collection->insert(['name' => 'Alice', 'age' => 25]);
     * echo $doc['id']; // "550e8400-e29b-41d4-a716-446655440000"
     * ```
     *
     * @see bulkInsert() For inserting multiple documents at once
     */
    public function insert(array $document): array
    {
        return $this->call('insert', ['document' => $this->asObject($document)]);
    }

    /**
     * Insert multiple documents into the collection in a single operation.
     *
     * More efficient than calling {@see insert()} in a loop, as it sends all
     * documents to the engine in a single call.
     *
     * @param array<int, array<string, mixed>> $documents Indexed array of document arrays
     *
     * @return array<int, array<string, mixed>> The inserted documents with generated IDs
     *
     * @throws AnvilDbException If the bulk insert fails
     * @throws \JsonException   If encoding/decoding fails
     *
     * ```php
     * $docs = $collection->bulkInsert([
     *     ['name' => 'Alice', 'age' => 25],
     *     ['name' => 'Bob', 'age' => 30],
     * ]);
     * ```
     *
     * @see insert() For inserting a single document
     */
    public function bulkInsert(array $documents): array
    {
        return $this->call('bulk_insert', ['documents' => $documents]);
    }

    /**
     * Find a document by its ID.
     *
     * @param string $id Document UUID (e.g. "550e8400-e29b-41d4-a716-446655440000")
     *
     * @return array<string, mixed>|null The document as an associative array, or `null` if not found
     *
     * @throws \JsonException If decoding fails
     *
     * ```php
     * $doc = $collection->find('550e8400-e29b-41d4-a716-446655440000');
     * if ($doc !== null) {
     *     echo $doc['name'];
     * }
     * ```
     */
    public function find(string $id): ?array
    {
        return $this->call('find_by_id', ['id' => $id]);
    }

    /**
     * Update a document by its ID.
     *
     * Replaces the document fields with the given data. The `id` field is preserved.
     *
     * @param string               $id   Document UUID
     * @param array<string, mixed> $data New field values (replaces existing fields)
     *
     * @return bool `true` if the document was updated successfully
     *
     * @throws AnvilDbException If the update fails (e.g. document not found)
     * @throws \JsonException   If encoding fails
     *
     * ```php
     * $collection->update('550e8400-...', ['name' => 'Alice Updated', 'age' => 26]);
     * ```
     */
    public function update(string $id, array $data): bool
    {
        $this->call('update', ['id' => $id, 'document' => $this->asObject($data)]);

        return true;
    }

    /**
     * Change some fields of a document, keeping the others. Atomic across processes.
     *
     * @param string $id        Document id
     * @param array  $fields    Fields to set (`id` is ignored)
     * @param bool   $onlyEmpty Only fill fields that are missing or null
     *
     * @return array The resulting document
     *
     * @throws AnvilDbException If the document does not exist or the result is invalid
     * @throws \JsonException   If encoding fails
     *
     * ```php
     * $users->patch($id, ['phone' => '600000000'], onlyEmpty: true);
     * ```
     */
    public function patch(string $id, array $fields, bool $onlyEmpty = false): array
    {
        return $this->call('patch', [
            'id' => $id,
            'document' => $this->asObject($fields),
            'only_empty' => $onlyEmpty,
        ]);
    }

    /**
     * Update the document whose fields equal `$match`, or insert one made of
     * `$match` and `$fields`. Atomic across processes.
     *
     * @param array $match  Field => value pairs identifying the document
     * @param array $fields Fields to set
     *
     * @return array The resulting document
     *
     * @throws AnvilDbException If several documents match, `$match` is empty or the result is invalid
     * @throws \JsonException   If encoding fails
     *
     * ```php
     * $mails->upsert(['account' => 'a@b.com', 'uid' => 7], ['subject' => 'Hi']);
     * ```
     */
    public function upsert(array $match, array $fields = []): array
    {
        return $this->call('upsert', [
            'match' => $this->asObject($match),
            'document' => $this->asObject($fields),
        ]);
    }

    /**
     * Delete a document by its ID.
     *
     * @param string $id Document ID
     *
     * @return bool True if the document was deleted
     *
     * @throws AnvilDbException If the delete fails
     */
    public function delete(string $id): bool
    {
        $this->call('delete', ['id' => $id]);

        return true;
    }

    /**
     * Start a query with a where clause.
     *
     * Returns a {@see QueryBuilder} for chaining additional filters, sorting, and pagination.
     *
     * @param string $field    Field name to filter on (supports dot notation for nested fields)
     * @param string $operator Comparison operator. Supported values:
     *                         `'='`, `'!='`, `'>'`, `'<'`, `'>='`, `'<='`,
     *                         `'contains'`, `'between'`, `'in'`, `'not_in'`
     * @param mixed  $value    Value to compare against. Type depends on operator:
     *                         - Scalar for `=`, `!=`, `>`, `<`, `>=`, `<=`, `contains`
     *                         - `[min, max]` array for `between`
     *                         - `array` for `in`, `not_in`
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * // Simple equality
     * $users = $collection->where('status', '=', 'active')->get();
     *
     * // Chained filters with sorting
     * $users = $collection->where('age', '>=', 18)
     *     ->where('status', '=', 'active')
     *     ->orderBy('name', 'asc')
     *     ->limit(10)
     *     ->get();
     * ```
     *
     * @see whereBetween() Shorthand for range queries
     * @see whereIn()      Shorthand for IN queries
     */
    public function where(string $field, string $operator, mixed $value): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->where($field, $operator, $value);
    }

    /**
     * Start a query filtering by a range (inclusive on both ends).
     *
     * Equivalent to `where($field, 'between', [$min, $max])`.
     *
     * @param string    $field Field name
     * @param int|float $min   Minimum value (inclusive)
     * @param int|float $max   Maximum value (inclusive)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $adults = $collection->whereBetween('age', 18, 65)->get();
     * ```
     *
     * @see where() For other comparison operators
     */
    public function whereBetween(string $field, mixed $min, mixed $max): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->whereBetween($field, $min, $max);
    }

    /**
     * Start a query filtering where a field matches any value in the list.
     *
     * @param string       $field  Field name
     * @param array<mixed> $values Allowed values to match against
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $docs = $collection->whereIn('status', ['active', 'pending'])->get();
     * ```
     *
     * @see whereNotIn() For the inverse filter
     */
    public function whereIn(string $field, array $values): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->whereIn($field, $values);
    }

    /**
     * Start a query filtering where a field does not match any value in the list.
     *
     * @param string       $field  Field name
     * @param array<mixed> $values Values to exclude from results
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $docs = $collection->whereNotIn('status', ['banned', 'deleted'])->get();
     * ```
     *
     * @see whereIn() For the inverse filter
     */
    public function whereNotIn(string $field, array $values): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->whereNotIn($field, $values);
    }

    /**
     * Start a query with a join to another collection.
     *
     * Joined fields are prefixed to avoid name collisions. By default the prefix is `{collection}_`.
     * Filters, sorting, and pagination apply after all joins, so you can reference prefixed fields.
     *
     * @param string      $collection Target collection name
     * @param string      $leftField  Field on this collection (the left side)
     * @param string      $rightField Field on the target collection (the right side)
     * @param string      $type       Join type: `'inner'` (default) or `'left'`
     * @param string|null $prefix     Prefix for joined fields (defaults to `{collection}_`)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * // Inner join orders → users
     * $results = $orders->join('users', 'user_id', 'id', 'inner', 'u_')
     *     ->where('u_status', '=', 'active')
     *     ->get();
     * ```
     *
     * @see leftJoin() Shorthand for left joins
     */
    public function join(
        string $collection,
        string $leftField,
        string $rightField,
        string $type = 'inner',
        ?string $prefix = null,
    ): QueryBuilder {
        return (new QueryBuilder($this->driver, $this->name))
            ->join($collection, $leftField, $rightField, $type, $prefix);
    }

    /**
     * Start a query with a left join to another collection.
     *
     * Unmatched left rows are included in results without right-side fields.
     * Shorthand for `join($collection, $leftField, $rightField, 'left', $prefix)`.
     *
     * @param string      $collection Target collection name
     * @param string      $leftField  Field on this collection (the left side)
     * @param string      $rightField Field on the target collection (the right side)
     * @param string|null $prefix     Prefix for joined fields (defaults to `{collection}_`)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $results = $orders->leftJoin('users', 'user_id', 'id', 'u_')->get();
     * ```
     *
     * @see join() For inner joins or more control
     */
    public function leftJoin(
        string $collection,
        string $leftField,
        string $rightField,
        ?string $prefix = null,
    ): QueryBuilder {
        return (new QueryBuilder($this->driver, $this->name))
            ->leftJoin($collection, $leftField, $rightField, $prefix);
    }

    /**
     * Start a query with a SUM aggregation.
     *
     * When any aggregation is present, `get()` returns a single result object
     * with the computed values instead of document rows.
     *
     * @param string      $field Field to sum (must contain numeric values)
     * @param string|null $alias Result key name (defaults to `sum_{$field}`)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $result = $collection->sum('amount', 'total')->get();
     * // [['total' => 1500.00]]
     * ```
     *
     * @see avg()     For average aggregation
     * @see groupBy() For grouped aggregations
     */
    public function sum(string $field, ?string $alias = null): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->sum($field, $alias);
    }

    /**
     * Start a query with an AVG aggregation.
     *
     * @param string      $field Field to average (must contain numeric values)
     * @param string|null $alias Result key name (defaults to `avg_{$field}`)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $result = $collection->avg('age', 'average_age')->get();
     * // [['average_age' => 28.5]]
     * ```
     *
     * @see sum()     For sum aggregation
     * @see groupBy() For grouped aggregations
     */
    public function avg(string $field, ?string $alias = null): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->avg($field, $alias);
    }

    /**
     * Start a query with a MIN aggregation.
     *
     * @param string      $field Field to find the minimum value of
     * @param string|null $alias Result key name (defaults to `min_{$field}`)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $result = $collection->min('price', 'cheapest')->get();
     * // [['cheapest' => 9.99]]
     * ```
     */
    public function min(string $field, ?string $alias = null): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->min($field, $alias);
    }

    /**
     * Start a query with a MAX aggregation.
     *
     * @param string      $field Field to find the maximum value of
     * @param string|null $alias Result key name (defaults to `max_{$field}`)
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $result = $collection->max('price', 'most_expensive')->get();
     * // [['most_expensive' => 999.99]]
     * ```
     */
    public function max(string $field, ?string $alias = null): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->max($field, $alias);
    }

    /**
     * Start a query with a GROUP BY clause.
     *
     * Groups results by the given field(s) and applies aggregations per group.
     *
     * @param string|array<string>        $fields       Field name or array of field names to group by
     * @param array<array<string, mixed>> $aggregations Aggregation definitions. Each entry is an associative array:
     *                                                  `['function' => string, 'field' => string, 'alias' => string]`
     *                                                  Supported functions: `'sum'`, `'avg'`, `'min'`, `'max'`, `'count'`
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $results = $collection->groupBy('department', [
     *     ['function' => 'avg', 'field' => 'salary', 'alias' => 'avg_salary'],
     *     ['function' => 'count', 'field' => 'id', 'alias' => 'total'],
     * ])->get();
     * // [['department' => 'engineering', 'avg_salary' => 85000, 'total' => 12], ...]
     * ```
     */
    public function groupBy(string|array $fields, array $aggregations = []): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->groupBy($fields, $aggregations);
    }

    /**
     * Start a query with an ordering clause.
     *
     * @param string $field     Field name to sort by
     * @param string $direction Sort direction: `'asc'` (default) or `'desc'`
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * ```php
     * $newest = $collection->orderBy('created_at', 'desc')->limit(10)->get();
     * ```
     */
    public function orderBy(string $field, string $direction = 'asc'): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))
            ->orderBy($field, $direction);
    }

    /**
     * Start a query that keeps only some fields in each result.
     *
     * @param array<int, string|array{field: string, as: string}> $fields
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * @see QueryBuilder::select()
     */
    public function select(array $fields): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))->select($fields);
    }

    /**
     * Start a query that removes repeated rows. Combine it with `select()`.
     *
     * @return QueryBuilder Fluent query builder instance
     *
     * @see QueryBuilder::distinct()
     */
    public function distinct(): QueryBuilder
    {
        return (new QueryBuilder($this->driver, $this->name))->distinct();
    }

    /**
     * Retrieve all documents in the collection.
     *
     * @return array<int, array<string, mixed>> All documents
     *
     * @throws AnvilDbException If the query fails
     */
    public function all(): array
    {
        return (new QueryBuilder($this->driver, $this->name))->get();
    }

    /**
     * Count all documents in the collection.
     *
     * @return int Number of documents
     *
     * @throws AnvilDbException If the count fails
     */
    public function count(): int
    {
        return (new QueryBuilder($this->driver, $this->name))->count();
    }

    /**
     * Create an index on a field.
     *
     * Only `unique` has an effect today: it rejects duplicates, ignoring documents
     * where the field is `null` or absent. Queries do not use indexes yet.
     *
     * @param string|array<string> $field Field name, or several for a composite unique index
     * @param string               $type  `'hash'` (default), `'unique'` or `'range'`
     *
     * @return void
     *
     * @throws AnvilDbException If index creation fails (e.g. duplicate values on unique index)
     *
     * ```php
     * $users->createIndex('email', 'unique');
     * $mails->createIndex(['account', 'uid'], 'unique');
     * ```
     *
     * @see dropIndex() To remove an existing index
     */
    public function createIndex(string|array $field, string $type = 'hash'): void
    {
        $this->call('create_index', [
            'field' => implode(',', (array) $field),
            'index_type' => $type,
        ]);
    }

    /**
     * Drop an existing index on a field.
     *
     * @param string $field Field name whose index should be removed
     *
     * @return void
     *
     * @throws AnvilDbException If dropping the index fails (e.g. index does not exist)
     *
     * @see createIndex() To create an index
     */
    public function dropIndex(string|array $field): void
    {
        $this->call('drop_index', ['field' => implode(',', (array) $field)]);
    }

    /**
     * Set a validation schema for this collection.
     *
     * Once set, all inserts and updates are validated against this schema.
     * Documents with invalid types will throw an {@see AnvilDbException}.
     *
     * @param array<string, string> $schema Associative array mapping field names to types.
     *                                      Supported types: `'string'`, `'int'`, `'float'`, `'bool'`, `'array'`, `'object'`
     *
     * @return void
     *
     * @throws AnvilDbException If setting the schema fails
     * @throws \JsonException   If encoding fails
     *
     * ```php
     * $collection->setSchema([
     *     'name'   => 'string',
     *     'age'    => 'int',
     *     'score'  => 'float',
     *     'active' => 'bool',
     *     'tags'   => 'array',
     * ]);
     * ```
     */
    public function setSchema(array $schema): void
    {
        $this->call('set_schema', ['schema' => $schema]);
    }

    /**
     * Flush buffered writes for this collection to disk.
     *
     * Only needed when using buffered writes ({@see \AnvilDb\AnvilDb::configureBuffer()}).
     * Writes are persisted immediately if buffering is not configured.
     *
     * @return void
     *
     * @throws AnvilDbException If the flush fails
     *
     * @see \AnvilDb\AnvilDb::flush() To flush all collections at once
     */
    public function flush(): void
    {
        $this->call('flush_collection');
    }

    /**
     * Export all documents to a CSV file.
     *
     * Nested arrays, objects and booleans are written as JSON in the CSV cells,
     * and `null` as an empty cell.
     *
     * @param string             $filePath Absolute or relative path for the output CSV file
     * @param array<string>|null $fields   Column names to export. If `null`, every field found in any document.
     *
     * @return int Number of documents exported (0 if collection is empty)
     *
     * @throws AnvilDbException If the file cannot be opened for writing
     *
     * ```php
     * // Export all fields
     * $count = $collection->exportCsv('/tmp/users.csv');
     *
     * // Export specific fields only
     * $count = $collection->exportCsv('/tmp/users.csv', ['name', 'email']);
     * ```
     *
     * @see importCsv() To import documents from a CSV file
     */
    public function exportCsv(string $filePath, ?array $fields = null): int
    {
        $docs = $this->all();
        if (empty($docs)) {
            return 0;
        }

        // The union of all documents: fields may be missing from some of them
        $fields ??= array_keys(array_reduce($docs, fn (array $all, array $doc) => $all + $doc, []));

        $fp = fopen($filePath, 'w');
        if ($fp === false) {
            throw new AnvilDbException("Cannot open file for writing: {$filePath}");
        }

        // Header
        fputcsv($fp, $fields, escape: '');

        // Rows
        foreach ($docs as $doc) {
            $row = [];
            foreach ($fields as $field) {
                $val = $doc[$field] ?? null;
                $row[] = is_array($val) || is_bool($val) ? json_encode($val, JSON_THROW_ON_ERROR) : $val;
            }
            fputcsv($fp, $row, escape: '');
        }

        fclose($fp);
        return count($docs);
    }

    /**
     * Import documents from a CSV file into the collection.
     *
     * The first row is used as field names (headers). Cells written as JSON numbers,
     * `true`, `false`, `null`, arrays or objects are converted; anything else stays
     * a string, including `007` or `+34600000000`. Empty cells become `null`, and `id` is always text.
     * Documents are inserted in batches of 1000 for performance.
     *
     * @param string $filePath Absolute or relative path to the CSV file
     *
     * @return int Number of documents imported
     *
     * @throws AnvilDbException If the file cannot be read or insert fails
     *
     * ```php
     * $count = $collection->importCsv('/tmp/users.csv');
     * echo "Imported {$count} documents";
     * ```
     *
     * @see exportCsv() To export documents to a CSV file
     */
    public function importCsv(string $filePath): int
    {
        $fp = fopen($filePath, 'r');
        if ($fp === false) {
            throw new AnvilDbException("Cannot open file for reading: {$filePath}");
        }

        // First row is header
        $headers = fgetcsv($fp, escape: '');
        if ($headers === false) {
            fclose($fp);
            return 0;
        }
        // Spreadsheets often start UTF-8 files with a byte order mark
        $headers[0] = preg_replace('/^\xEF\xBB\xBF/', '', (string) $headers[0]);

        $batch = [];
        $total = 0;

        while (($row = fgetcsv($fp, escape: '')) !== false) {
            // A blank line is not a document
            if ($row === [null]) {
                continue;
            }
            $doc = [];
            foreach ($headers as $i => $field) {
                $cell = $row[$i] ?? '';
                // Ids are text: as a number the document could not be found again
                $doc[$field] = $field === 'id' && $cell !== '' ? $cell : $this->parseCell($cell);
            }
            $batch[] = $doc;

            // Flush in batches of 1000
            if (count($batch) >= 1000) {
                $this->bulkInsert($batch);
                $total += count($batch);
                $batch = [];
            }
        }

        // Flush remaining
        if (!empty($batch)) {
            $this->bulkInsert($batch);
            $total += count($batch);
        }

        fclose($fp);
        return $total;
    }

    /**
     * Run a command on this collection.
     */
    private function call(string $cmd, array $params = []): mixed
    {
        return $this->driver->call($cmd, ['collection' => $this->name] + $params);
    }

    /**
     * Keep an empty document encoded as `{}` rather than `[]`.
     */
    private function asObject(array $data): array|object
    {
        return $data ?: new \stdClass();
    }

    private function parseCell(string $cell): mixed
    {
        if ($cell === '') {
            return null;
        }
        $value = json_decode($cell, true, 512, JSON_BIGINT_AS_STRING);

        // Quoted text and integers too big for PHP are kept as written
        return json_last_error() === JSON_ERROR_NONE && !is_string($value) ? $value : $cell;
    }

    /**
     * Get the collection name.
     *
     * @return string
     */
    public function getName(): string
    {
        return $this->name;
    }
}
