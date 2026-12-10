<?php

declare(strict_types=1);

namespace AnvilDb\Driver;

use AnvilDb\Exception\AnvilDbException;
use AnvilDb\Exception\FFIException;
use AnvilDb\FFI\Bridge;

/**
 * Driver that communicates with the Rust engine via PHP's FFI extension.
 */
class FFIDriver implements DriverInterface
{
    private \FFI $ffi;
    private ?\FFI\CData $handle = null;

    public function __construct()
    {
        $this->ffi = Bridge::get();
    }

    public function name(): string
    {
        return 'ffi';
    }

    // -----------------------------------------------------------------------
    // Lifecycle
    // -----------------------------------------------------------------------

    public function open(string $dataPath, ?string $encryptionKey = null): void
    {
        $handle = $this->ffi->anvildb_open($dataPath, $encryptionKey);

        if ($handle === null) {
            $error = $this->ffi->anvildb_open_error();
            $reason = $error === null ? 'Unknown error' : $this->ptrToString($error);

            throw new FFIException(
                "Failed to open AnvilDb engine: {$reason}",
                $this->ffi->anvildb_open_error_code(),
            );
        }

        $this->handle = $handle;
    }

    public function close(): void
    {
        if ($this->handle !== null) {
            $this->ffi->anvildb_close($this->handle);
            $this->handle = null;
        }
    }

    public function shutdown(): void
    {
        if ($this->handle !== null) {
            $this->ffi->anvildb_shutdown($this->handle);
            $this->handle = null;
        }
    }

    // -----------------------------------------------------------------------
    // Collections
    // -----------------------------------------------------------------------

    public function createCollection(string $name): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_create_collection($this->handle, $name);

