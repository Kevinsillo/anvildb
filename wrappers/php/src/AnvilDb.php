<?php

declare(strict_types=1);

namespace AnvilDb;

use AnvilDb\Collection\Collection;
use AnvilDb\Driver\DriverFactory;
use AnvilDb\Driver\DriverInterface;
use AnvilDb\Exception\AnvilDbException;

/**
 * Main entry point for the AnvilDB embedded document database.
 */
class AnvilDb
{
    private DriverInterface $driver;
    private bool $closed = false;

    /**
     * Open an AnvilDB database at the given path.
     *
     * Creates the data directory if it does not exist. To open an encrypted database,
     * pass the same encryption key used during {@see encrypt()}.
     *
     * @param string      $dataPath      Filesystem path to the database directory (created if missing)
     * @param string|null $encryptionKey 64-character hex string (32 bytes) for AES-256-GCM at-rest encryption.
     *                                   Pass `null` for an unencrypted database.
     *
     * @throws AnvilDbException If the native engine fails to load or open
     *
     * ```php
     * // Unencrypted
     * $db = new AnvilDb('/var/data/mydb');
     *
     * // Encrypted
     * $db = new AnvilDb('/var/data/mydb', 'aabbccdd...64hex_chars...');
     * ```
     */
    public function __construct(string $dataPath, ?string $encryptionKey = null)
    {
        $this->driver = DriverFactory::create($dataPath, $encryptionKey);

        // Surface any warnings from the engine (e.g. key passed to unencrypted DB)
        $this->consumeWarnings();
    }

    /**
     * Driver in use: `ffi`, or `process` (chosen when FFI is not usable).
     */
    public function getDriverName(): string
    {
        return $this->driver->name();
    }

    /**
     * Close the database handle and release resources.
     *
     * Safe to call multiple times. Pending buffered writes are flushed. Collections
     * obtained from this instance stop working. Without calling it, the database
     * closes by itself once neither this object nor its collections are in use.
     *
     * @return void
     *
     * @see shutdown() Equivalent, explicit about ending the engine
     */
    public function close(): void
    {
        if (!$this->closed) {
            $this->driver->close();
            $this->closed = true;
        }
    }

    /**
     * Gracefully shut down the database engine.
     *
     * Flushes all pending write buffers and closes the engine.
     * The handle is no longer usable after this call.
     *
     * @return void
     *
     * @see close() Also flushes pending writes
     * @see flush() To flush without closing
     */
    public function shutdown(): void
    {
        if (!$this->closed) {
            $this->driver->close();
            $this->closed = true;
        }
    }

    /**
     * Flush all pending buffered writes to disk across all collections.
     *
     * Only needed when using buffered writes ({@see configureBuffer()}).
     *
     * @return void
     *
     * @throws AnvilDbException If the flush operation fails
     *
     * @see configureBuffer()             To configure buffer thresholds
     * @see Collection\Collection::flush() To flush a single collection
     */
    public function flush(): void
    {
        $this->ensureOpen();
        $this->driver->call('flush');
    }

    /**
     * Configure the write buffer size and auto-flush interval.
     *
     * By default every write goes to disk immediately. With `$maxDocs > 1`, writes are
     * batched in memory and flushed when the threshold is reached or the timer fires —
     * whichever comes first. Until then the database stays locked: other processes
     * wait to write, and pending writes are lost if this process is killed.
     *
     * @param int $maxDocs           Per-collection document threshold that triggers an auto-flush (1 disables buffering)
     * @param int $flushIntervalSecs Background timer interval in seconds (default: 5)
     *
     * @return void
     *
     * @throws AnvilDbException If the configuration fails
     *
     * ```php
     * $db->configureBuffer(200, 10); // flush every 200 docs or 10 seconds
     * ```
     *
     * @see flush()    To manually flush all pending writes
     * @see shutdown() Flushes automatically before closing
     */
    public function configureBuffer(int $maxDocs = 100, int $flushIntervalSecs = 5): void
    {
        $this->ensureOpen();
        $this->driver->call('configure_buffer', [
            'max_docs' => $maxDocs,
            'flush_interval_secs' => $flushIntervalSecs,
        ]);
    }

    /**
     * Choose whether writes wait until the data is on the device.
     *
     * By default a write returns once the operating system has the data, which
     * survives a crash of the process but not a power failure. With `$fsync`,
     * writes also survive that, and are slower. Applies to later writes of this
     * instance.
     *
     * @param bool $fsync Whether to wait for the device
     *
     * @throws AnvilDbException If the database is closed
     */
    public function configureDurability(bool $fsync = true): void
    {
        $this->ensureOpen();
        $this->driver->call('configure_durability', ['fsync' => $fsync]);
    }

