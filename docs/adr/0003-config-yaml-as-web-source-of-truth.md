# ADR-0003: Configuration YAML as Single Source of Truth

## Status

Accepted

## Context

All 12 BigBrother configuration sections have historically lived in `<data-dir>/config/config.yaml`, shared across the `server` runtime and CLI subcommands (`share`, `auth pan123`, `search-files`, `telegram-export`). Meanwhile, runtime tokens and sessions (such as Pan123's access and refresh tokens) are cached separately under `<data-dir>/cache/`.

Adding configuration management to the Web console introduced a choice between keeping `config.yaml` as the sole persisted configuration store or migrating configuration partially or wholly into SQLite.

## Decision

### `config.yaml` remains the single source of truth

`<data-dir>/config/config.yaml` remains the authoritative store for all operator configuration. Runtime authorization caches remain under `<data-dir>/cache/` (for example, `cache/pan123/open_api_token.json`).

### Section-scoped validation and atomic normalized write-back

- Web configuration updates are submitted per section and serialized under a backend write lock.
- Each update is fully validated before any write occurs; invalid inputs return HTTP `400` with details and mutate neither disk nor runtime state.
- Validated updates are serialized via `serde_yaml` as normalized YAML, written to a temporary file in `<data-dir>/config/`, and atomically renamed over `config.yaml` (creating `<data-dir>/config/` automatically if missing).
- Web-triggered writes do not preserve hand-written YAML comments; field explanations and hints are instead provided in the Web console UI.

## Considered Options

- **Move business configuration to SQLite while keeping bootstrap listeners in `config.yaml`**: Rejected because splitting configuration across two stores creates precedence ambiguity, breaks parity with CLI subcommands and hand-edited YAML, and complicates Docker volume backups.
- **Migrate all configuration into SQLite**: Rejected because listener and data-directory bootstrap still require early configuration before database setup, and because it breaks established file-based deployment workflows.
- **Comment-preserving text patching of `config.yaml`**: Rejected as fragile without mature AST-preserving YAML editing support in Rust.

## Consequences

- `server` and CLI subcommands continue sharing one configuration file with no synchronization layer between YAML and SQLite.
- Hand-written inline comments in `config.yaml` are discarded the first time configuration is saved through the Web console, yielding clean normalized YAML.
- Unused or deprecated legacy sections (such as leftover `pan189` blocks) are ignored on load and dropped on the next normalized write.