        if ($result < 0) {
            throw $this->engineError('Failed to create collection: ');
        }
    }

    public function dropCollection(string $name): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_drop_collection($this->handle, $name);

        if ($result < 0) {
            throw $this->engineError('Failed to drop collection: ');
        }
    }

    public function listCollections(): string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_list_collections($this->handle);

        if ($resultPtr === null) {
            throw $this->engineError();
        }

        return $this->ptrToString($resultPtr);
    }

    // -----------------------------------------------------------------------
    // CRUD
    // -----------------------------------------------------------------------

    public function insert(string $collection, string $jsonDoc): string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_insert($this->handle, $collection, $jsonDoc);

        if ($resultPtr === null) {
            throw $this->engineError();
        }

        return $this->ptrToString($resultPtr);
    }

    public function findById(string $collection, string $id): ?string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_find_by_id($this->handle, $collection, $id);

        if ($resultPtr === null) {
            $error = $this->engineError();
            if ($error->getCode() === AnvilDbException::DOCUMENT_NOT_FOUND) {
                return null;
            }

            throw $error;
        }

        return $this->ptrToString($resultPtr);
    }

    public function update(string $collection, string $id, string $jsonDoc): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_update($this->handle, $collection, $id, $jsonDoc);

        if ($result < 0) {
            throw $this->engineError();
        }
    }

    public function patch(string $collection, string $id, string $jsonPatch, bool $onlyEmpty): string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_patch($this->handle, $collection, $id, $jsonPatch, (int) $onlyEmpty);

        if ($resultPtr === null) {
            throw $this->engineError();
        }

        return $this->ptrToString($resultPtr);
    }

    public function upsert(string $collection, string $jsonMatch, string $jsonDoc): string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_upsert($this->handle, $collection, $jsonMatch, $jsonDoc);

        if ($resultPtr === null) {
            throw $this->engineError();
        }

        return $this->ptrToString($resultPtr);
    }

    public function delete(string $collection, string $id): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_delete($this->handle, $collection, $id);

        if ($result < 0) {
            throw $this->engineError();
        }
    }

    public function updateWhere(string $collection, string $jsonFilter, string $jsonDoc): int
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_update_where($this->handle, $collection, $jsonFilter, $jsonDoc);

        if ($result < 0) {
            throw $this->engineError();
        }

        return (int) $result;
    }

    public function deleteWhere(string $collection, string $jsonFilter): int
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_delete_where($this->handle, $collection, $jsonFilter);

        if ($result < 0) {
            throw $this->engineError();
        }

        return (int) $result;
    }

    public function bulkInsert(string $collection, string $jsonDocs): string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_bulk_insert($this->handle, $collection, $jsonDocs);

        if ($resultPtr === null) {
            throw $this->engineError();
        }

        return $this->ptrToString($resultPtr);
    }

    // -----------------------------------------------------------------------
    // Queries
    // -----------------------------------------------------------------------

    public function query(string $jsonQuerySpec): string
    {
        $this->ensureOpen();
        $resultPtr = $this->ffi->anvildb_query($this->handle, $jsonQuerySpec);

        if ($resultPtr === null) {
            throw $this->engineError();
        }

        return $this->ptrToString($resultPtr);
    }

    public function count(string $collection, ?string $jsonFilter = null): int
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_count($this->handle, $collection, $jsonFilter);

        if ($result < 0) {
            throw $this->engineError();
        }

        return (int) $result;
    }

    // -----------------------------------------------------------------------
    // Indexes
    // -----------------------------------------------------------------------

    public function createIndex(string $collection, string $field, string $indexType = 'hash'): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_create_index($this->handle, $collection, $field, $indexType);

        if ($result < 0) {
            throw $this->engineError();
        }
    }

    public function dropIndex(string $collection, string $field): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_drop_index($this->handle, $collection, $field);

        if ($result < 0) {
            throw $this->engineError();
        }
    }

    // -----------------------------------------------------------------------
    // Schema
    // -----------------------------------------------------------------------

    public function setSchema(string $collection, string $jsonSchema): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_set_schema($this->handle, $collection, $jsonSchema);

        if ($result < 0) {
            throw $this->engineError();
        }
    }

    // -----------------------------------------------------------------------
    // Buffer control
    // -----------------------------------------------------------------------

    public function flush(): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_flush($this->handle);

        if ($result < 0) {
            throw $this->engineError('Failed to flush: ');
        }
    }

    public function flushCollection(string $collection): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_flush_collection($this->handle, $collection);

        if ($result < 0) {
            throw $this->engineError('Failed to flush collection: ');
        }
    }

    public function configureBuffer(int $maxDocs, int $flushIntervalSecs): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_configure_buffer($this->handle, $maxDocs, $flushIntervalSecs);

        if ($result < 0) {
            throw $this->engineError('Failed to configure buffer: ');
        }
    }

    // -----------------------------------------------------------------------
    // Encryption
    // -----------------------------------------------------------------------

    public function encrypt(string $key): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_encrypt($this->handle, $key);

        if ($result < 0) {
            throw $this->engineError('Failed to encrypt: ');
        }
    }

    public function decrypt(string $key): void
    {
        $this->ensureOpen();
        $result = $this->ffi->anvildb_decrypt($this->handle, $key);

        if ($result < 0) {
            throw $this->engineError('Failed to decrypt: ');
        }
    }

    // -----------------------------------------------------------------------
    // Cache
    // -----------------------------------------------------------------------

    public function clearCache(): void
    {
        $this->ensureOpen();
        $this->ffi->anvildb_clear_cache($this->handle);
    }

    // -----------------------------------------------------------------------
    // Errors & Warnings
    // -----------------------------------------------------------------------

    public function getWarnings(): array
    {
        if ($this->handle === null) {
            return [];
        }

        $ptr = $this->ffi->anvildb_last_warning($this->handle);

        if ($ptr === null) {
            return [];
        }

        $json = $this->ptrToString($ptr);
        $warnings = json_decode($json, true);

        return is_array($warnings) ? $warnings : [];
    }

    // -----------------------------------------------------------------------
    // Internal helpers
    // -----------------------------------------------------------------------

    private function ensureOpen(): void
    {
        if ($this->handle === null) {
            throw new AnvilDbException('AnvilDb instance is not open');
        }
    }

    private function engineError(string $prefix = ''): AnvilDbException
    {
        // The code must be read too, so that it does not outlive its message
        $code = $this->ffi->anvildb_last_error_code($this->handle);

        return new AnvilDbException($prefix . $this->getLastError(), $code);
    }

    private function getLastError(): string
    {
        $error = $this->ffi->anvildb_last_error($this->handle);

        if ($error === null) {
            return 'Unknown error';
        }

        if (is_string($error)) {
            return $error;
        }

        return \FFI::string($error);
    }

    /**
     * Convert an FFI pointer to a PHP string and free the pointer.
     */
    private function ptrToString(mixed $ptr): string
    {
        if (is_string($ptr)) {
            return $ptr;
        }

        $str = \FFI::string($ptr);
        $this->ffi->anvildb_free_string($ptr);

        return $str;
    }
}
