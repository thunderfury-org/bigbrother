# ADR-0012: EventBus Delivery Isolation, Bounded Retry, and Per-Channel Cooldown

## Status

Accepted (target: #242; builds on [ADR-0010](./0010-functional-config-and-settings-aggregation.md), [ADR-0011](./0011-workspace-modular-architecture.md), and #243)

## Context

After #243 decoupled notification orchestration into `src/runtime/notifications.rs` and evolved the notification event contract (`SendNotification`), four reliability bottlenecks remain in the durable `EventBus`:

1. **In-place infinite serial retry causes head-of-line blocking**: `EventWorker::drain_with_handler` (`crates/infra/src/event_bus/worker.rs`) processes pending events sequentially; on any `err.is_retryable()` error, an inner loop sleeps 5 seconds and retries the same row indefinitely with no exponential backoff, no `max_attempts`, and no `next_attempt_at` rescheduling. Both `SendNotification` and `ProcessMediaSources` share this worker model.
2. **Binary `ack` schema loses terminal diagnostics and grows unbounded**: The SQLite `event` table stores only `ack: bool` (indexed by `idx-name-ack`), cannot distinguish succeeded deliveries from permanent failures or retry-exhausted drops, and never prunes terminal rows.
3. **Interactive replies still share the notification queue**: `SendNotification` (`bigbrother-application::ports::Message`) still conflates **Inbound Message Source** Telegram `reply_to` **Interactive Replies** with multi-channel **Notification Channel** broadcasts and targeted channel retries (`Message::for_channel_retry`). This forces `NotificationDeliveryContext` to hold `TelegramRuntimeHandle` and lets outbound channel outages stall Telegram bot conversations.
4. **Slow/timing-out channels degrade healthy channels under bursts**: Multi-channel broadcasts use `join_all` in `src/runtime/notifications.rs`. When one channel stalls on a 10-second HTTP timeout (such as a self-hosted `ntfy` outage), even rescheduled retries cannot prevent every new broadcast during a burst (e.g., #240 Emby library scans) from waiting 10 seconds per event before healthy channels finish.

## Considered Options

1. **Interactive reply isolation**
   - *Selected — Dedicated durable `SendTelegramReply` event and worker in `bigbrother-telegram`*: Keeps at-least-once retry semantics for transient Telegram errors while isolating **Interactive Replies** from **Notification Channel** queues and removing `TelegramRuntimeHandle` from `NotificationDeliveryContext`.
   - *Rejected — Same `Message` struct with two event names*: Preserves an overloaded contract (`reply_to` alongside `channel_id`, `title`, `priority`, `tags`, `click_url`) and keeps `NotificationDeliveryContext` coupled to Telegram ingress.
   - *Rejected — Direct unqueued send (like `/delete`)*: Zero queue coupling, but drops operator confirmations on transient network blips.
2. **EventBus retry scope**
   - *Selected — Unified non-blocking delayed rescheduling with per-subscription `RetryPolicy`*: Solves head-of-line blocking and infinite polling consistently across `SendNotification`, `SendTelegramReply`, and `ProcessMediaSources` while tuning backoff and caps per workload.
   - *Rejected — Notification-only retry enhancement*: Leaves `ProcessMediaSources` stuck in infinite 5-second in-place retries, allowing one broken share link to block all subsequent imports.
   - *Rejected — One global hardcoded policy*: Fails to reflect the tighter latency budget of **Interactive Replies** versus asynchronous imports and broadcasts.
3. **Multi-channel timeout and burst isolation**
   - *Selected — Queue-level delayed rescheduling plus in-memory per-channel exponential cooldown*: Keeps happy-path delivery at one `event` row per broadcast while ensuring bursts skip timing-out channels immediately and isolate healthy channels.
   - *Rejected — Queue-level rescheduling alone*: Handles fast 503/429 responses, but every new broadcast in a burst still waits on a 10-second timeout.
   - *Rejected — Eager per-channel fan-out with per-channel workers*: Strongest isolation, but multiplies happy-path SQLite writes by N channels and adds dynamic worker lifecycle management for hot-reloaded channels.
4. **Cooldown fast-fail attempt counting**
   - *Selected — Cooldown-skipped targeted retries fail fast in 0 ms and consume 1 attempt*: Guarantees at most one real probe per cooldown window while ensuring backlogged events converge to `dead_letter` during prolonged outages.
   - *Rejected — Defer `next_attempt_at` without incrementing `attempts`*: Risks unbounded queue retention when a channel stays down for hours.
5. **Terminal event persistence and observability**
   - *Selected — Explicit `status` (`pending` / `succeeded` / `dead_letter`), `attempts`, `next_attempt_at`, and truncated/redacted `last_error` in SQLite plus structured `error!` logs and periodic pruning (no Web Console UI/API in #242)*: Preserves operational diagnostics and avoids a second disruptive schema change later without expanding #242's scope.
   - *Rejected — Keep `ack: bool` only*: Makes succeeded deliveries indistinguishable from dropped/exhausted failures in SQLite.
   - *Rejected — Bundle Console/CLI dead-letter inspection and replay into #242*: Couples UI/API scope onto the queue reliability fix.
6. **Retry configuration and upstream `Retry-After`**
   - *Selected — Built-in sensible defaults and exponential backoff + jitter without expanding `AppError`*: Leaves #239 notification config schema and Web settings API untouched and avoids evolving the `AppError` enum for rare long-window rate limits.
   - *Rejected — Expose retry knobs in `config.yaml`*: Adds configuration surface area before real operational demand exists.
   - *Rejected — Extend `AppError` (or handler return types) to propagate `Retry-After` durations*: Complicates error conversions across crates for marginal benefit over exponential backoff with jitter.

## Decision

### 1. Split Interactive Replies from Outbound Notifications

- Define `TelegramReply` (`Event::NAME = "SendTelegramReply"`, payload `{ message: String, reply_to: i32, chat_id: Option<i64> }`, where `chat_id` is populated for non-private/group chats `chat_id < 0` and falls back to `sources.telegram.user_id` for private DMs and legacy migrated rows) and its consumer `on_send_telegram_reply` inside `bigbrother-telegram` alongside `ProcessMediaSources`.
- Remove `reply_to` from `bigbrother-application::ports::Message` (`SendNotification`) and remove `TelegramRuntimeHandle` from `NotificationDeliveryContext`.
- Add an idempotent SeaORM migration moving pending `SendNotification` rows where `json_extract(payload, '$.reply_to') IS NOT NULL` to `SendTelegramReply` while leaving the JSON payload unchanged for lossless deserialization.

### 2. Non-Blocking EventBus Rescheduling, Per-Subscription `RetryPolicy`, and Exhaustion Hook

- `EventWorker` queries only due rows (`status = 'pending' AND next_attempt_at <= now`) and sleeps until the earliest pending `next_attempt_at`, selecting against `watch::Receiver::changed()` so new publishes wake the worker immediately without fixed polling.
- `attempts` counts total executed attempts (initial `0`, incremented on execution failure). On a retryable error:
  - If `attempts < max_attempts`, reschedule `next_attempt_at` using `min(base * 2^(attempts - 1), max_backoff)` with ±20% jitter, persist `last_error`, and yield the queue so healthy rows proceed.
  - If `attempts >= max_attempts`, transition the row to `dead_letter`, emit a structured `error!` log, and invoke an optional `on_exhausted` callback registered by the subscriber.
- Built-in default policies (no `config.yaml` additions; no `AppError` changes for `Retry-After`):
  - `SendNotification`: `max_attempts = 7`, `base = 5s`, `max_backoff = 5m` (~5 min total coverage).
  - `SendTelegramReply`: `max_attempts = 4`, `base = 3s`, `max_backoff = 30s` (~21 s total coverage).
  - `ProcessMediaSources`: `max_attempts = 6`, `base = 10s`, `max_backoff = 5m` (~5 min total coverage).
- `ProcessMediaSources` attaches an `on_exhausted` hook to remove any staged `staged_document_key` `.bin` file from `TelegramDocumentStage` and send a failure notice via `send_import_error`.

### 3. In-Memory Per-Channel Cooldown in `NotificationDeliveryContext`

- The first retryable failure on a **Notification Channel** starts an in-memory cooldown at `10s`, doubling on consecutive failures up to `5m`. Any successful delivery to that channel or a `Notifications` / `SourcesTelegram` config hot-reload immediately clears its cooldown state.
- During multi-channel broadcasts (`channel_id: None`), healthy channels deliver immediately while channels currently in cooldown are skipped synchronously and re-enqueued as targeted `Message::for_channel_retry(channel_id)` events with `next_attempt_at = cooldown_until` and `attempts = 0`. When *all* deliverable channels are in cooldown (including single-channel deployments), the broadcast returns a retryable error / reschedules in place instead of spawning fresh `attempts = 0` rows so attempt counts never reset.
- For targeted retries (`channel_id: Some(id)`), once `cooldown_until` elapses the first due event probes the channel (half-open). If that probe fails and extends cooldown, subsequent due targeted events for that channel fail fast in 0 ms without issuing HTTP requests, increment `attempts`, and reschedule to `max(backoff, cooldown_until)`.

### 4. Explicit `event` Table Lifecycle and Periodic Pruning

- Migrate the `event` table to add `status` (`pending` / `succeeded` / `dead_letter`), `attempts` (default `0`), `next_attempt_at`, and nullable `last_error` (truncated to ≤500 characters and redacted). Backfill `ack = true` to `succeeded` and `ack = false` to `pending` with `next_attempt_at = create_time`; drop `idx-name-ack` and the redundant `ack` column to prevent dual-state drift; add a composite index on `(name, status, next_attempt_at, id)`.
- Non-retryable handler errors, malformed JSON payloads, and retry-exhausted failures all terminate in `dead_letter` with `last_error` and structured `error!` logs.
- Extend the existing 12-hour background cleanup task in `src/runtime/server.rs` to prune `succeeded` rows older than **7 days** and `dead_letter` rows older than **30 days**.

## Consequences

- Healthy **Notification Channels** and Telegram **Interactive Replies** stay responsive during single-channel 503/429/10s-timeout outages and Emby library-scan bursts (#240).
- Strict global FIFO ordering is intentionally relaxed for delayed retries so healthy events advance without head-of-line blocking; at-least-once crash/restart delivery semantics remain unchanged.
- Per-channel cooldown state lives strictly in process memory and resets on restart or config reload, avoiding stale persisted circuit-breaker state.
- Notification config schema and Web settings API from #239 remain unchanged; `dead_letter` rows remain inspectable in SQLite for troubleshooting and future Console/CLI tooling without coupling UI work into #242.
