# AnvilDB Documentation

## Getting Started

- [Development Guide](development.md) — Setup, project layout, building from source

## Core

- [Architecture](architecture.md) — Driver system (FFI + Process), storage, write buffer, compression, encryption, joins, indexes
- [C API Reference](c-api.md) — All `extern "C"` functions, parameters, return values
- [Error Codes](error-codes.md) — Numeric error codes and warning system

## Contributing

- [Testing](testing.md) — Running and writing tests (Rust + PHP)
- [CI/CD](ci-cd.md) — GitHub Actions, releases, cross-compilation, subtree split
- [Wrapper Development](wrapper-development.md) — Creating wrappers for new languages
- [Contributing Guide](../CONTRIBUTING.md) — Issues, PRs, commit conventions, code style

## Wrapper Documentation

Each wrapper has its own documentation in its directory:

- [PHP Wrapper](../wrappers/php/README.md) — Installation, quick start, API reference
