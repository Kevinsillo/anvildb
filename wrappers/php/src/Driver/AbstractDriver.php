<?php

declare(strict_types=1);

namespace AnvilDb\Driver;

use AnvilDb\Exception\AnvilDbException;

/**
 * The protocol itself, common to every driver. Subclasses only transport it.
 */
abstract class AbstractDriver implements DriverInterface
{
    private const PROTOCOL_VERSION = 1;

    private array $warnings = [];

    /**
     * Closing belongs here and not to the facade: collections hold the driver,
     * so the database stays open for as long as any of them is in use.
     */
    public function __destruct()
    {
        $this->close();
    }

    public function open(string $dataPath, ?string $encryptionKey = null): void
    {
        $this->connect($dataPath, $encryptionKey);

        $protocol = $this->call('version')['protocol'] ?? null;
        if ($protocol !== self::PROTOCOL_VERSION) {
            $this->close();

            throw new AnvilDbException(sprintf(
                'Engine speaks protocol %s, this wrapper needs %d',
                var_export($protocol, true),
                self::PROTOCOL_VERSION,
            ));
        }
    }

    public function call(string $cmd, array $params = []): mixed
    {
        $request = json_encode(['cmd' => $cmd, 'params' => (object) $params], JSON_THROW_ON_ERROR);
        $response = json_decode($this->exchange($request), true, 512, JSON_THROW_ON_ERROR);

        $this->warnings = $response['warnings'] ?? [];

        if (!$response['ok']) {
            throw new AnvilDbException($response['error'], $response['error_code']);
        }

        return $response['data'];
    }

    public function getWarnings(): array
    {
        return $this->warnings;
    }

    /**
     * Open the database, leaving the driver ready to exchange messages.
     */
    abstract protected function connect(string $dataPath, ?string $encryptionKey): void;

    /**
     * Send a JSON request and return the JSON response.
     */
    abstract protected function exchange(string $request): string;
}
