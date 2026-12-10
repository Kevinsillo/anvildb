// anvildb.h — AnvilDB C API. Messages: docs/protocol.md of the AnvilDB repository.
// Every returned string must be released with anvildb_free_string.

typedef void* AnvilDbHandle;

// Returns NULL on failure; anvildb_open_error then gives the error response
AnvilDbHandle anvildb_open(const char* data_path, const char* encryption_key);
const char* anvildb_open_error(void);

// Runs a JSON request and returns the JSON response
const char* anvildb_call(AnvilDbHandle handle, const char* request_json);

// Flushes pending writes and releases the handle
void anvildb_close(AnvilDbHandle handle);

void anvildb_free_string(const char* ptr);
