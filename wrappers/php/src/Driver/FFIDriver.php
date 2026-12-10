<?php

declare(strict_types=1);

namespace AnvilDb\Driver;

use AnvilDb\Exception\AnvilDbException;
use AnvilDb\Exception\FFIException;
use AnvilDb\FFI\Bridge;

/**
 * Driver that calls the Rust engine in-process via PHP's FFI extension.
 */
class FFIDriver extends AbstractDriver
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

    public function close(): void
    {
        if ($this->handle !== null) {
            $this->ffi->anvildb_close($this->handle);
            $this->handle = null;
        }
    }

    protected function connect(string $dataPath, ?string $encryptionKey): void
    {
        $handle = $this->ffi->anvildb_open($dataPath, $encryptionKey);

        if ($handle === null) {
            $response = json_decode(
                $this->takeString($this->ffi->anvildb_open_error()),
                true,
                512,
                JSON_THROW_ON_ERROR,
            );

            throw new FFIException(
                "Failed to open AnvilDb engine: {$response['error']}",
                $response['error_code'],
            );
        }

        $this->handle = $handle;
    }

    protected function exchange(string $request): string
    {
        if ($this->handle === null) {
            throw new AnvilDbException('AnvilDb instance is not open');
        }

        return $this->takeString($this->ffi->anvildb_call($this->handle, $request));
    }

    /**
     * Copy a string returned by the engine and release it.
     */
    private function takeString(mixed $ptr): string
    {
        if ($ptr === null) {
            throw new FFIException('The engine returned no response');
        }

        // PHP converts `const char*` results to string by itself
        if (is_string($ptr)) {
            return $ptr;
        }

        $string = \FFI::string($ptr);
        $this->ffi->anvildb_free_string($ptr);

        return $string;
    }
}
