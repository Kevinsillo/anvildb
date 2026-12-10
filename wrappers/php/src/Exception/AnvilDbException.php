<?php

declare(strict_types=1);

namespace AnvilDb\Exception;

/**
 * Base exception for all AnvilDB errors.
 */
class AnvilDbException extends \RuntimeException
{
    // Values of getCode() for engine errors (see docs/error-codes.md in the core)
    public const COLLECTION_NOT_FOUND = 1200;
    public const COLLECTION_ALREADY_EXISTS = 1201;
    public const DOCUMENT_NOT_FOUND = 1300;
    public const DUPLICATE_KEY = 1301;
    public const VALIDATION = 1400;
}
