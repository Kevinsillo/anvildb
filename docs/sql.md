# SQL

The `sql` command runs one statement of a subset of SQL. It is a layer over the engine: the statement is translated into the same queries, filters and documents the [protocol](protocol.md) already carries, so everything a wrapper gets from `sql` it could do without it. What the subset does not understand is an error that says so (code 1500), never a guess.

```json
{"cmd": "sql", "params": {"query": "SELECT name FROM users WHERE age >= ? ORDER BY name", "params": [18]}}
```

`params` fill the `?` placeholders in order. Use them instead of building the text with values: a parameter can be any JSON value in `INSERT` and `UPDATE ... SET`, and it never changes what the statement means. The number of parameters must match the number of placeholders. Only `?` is accepted (not `$1` or `:name`).

| Statement | Result |
|-----------|--------|
| `SELECT` | array of rows |
| `INSERT` | `{"affected": n, "ids": [...]}`; several rows are all or none |
| `UPDATE` | `{"affected": n}` |
| `DELETE` | `{"affected": n}` |

One statement per call; a trailing `;` is fine.

## What is supported

```sql
SELECT [DISTINCT] * | col [AS alias], ... | COUNT(*) | SUM(col) | AVG(col) | MIN(col) | MAX(col) [AS alias]
FROM collection [alias]
  [JOIN | INNER JOIN | LEFT JOIN collection [alias] ON a.col = b.col] ...
[WHERE condition]
[GROUP BY col, ...]
[ORDER BY col [ASC | DESC], ...]
[LIMIT n [OFFSET m]]

INSERT INTO collection (col, ...) VALUES (value, ...), ...
UPDATE collection SET col = value, ... WHERE condition
DELETE FROM collection WHERE condition
```

A condition combines comparisons with `AND`, `OR`, `NOT` and parentheses. A comparison is `column op value` (or `value op column`) with `=`, `!=`, `<>`, `<`, `<=`, `>`, `>=`, or one of:

- `col BETWEEN a AND b`, `col IN (v, ...)`, and their `NOT` forms
- `col IS NULL`, `col IS NOT NULL`
- `col LIKE 'x%'`, `'%x'`, `'%x%'` or `'x'` (and `NOT LIKE`). Any other pattern, with `_` or a `%` in the middle, is refused.

A value is a number, a `'string'`, `TRUE`, `FALSE`, `NULL` (in `INSERT` and `SET`) or a `?`.

## Columns

Documents have no fixed columns, so a column is a field path:

- `address.city` reaches into a nested object.
- `u.name`, where `u` is the name or alias of a table of the statement, is the column `name` of that table. If `u` is not a table of the statement, `u.name` is a nested path. A table named like a nested object is therefore ambiguous: alias the table.
- With joins, a column of the first table needs no qualifier, but columns of joined tables must be qualified to be found: they live in the joined documents as `<alias>_<column>`. The result names them without the prefix (`SELECT o.total` gives `total`).
- `SELECT *` returns whole documents; with joins, joined fields come with their `<alias>_` prefix.
- A field a document lacks comes out `null` when selected.

## DISTINCT

`SELECT DISTINCT a, b ...` keeps the first of each repeated pair of values, before `ORDER BY` positions the rows and `LIMIT`/`OFFSET` page them. A missing field counts as `NULL`, so it equals another missing field or a `null`, and `30` equals `30.0`. `ORDER BY` may use a column that is not selected. `DISTINCT ON`, and `DISTINCT` together with `GROUP BY` or aggregates, are refused.

## Aggregates

- `COUNT(*)` counts rows. `COUNT(col)`, `COUNT(DISTINCT col)` and `HAVING` are refused.
- Every plain column of a grouped query must be in `GROUP BY` and every `GROUP BY` column must be selected, without an alias.
- In a grouped query over a joined table, the column keeps its prefix in the result (`o_status`).
- `ORDER BY` of an aggregate query takes the aliases of its aggregates and its group columns.

## Not supported

`DISTINCT ON`, `HAVING`, `UNION` and other set operations, subqueries, `WITH`, expressions and functions (`age + 1`, `UPPER(name)`), comparing two columns, `RIGHT` and `FULL` joins, joins without `ON a = b`, `*` together with other columns, `ORDER BY` positions and `NULLS FIRST/LAST`, `UPDATE` and `DELETE` without `WHERE`, `INSERT ... SELECT`, and statements that define things (`CREATE`, `DROP`, `ALTER`). Collections and indexes are managed with their own commands.

## Where it differs from SQL

The same data and statements are run against SQLite in the tests (`core/tests/sql_oracle.rs`) for everything in the subset that behaves alike. These are the differences, kept on purpose:

- **Two-valued conditions.** A missing field is a value that differs, so `city != 'Madrid'` and `NOT (city = 'Madrid')` also return documents without `city`. SQL leaves them out because `NULL != 'Madrid'` is unknown.
- **`NULL` and a missing field are the same.** `IS NULL` finds both. `= NULL` is refused: use `IS NULL`.
- **`LIKE` is case-sensitive.**
- **Aggregates over no rows.** `SUM` of nothing is `0`, not `NULL`; `AVG` of nothing is `NULL`. `SUM` and `AVG` return floats.
- **Ordering.** Documents without the field sort as the largest value.
- Text compares with text and numbers with numbers; a comparison across types is false.

## Cost

SQL adds a parser to the library: about 3 MB to `libanvildb` and `anvildb-server`.
