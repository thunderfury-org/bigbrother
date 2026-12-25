# Testing Seams & Quirks

Non-obvious test constraints and third-party wire behaviors to know before writing integration tests.

## Cargo Targets & Test Invocation

- The workspace has 8 library crates under `crates/` plus root package `bigbrother` (`src/main.rs` + `src/lib.rs`) and a **single** full-stack integration test binary at `tests/e2e/main.rs`.
- Run fast unit tests across all crates with `cargo test --workspace --lib` (or target one crate with `cargo test -p <crate> <filter>`).
- Run full-stack and DB-backed E2E suites with `cargo test --test e2e` (filter with `cargo test --test e2e -- <filter>`).
- `bigbrother-http` and `bigbrother-telegram` unit tests use in-memory port fakes (`crates/http/src/test_support.rs`, `crates/telegram/src/test_support.rs`) with zero `bigbrother-infra` / `sea-orm` dev-dependencies.
- Full-stack E2E tests configure mock upstream endpoints via the public `EndpointOverrides` / `ServerRuntimeOptions` structs exposed from `src/lib.rs` (no `#[cfg(test)]` endpoint hooks inside `src/`).

## Parallel E2E Server Tests (`tests/e2e/`)

- `tests/e2e/main.rs` consolidates `server_config.rs`, `server_telegram.rs`, `server_auth.rs`, `server_media.rs`, `server_pan115.rs`, `server_quark.rs`, `import_workflow.rs`, `playback.rs`, and `sync_strm_db.rs`, sharing fixtures in `tests/e2e/common/mod.rs`.
- Tests run concurrently in one binary. Only `server_starts_from_empty_data_dir_with_console_enabled_and_config_roundtrip` (`tests/e2e/server_config.rs`) binds default ports `3100` and `3200`. Every other server E2E test must allocate `free_port()` for `media_server` and `console`.

## `teloxide 0.17` Mock Server Quirks

- `polling_default` calls `GetWebhookInfo` (then `DeleteWebhook` if a webhook URL is present), `GetMe`, and loops on `GetUpdates`.
- Graceful shutdown sends a final `GetUpdates` with `timeout = 0` and `limit = 1`; mock responders must reply immediately without draining queued updates so reload/clear tests stay deterministic and fast.
- `ShutdownToken::shutdown()` returns `Err(IdleShutdownError)` if `Dispatcher` has not entered `start_listening` yet (e.g., stalled during `GetWebhookInfo` or `GetMe`), so session runners must fall back to aborting the dispatcher task.
- `teloxide`'s `file_url` pushes `file_path` via `path_segments_mut().push(...)`, which percent-encodes `/` into `%2F`; keep mock `file_path` values single-segment (no `/`).

## `EventBus` Event Names

- Always reference `<T as Event>::NAME` (defined in `crates/application/src/ports/event_bus.rs` and `crates/telegram/src/file_index.rs`) when querying `SeaOrmEventStore` rather than hardcoding event strings (e.g., `Message::NAME` is `"SendTelegramMessage"`).