    /**
     * Get a collection handle for querying and manipulating documents.
     *
     * The collection must exist before operating on it: operations on a missing
     * collection throw. Create it with {@see createCollection()}.
     *
     * @param string $name Collection name
     *
     * @return Collection Fluent collection interface for CRUD, queries, indexes, and aggregations
     *
     * @throws AnvilDbException If the database is closed
     *
     * ```php
     * $users = $db->collection('users');
     * $users->insert(['name' => 'Alice']);
     * ```
     */
    public function collection(string $name): Collection
    {
        $this->ensureOpen();
        return new Collection($this->driver, $name);
    }

    /**
     * Create a new collection explicitly.
     *
     * Required before inserting into a new collection.
     *
     * @param string $name        Collection name
     * @param bool   $ifNotExists Do nothing, instead of throwing, if it already exists
     *
     * @return void
     *
     * @throws AnvilDbException If creation fails (e.g. collection already exists)
     *
     * @see dropCollection() To remove a collection
     * @see collection()     To get a handle without creating explicitly
     */
    public function createCollection(string $name, bool $ifNotExists = false): void
    {
        $this->ensureOpen();
        $this->driver->call('create_collection', ['name' => $name, 'if_not_exists' => $ifNotExists]);
    }

    /**
     * Drop an existing collection and all its documents and indexes.
     *
     * **This operation is irreversible.**
     *
     * @param string $name Collection name
     *
     * @return void
     *
     * @throws AnvilDbException If the drop operation fails (e.g. collection does not exist)
     *
     * @see createCollection() To create a collection
     */
    public function dropCollection(string $name): void
    {
        $this->ensureOpen();
        $this->driver->call('drop_collection', ['name' => $name]);
    }

    /**
     * List all collection names in the database.
     *
     * @return array<string> Array of collection names
     *
     * @throws AnvilDbException       If the database is closed
     * @throws \JsonException         If the engine returns invalid JSON
     */
    public function listCollections(): array
    {
        $this->ensureOpen();

        return $this->driver->call('list_collections');
    }

    /**
     * Run one SQL statement: a subset of SQL, translated to the engine's own queries.
     *
     * `?` placeholders take `$params` in order; use them instead of building the text
     * with values. `SELECT` returns the rows, `INSERT` returns `['affected' => n, 'ids' => [...]]`
     * and `UPDATE` and `DELETE` return `['affected' => n]`. `UPDATE` and `DELETE` need a `WHERE`.
     * What the subset leaves out throws, with the reason.
     *
     * @param string       $query  One SELECT, INSERT, UPDATE or DELETE statement
     * @param array<mixed> $params Values for the `?` placeholders, in order
     *
     * @return array<mixed> Rows, or the outcome of a write
     *
     * @throws AnvilDbException If the statement is not valid or not supported, or the database is closed
     *
     * ```php
     * $adults = $db->sql('SELECT name, age FROM users WHERE age >= ? ORDER BY name', [18]);
     * $db->sql('UPDATE users SET active = ? WHERE id = ?', [false, 'u1']);
     * ```
     */
    public function sql(string $query, array $params = []): array
    {
        $this->ensureOpen();

        return $this->driver->call('sql', ['query' => $query, 'params' => array_values($params)]);
    }

    /**
     * Encrypt an unencrypted database with AES-256-GCM at-rest encryption.
     *
     * Rewrites all collection and index files encrypted. After calling this,
     * the same key must be passed to the constructor to open the database.
     *
     * @param string $key 64-character hex string (32 bytes). Generate with `bin2hex(random_bytes(32))`.
     *
     * @return void
     *
     * @throws AnvilDbException If encryption fails
     *
     * ```php
     * $key = bin2hex(random_bytes(32));
     * $db->encrypt($key);
     * // Save $key securely — you'll need it to open the database
     * ```
     *
     * @see decrypt() To remove encryption
     */
    public function encrypt(string $key): void
    {
        $this->ensureOpen();
        $this->driver->call('encrypt', ['encryption_key' => $key]);
    }

    /**
     * Decrypt an encrypted database, rewriting all files without encryption.
     *
     * After this call, the database can be opened without a key.
     *
     * @param string $key 64-character hex string used to encrypt the database
     *
     * @return void
     *
     * @throws AnvilDbException If decryption fails (e.g. wrong key)
     *
     * @see encrypt() To encrypt the database
     */
    public function decrypt(string $key): void
    {
        $this->ensureOpen();
        $this->driver->call('decrypt', ['encryption_key' => $key]);
    }

    /**
     * Clear the in-memory query cache.
     *
     * @return void
     *
     * @throws AnvilDbException If the database is closed
     */
    public function clearCache(): void
    {
        $this->ensureOpen();
        $this->driver->call('clear_cache');
    }

    /**
     * Consume and surface all accumulated warnings from the engine.
     *
     * Each warning is emitted as an `E_USER_WARNING` via `trigger_error()`.
     */
    private function consumeWarnings(): void
    {
        $warnings = $this->driver->getWarnings();

        foreach ($warnings as $warning) {
            trigger_error("AnvilDB: {$warning}", E_USER_WARNING);
        }
    }

    private function ensureOpen(): void
    {
        if ($this->closed) {
            throw new AnvilDbException('AnvilDb instance is already closed');
        }
    }
}
