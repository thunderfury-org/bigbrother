# Testing Seams & Quirks

Non-obvious test constraints and third-party wire behaviors to know before writing integration tests.

## Cargo Target & Test Invocation

- `bigbrother` is a binary-only crate (`src/main.rs`, no `lib.rs`) with no top-level `tests/` directory; all unit and integration tests live under `src/` (`#[cfg(test)]` or `*_tests.rs`). Run filtered tests with `cargo test <filter>` or `cargo test -- <filter1> <filter2>`, never `cargo test --lib`.

## Parallel E2E Server Tests (`src/interface/cli/server_tests.rs`)

- Tests run concurrently in one binary. Only `server_starts_from_empty_data_dir_with_console_enabled_and_config_roundtrip` binds default ports `3100` and `3200`. Every other server E2E test must allocate `free_port()` for `media_server` and `console`.

## `teloxide 0.17` Mock Server Quirks

- `polling_default` calls `GetWebhookInfo` (then `DeleteWebhook` if a webhook URL is present), `GetMe`, and loops on `GetUpdates`.
- Graceful shutdown sends a final `GetUpdates` with `timeout = 0` and `limit = 1`; mock responders must reply immediately without draining queued updates so reload/clear tests stay deterministic and fast.
- `ShutdownToken::shutdown()` returns `Err(IdleShutdownError)` if `Dispatcher` has not entered `start_listening` yet (e.g., stalled during `GetWebhookInfo` or `GetMe`), so session runners must fall back to aborting the dispatcher task.
- `teloxide`'s `file_url` pushes `file_path` via `path_segments_mut().push(...)`, which percent-encodes `/` into `%2F`; keep mock `file_path` values single-segment (no `/`).

## `EventBus` Event Names

- Always reference `<T as Event>::NAME` (defined in `src/infrastructure/event/mod.rs` and `src/interface/telegram/file_index.rs`) when querying `SeaOrmEventStore` rather than hardcoding event strings (e.g., `Message::NAME` is `"SendTelegramMessage"`).
