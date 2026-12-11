# Protocol Reference

[< Back to index](index.md)

Everything AnvilDB does is a JSON message. The same messages travel through the [C API](c-api.md) (`anvildb_call`) and through `anvildb-server`, so a new operation needs no new binding.

**Protocol version: 1.** Ask for it with `version` after opening and refuse any other. It changes only when existing wrappers would break; new commands and new optional params do not change it.

## Messages

Request:

```json
{"cmd": "patch", "params": {"collection": "users", "id": "abc", "document": {"phone": "600"}}}
```

Response:

```json
{"ok": true, "data": {"id": "abc", "phone": "600"}}
{"ok": false, "error": "Document not found: abc", "error_code": 1300}
```

- `params` may be omitted when a command takes none.
- `data` is `null` for commands that return nothing.
- Any response may add `"warnings": ["..."]`.
- Unknown commands, unknown params and unknown query keys are errors, never ignored. Codes are in [Error Codes](error-codes.md).
- Documents, filters, queries and schemas are nested JSON, not strings.

## Commands

Params ending in `?` are optional.

| Command | Params | `data` |
|---------|--------|--------|
| `version` | — | `{"protocol": 1}` |
| `create_collection` | `name`, `if_not_exists?` | `null` |
| `drop_collection` | `name` | `null` |
| `list_collections` | — | `["users", ...]` |
| `insert` | `collection`, `document` | the stored document, with `id` |
| `bulk_insert` | `collection`, `documents` (array) | the stored documents; all or none |
| `find_by_id` | `collection`, `id` | the document, or `null` if there is none |
| `update` | `collection`, `id`, `document` (replaces) | `null` |
| `patch` | `collection`, `id`, `document` (merges), `only_empty?` | the resulting document |
| `upsert` | `collection`, `match`, `document` | the resulting document |
| `delete` | `collection`, `id` | `null` |
| `update_where` | `collection`, `filter`, `document` (merges) | number of documents updated |
| `delete_where` | `collection`, `filter` | number of documents deleted |
| `query` | `spec` | array of results |
| `count` | `collection`, `filter?` | number |
| `create_index` | `collection`, `field`, `index_type?` (`hash`, `unique`, `range`) | `null` |
| `drop_index` | `collection`, `field` | `null` |
| `set_schema` | `collection`, `schema` | `null` |
| `flush` | — | `null` |
| `flush_collection` | `collection` | `null` |
| `configure_buffer` | `max_docs`, `flush_interval_secs` (both >= 1) | `null` |
| `configure_durability` | `fsync` (bool) | `null` |
| `clear_cache` | — | `null` |
| `encrypt` | `encryption_key` | `null` |
| `decrypt` | `encryption_key` | `null` |

- `patch` and `upsert` never change an existing `id`. With `only_empty`, only missing or `null` fields are set.
- `upsert` needs at least one field in `match` and fails if several documents match.
- A `unique` index may span several fields: `"field": "account,uid"`. Documents with a `null` or missing indexed field are not constrained.
- With `configure_durability` `fsync`, later writes of this handle return once the data is on the device.
- `update_where` and `delete_where` need at least one filter.

## Filters

A filter is `{"field": "age", "op": ">", "value": 18}`; `filter` takes an array of them, all of which must match. Operators: `=`, `!=`, `>`, `<`, `>=`, `<=`, `contains`, `between` (`[min, max]`), `in`, `not_in` (both take an array). Unknown values are errors.

## Query spec

```json
{
  "collection": "orders",
  "joins": [{"collection": "users", "join_type": "left", "left_field": "user_id", "right_field": "id", "prefix": "u_"}],
  "filters": [{"field": "total", "op": ">", "value": 10}],
  "order_by": {"field": "total", "dir": "desc"},
  "limit": 20,
  "offset": 0
}
```

Only `collection` is required. To aggregate, add `"aggregate": [{"function": "sum", "field": "total", "alias": "sum"}]`, or `"group_by": {"fields": ["user_id"], "aggregations": [...]}`. Functions: `sum`, `avg`, `min`, `max`, `count`; all but `count` need a `field`. `order_by`, `offset` and `limit` apply to the groups.

## anvildb-server

One request per line on stdin, one response per line on stdout. Logs go to stderr. Two commands manage the process, which holds a single database:

| Command | Params | Effect |
|---------|--------|--------|
| `open` | `path`, `encryption_key?` | Must come first |
| `close` | — | Flushes and exits. Closing stdin does the same |

Flush your end of the pipe after each request.
