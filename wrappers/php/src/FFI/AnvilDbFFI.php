<?php

declare(strict_types=1);

namespace AnvilDb\FFI;

/**
 * Type stub for the AnvilDB native FFI interface.
 *
 * This interface is never implemented at runtime — it exists solely to provide
 * IDE autocompletion and static analysis for the functions loaded from `anvildb.h`.
 *
 * @internal
 */
interface AnvilDbFFI
{
    /** Open a database. Returns the engine handle, or `null` on failure. */
    public function anvildb_open(string $data_path, ?string $encryption_key): ?\FFI\CData;

    /** JSON error response of the last failed open. */
    public function anvildb_open_error();

    /** Run a JSON request and return the JSON response. */
    public function anvildb_call(\FFI\CData $handle, string $request_json);

    /** Flush pending writes and release the handle. */
    public function anvildb_close(\FFI\CData $handle): void;

    /** Release a string returned by the engine. */
    public function anvildb_free_string(\FFI\CData $ptr): void;
}
