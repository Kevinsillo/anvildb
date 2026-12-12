<?php

declare(strict_types=1);

namespace AnvilDb\Driver;

use AnvilDb\Exception\ProcessException;

/**
 * Driver that communicates with the anvildb-server binary via stdin/stdout pipes.
 *
 * Used as fallback when the FFI extension is not available.
 */
class ProcessDriver extends AbstractDriver
{
    /** @var resource|null */
    private $process = null;

    /** @var resource|null stdin pipe (write) */
    private $stdin = null;

    /** @var resource|null stdout pipe (read) */
    private $stdout = null;

    /** @var resource|null stderr pipe (read) */
    private $stderr = null;

    public function name(): string
    {
        return 'process';
    }

    protected function connect(string $dataPath, ?string $encryptionKey): void
    {
        $binPath = $this->detectBinaryPath();

        $descriptors = [
            0 => ['pipe', 'r'], // stdin
            1 => ['pipe', 'w'], // stdout
            2 => ['pipe', 'w'], // stderr
        ];

        $this->process = proc_open($binPath, $descriptors, $pipes);

        if (!is_resource($this->process)) {
            throw new ProcessException("Failed to start anvildb-server at: {$binPath}");
        }

        $this->stdin = $pipes[0];
        $this->stdout = $pipes[1];
        $this->stderr = $pipes[2];

        // stderr is only read after a failure and must not block then; stdout stays blocking
        stream_set_blocking($this->stderr, false);

        $params = ['path' => $dataPath];
        if ($encryptionKey !== null) {
            $params['encryption_key'] = $encryptionKey;
        }

        $this->call('open', $params);
    }

    public function close(): void
    {
        if ($this->process !== null) {
            try {
                $this->call('close');
            } catch (ProcessException) {
                // The server is already gone: there is nothing left to close
            }
            $this->terminateProcess();
        }
    }

    protected function exchange(string $request): string
    {
        $this->ensureProcess();

        $written = @fwrite($this->stdin, $request . "\n");
        if ($written === false) {
            throw new ProcessException('Failed to write to anvildb-server stdin');
        }
        @fflush($this->stdin);

        $line = @fgets($this->stdout);
        if ($line === false) {
            // Try to read stderr for error details
            $stderr = $this->readStderr();
            throw new ProcessException('anvildb-server stopped responding' . ($stderr ? ": {$stderr}" : ''));
        }

        return $line;
    }

    private function ensureProcess(): void
    {
        if ($this->process === null || !is_resource($this->process)) {
            throw new ProcessException('anvildb-server process is not running');
        }

        $status = proc_get_status($this->process);
        if (!$status['running']) {
            throw new ProcessException('anvildb-server process has terminated unexpectedly');
        }
    }

    private function readStderr(): string
    {
        if ($this->stderr === null) {
            return '';
        }

        $output = '';
        while (($line = @fgets($this->stderr)) !== false) {
            $output .= $line;
        }

        return trim($output);
    }

    private function terminateProcess(): void
    {
        if ($this->stdin !== null && is_resource($this->stdin)) {
            @fclose($this->stdin);
            $this->stdin = null;
        }
        if ($this->stdout !== null && is_resource($this->stdout)) {
            @fclose($this->stdout);
            $this->stdout = null;
        }
        if ($this->stderr !== null && is_resource($this->stderr)) {
            @fclose($this->stderr);
            $this->stderr = null;
        }
        if ($this->process !== null && is_resource($this->process)) {
            proc_close($this->process);
            $this->process = null;
        }
    }

    // -----------------------------------------------------------------------
    // Internal: binary detection
    // -----------------------------------------------------------------------

    private function detectBinaryPath(): string
    {
        // 1. Environment variable override
        $envPath = getenv('ANVILDB_BIN_PATH');
        if ($envPath !== false && is_executable($envPath)) {
            return $envPath;
        }
        // An explicit path that exists but cannot run is a configuration mistake: do not search elsewhere
        if ($envPath !== false && is_file($envPath)) {
            throw self::notExecutable([$envPath]);
        }

        $wrapperDir = dirname(__DIR__, 2);       // wrappers/php/
        $monorepoRoot = dirname($wrapperDir, 2); // project root

        $ext = PHP_OS_FAMILY === 'Windows' ? '.exe' : '';
        $binName = "anvildb-server{$ext}";

        // Candidates that exist but lack the execute permission, to explain a failed search
        $notExecutable = [];

        // 2. Monorepo dev: target/release or target/debug
        $releasebin = $monorepoRoot . "/target/release/{$binName}";
        if (is_executable($releasebin)) {
            return $releasebin;
        }
        if (is_file($releasebin)) {
            $notExecutable[] = $releasebin;
        }

        $debugBin = $monorepoRoot . "/target/debug/{$binName}";
        if (is_executable($debugBin)) {
            return $debugBin;
        }
        if (is_file($debugBin)) {
            $notExecutable[] = $debugBin;
        }

        // 3. Distributed wrapper: lib/<platform>/
        $os = PHP_OS_FAMILY;
        $arch = php_uname('m');

        $platform = match (true) {
            $os === 'Linux' && $arch === 'x86_64' => 'x86_64-linux',
            $os === 'Linux' && str_contains($arch, 'aarch64') => 'aarch64-linux',
            $os === 'Darwin' && $arch === 'x86_64' => 'x86_64-darwin',
            $os === 'Darwin' && str_contains($arch, 'arm64') => 'aarch64-darwin',
            $os === 'Windows' && $arch === 'AMD64' => 'x86_64-windows',
            default => throw new ProcessException("Unsupported platform: {$os} {$arch}"),
        };

        $distBin = $wrapperDir . "/lib/{$platform}/{$binName}";
        if (is_executable($distBin)) {
            return $distBin;
        }
        if (is_file($distBin)) {
            $notExecutable[] = $distBin;
        }

        if ($notExecutable !== []) {
            throw self::notExecutable($notExecutable);
        }

        throw new ProcessException(
            "anvildb-server binary not found. Searched:\n" .
            "  - ANVILDB_BIN_PATH env var\n" .
            "  - {$releasebin}\n" .
            "  - {$debugBin}\n" .
            "  - {$distBin}"
        );
    }

    /**
     * @param string[] $paths Server binaries that exist without the execute permission
     */
    private static function notExecutable(array $paths): ProcessException
    {
        $message = "anvildb-server found but it is not executable:\n  - " . implode("\n  - ", $paths);

        if (PHP_OS_FAMILY !== 'Windows') {
            $message .= "\nRun: chmod +x " . implode(' ', array_map('escapeshellarg', $paths));
        }

        return new ProcessException($message);
    }
}
