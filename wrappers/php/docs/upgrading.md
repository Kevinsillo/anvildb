# Upgrading

## From 0.7 to 0.8

Databases written by 0.7 open as they are. Before upgrading:

- Upgrade every process that uses the same database together: 0.7 writes without the lock and can overwrite what 0.8 wrote.
- Declare schemas and indexes again once. 0.7 did not save them.

### Behavior

- Every write goes to disk when the call returns. For bulk loads, use `bulkInsert()` or `configureBuffer()`: single writes cost more on large collections.
- Unique indexes no longer constrain `null`, and `1` and `"1"` are different values.
- Joins no longer match `null` with `null`.
- With `groupBy`, `orderBy`, `limit` and `offset` now apply to the groups.
- `importCsv()` keeps `007`, `+34…` and `id` as text. `exportCsv()` writes booleans as `true`/`false` and includes every field.

### Now throws

- Documents that are not objects.
- A malformed or wrong encryption key, on open and on `decrypt()`.
- Collection names with `/`, `\` or a leading `.`.
- Unknown index types, query operators, sort directions, join types and aggregation functions.
- `find()` on a missing collection.
- An unknown `ANVILDB_DRIVER`.

`AnvilDbException::getCode()` now carries the [engine error code](https://github.com/kevinsillo/anvildb/blob/main/docs/error-codes.md).

### If you integrate below the public API

- The C API and the `anvildb-server` messages were replaced by one [JSON protocol](https://github.com/kevinsillo/anvildb/blob/main/docs/protocol.md).
- `DriverInterface` is now `open`, `close`, `call`, `getWarnings` and `name`.
- Building from source needs Rust 1.89.
