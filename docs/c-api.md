# C API Reference

[< Back to index](index.md)

Five functions, exported by `libanvildb.so` / `.dylib` / `anvildb.dll`. The operations themselves are the messages of the [protocol](protocol.md).

The header is `wrappers/php/src/FFI/anvildb.h`.

```c
typedef void* AnvilDbHandle;

// Open or create a database. encryption_key is NULL, or a 64-char hex string.
// Returns NULL on failure.
AnvilDbHandle anvildb_open(const char* data_path, const char* encryption_key);

// Error response of the last failed anvildb_open on this thread, or NULL.
const char* anvildb_open_error(void);

// Run a request and return the response. Failures are reported in the response.
const char* anvildb_call(AnvilDbHandle handle, const char* request_json);

// Flush pending writes and release the handle, which is invalid afterwards.
void anvildb_close(AnvilDbHandle handle);

// Release any string returned by the functions above.
void anvildb_free_string(const char* ptr);
```

## Example

```c
AnvilDbHandle db = anvildb_open("./data", NULL);
if (db == NULL) {
    const char* error = anvildb_open_error();
    fprintf(stderr, "%s\n", error);
    anvildb_free_string(error);
    return 1;
}

const char* response = anvildb_call(db,
    "{\"cmd\":\"create_collection\",\"params\":{\"name\":\"users\"}}");
puts(response);
anvildb_free_string(response);

anvildb_close(db);
```
