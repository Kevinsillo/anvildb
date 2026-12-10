<?php

declare(strict_types=1);

namespace AnvilDb\Driver;

use AnvilDb\Exception\AnvilDbException;

/**
 * Contract for AnvilDB engine drivers: they carry the messages of the JSON
 * protocol to the engine.
 */
interface DriverInterface
{
    /**
     * Open a database at the given path.
     *
     * @param string      $dataPath      Filesystem path to the database directory
     * @param string|null $encryptionKey 64-char hex string for AES-256-GCM, or null
     *
     * @throws AnvilDbException If it cannot be opened or the engine speaks another protocol version
     */
    public function open(string $dataPath, ?string $encryptionKey = null): void;

    /**
     * Flush pending writes and close the database.
     */
    public function close(): void;

    /**
     * Run a protocol command.
     *
     * @param string               $cmd    Command name, as in the protocol reference of the AnvilDB repository
     * @param array<string, mixed> $params Its parameters
     *
     * @return mixed The decoded `data` of the response
     *
     * @throws AnvilDbException If the engine answers with an error
     */
    public function call(string $cmd, array $params = []): mixed;

    /**
     * Warnings raised by the last command.
     *
     * @return array<int, string>
     */
    public function getWarnings(): array;

    /**
     * Driver identifier: `ffi` or `process`.
     */
    public function name(): string;
}
