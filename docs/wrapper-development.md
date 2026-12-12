# Wrapper Development Guide

[< Back to index](index.md)

How to create an AnvilDB wrapper for a new programming language. The core engine exposes a C-compatible API — any language with FFI support can integrate.

## What a Wrapper Does

It sends the JSON messages of the [protocol](protocol.md) to the engine and offers an idiomatic API in the target language. There are two ways to send them:

| Transport | How | When |
|-----------|-----|------|
| FFI | Load the shared library and call `anvildb_call` ([C API](c-api.md)) | The language can call C. Fastest |
| Process | Run `anvildb-server` and exchange lines through its pipes | No FFI needed |

Messages and responses are identical, so supporting both only means writing two small transports. Prefer FFI and fall back to the process.

On open, send `version` and refuse a protocol other than the one the wrapper was written for.

## Naming Conventions

- Package name: `anvildb` or `anvildb-<language>`
- Main class/module: `AnvilDb` or `AnvilDB` (follow language conventions)
- Namespace: language-appropriate (e.g. `AnvilDb\` in PHP, `anvildb` in Python)

## Required Features

Every wrapper MUST expose:

- [ ] Open / close
- [ ] Protocol version check
- [ ] Create / drop / list collections
- [ ] Insert / find / update / patch / upsert / delete / bulk insert
- [ ] Bulk mutations (update_where / delete_where)
- [ ] Query with filters, sorting, limit, offset
- [ ] SQL (`sql` command with `?` parameters), if the language has a natural place for it
- [ ] Joins (inner, left)
- [ ] Count (with optional filter)
- [ ] Index create / drop
- [ ] Schema validation
- [ ] Flush / configure buffer
- [ ] Encrypt / decrypt
- [ ] Error handling (codes + messages) and warnings
- [ ] Automatic string cleanup (`anvildb_free_string`)

## Library / Binary Detection

The wrapper should look for the native artifacts in this order:

1. **Environment variable** `ANVILDB_LIB_PATH` / `ANVILDB_BIN_PATH` (explicit paths)
2. **Build output** `target/release/` or `target/debug/` (development)
3. **Bundled artifact** `lib/<platform>/` (distributed package)

Platform map:

| Platform | Library | Binary |
|----------|---------|--------|
| `x86_64-linux` | `libanvildb.so` | `anvildb-server` |
| `aarch64-linux` | `libanvildb.so` | `anvildb-server` |
| `x86_64-darwin` | `libanvildb.dylib` | `anvildb-server` |
| `aarch64-darwin` | `libanvildb.dylib` | `anvildb-server` |
| `x86_64-windows` | `anvildb.dll` | `anvildb-server.exe` |

## Minimum Tests

- Full CRUD cycle (insert, find, update, delete)
- Query builder (filters, sort, limit, offset)
- Bulk operations
- Collection management (create, drop, list)
- Index operations
- Schema validation
- Connection lifecycle (open, close, reopen)

## Directory Structure

```
wrappers/<language>/
├── src/           # or lib/, pkg/, etc.
├── tests/
├── <manifest>     # composer.json, setup.py, package.json, etc.
└── README.md      # optional
```

## Publishing

Each wrapper is distributed via subtree split (see [CI/CD](ci-cd.md)):

1. Create an empty read-only repo: `kevinsillo/anvildb-<language>`
2. CI splits `wrappers/<language>/` and pushes to that repo
3. CI injects precompiled binaries into `lib/` before pushing
4. Register in the target package manager (Packagist, PyPI, npm, etc.)

## Example

A complete minimal wrapper in Python over FFI:

```python
import ctypes, json

class AnvilDb:
    def __init__(self, path, key=None, library="libanvildb.so"):
        lib = self._lib = ctypes.CDLL(library)
        lib.anvildb_open.restype = ctypes.c_void_p
        lib.anvildb_open.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        # c_void_p, not c_char_p: the pointer is needed to free the string
        lib.anvildb_open_error.restype = ctypes.c_void_p
        lib.anvildb_call.restype = ctypes.c_void_p
        lib.anvildb_call.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        lib.anvildb_close.argtypes = [ctypes.c_void_p]
        lib.anvildb_free_string.argtypes = [ctypes.c_void_p]

        self._handle = lib.anvildb_open(path.encode(), key.encode() if key else None)
        if not self._handle:
            raise RuntimeError(self._take(lib.anvildb_open_error())["error"])
        if self.call("version")["protocol"] != 1:
            raise RuntimeError("Unsupported protocol version")

    def call(self, cmd, **params):
        request = json.dumps({"cmd": cmd, "params": params}).encode()
        response = self._take(self._lib.anvildb_call(self._handle, request))
        if not response["ok"]:
            raise RuntimeError(f'{response["error_code"]}: {response["error"]}')
        return response["data"]

    def close(self):
        self._lib.anvildb_close(self._handle)
        self._handle = None

    def _take(self, pointer):
        text = ctypes.string_at(pointer).decode()
        self._lib.anvildb_free_string(pointer)
        return json.loads(text)
```

```python
db = AnvilDb("./data")
db.call("create_collection", name="users")
user = db.call("insert", collection="users", document={"name": "Alice"})
db.close()
```
