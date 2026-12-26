# ADR-0013: Emby Webhook Ingress, Auth Boundary, and In-Memory Episode Aggregation

## Status

Proposed (target: #240; builds on [ADR-0004](./0004-web-console-config-reload-and-secret-policy.md), [ADR-0010](./0010-functional-config-and-settings-aggregation.md), [ADR-0012](./0012-event-bus-delivery-isolation-and-bounded-retry.md), and #243)

## Context

Issue #240 adds inbound **Emby Webhook** handling so BigBrother can forward Emby `library.new` media notifications across configured **Notification Channels** (Telegram, `ntfy`, etc.). Five design tensions require explicit architectural decisions before implementation:

1. **Ingress listener choice**: `bigbrother server` runs up to three HTTP listeners—`media.server` (`:3100`, always enabled, STRM 302 playback redirects), `console` (`:3200`, default enabled per ADR-0004, management APIs + Web UI), and `media.emby.proxy` (`:8097`, disabled by default). Once configured in Emby, the webhook URL becomes an external operator contract.
2. **Emby Webhook plugin auth constraints**: Emby's official Webhook plugin UI supports `multipart/form-data` (`data` JSON field) and `application/json` (4.8+), but does not support custom HTTP request headers—operators typically pass a shared token in the query string (`?token=...`), which `crates/http/src/log.rs` currently logs verbatim.
3. **Whole-season scan bursts vs timeliness**: Emby emits one `library.new` POST per episode during a season scan. Forwarding 1:1 floods Telegram and `ntfy`; overly long debounce windows delay single-episode weekly alerts; persisting a staging table adds database complexity for a 5–30 second transient buffer.
4. **Notification independence and payload boundary**: BigBrother already sends **Media Library** import completion alerts when writing `.strm` files, whereas Emby callbacks reflect Emby indexing/scraping readiness (including media added outside BigBrother). Meanwhile `media.emby.server_url` is frequently a LAN/loopback address unsuitable as a mobile `click_url`, and calling Emby/TMDB APIs adds latency and couples webhooks to `media.emby.api_key`.
5. **Terminology and config namespace collision**: `media.emby.notify` is already occupied by outbound **Emby Library Refresh** hooks (BigBrother → Emby), and `sources.*` represents **Inbound Message Sources** that yield **Media Sources**.

## Considered Options

1. **HTTP listener placement**
   - *Selected — Mount `POST /api/webhooks/emby` on `console` (`:3200`)*: Isolates webhook ingress on the control/API plane so deployments exposing `media.server` (`:3100`) to external playback clients do not expose webhook endpoints.
   - *Rejected — Mount on `media.server` (`:3100`)*: Always on even when `console.enable: false`, but mixes playback 302 redirects and inbound control callbacks on one listener.
   - *Rejected — Dedicated 4th HTTP listener*: Unnecessary port and firewall overhead for a single endpoint.
2. **Episode burst aggregation vs timeliness**
   - *Selected — Built-in in-memory `5s` sliding debounce + `30s` max-wait per `(server_id, series_key, season_number)`, flushed on graceful shutdown*: Keeps weekly single-episode notifications nearly immediate (`5s`), collapses bursty double-episode and season scans into concise per-season summaries (`S01 E01-E24`) while intentionally splitting slow scans (>5s gap or >30s total span) into a small number of bounded batch summaries rather than delaying indefinitely, and avoids SQLite debounce staging tables or extra `config.yaml` tuning knobs.
   - *Rejected — Longer `15s` / `60s` window*: Adds noticeable latency to single-episode drops.
   - *Rejected — Leading-edge immediate + trailing summary*: Zero delay for single episodes, but awkwardly splits double-episode and whole-season drops into two notifications (`E01` + `E02-E24`).
   - *Rejected — 1:1 immediate passthrough*: Zero delay and stateless, but spams channels during whole-season scans.
   - *Rejected — SQLite aggregation staging table*: Disproportionate schema and migration overhead for a 5–30 second transient window.
3. **Metadata enrichment, deduplication, and `click_url`**
   - *Selected — Payload-only text notifications reusing #243 `Message` (`click_url: None`, no server name line), independent of BigBrother import alerts*: Zero external API latency, works without `media.emby.api_key`, never leaks unreachable LAN `server_url` links, and covers manually added Emby media cleanly.
   - *Rejected — Cross-system suppression against BigBrother import records*: Blurs distinct lifecycle stages (STRM import vs Emby scraped/playable) and introduces fragile path/TMDB correlation.
   - *Rejected — Calling Emby/TMDB APIs or adding poster attachments / `public_url` `click_url` in #240*: Expands scope beyond #243's structured text contract and can be layered later if needed.

## Decision

### 1. Config Schema, Hot Reload, and Auth (`media.emby.webhook`)

- Add `webhook: EmbyWebhookConfig` under `media.emby` (`enable: bool`, default `false`; `token: Option<String>`, write-only masked secret per ADR-0004). Changes under `media.emby.webhook` hot-reload immediately with `media.emby` without triggering `pending_restart_sections`.
- Mount `POST /api/webhooks/emby` on the `console` HTTP server (`:3200`). If `console.enable == false` while `media.emby.webhook.enable == true` at startup, emit a `warn!` log rather than failing startup.
- Request handling rules:
  - When `enable == false`: return `404 Not Found`.
  - When `enable == true` and `token` is empty: accept requests without authentication (matching ADR-0004's trusted-network model).
  - When `enable == true` and `token` is non-empty: verify via constant-time comparison against `?token=` query parameter (for Emby's official Webhook plugin), `X-Webhook-Token` header, or `Authorization: Bearer <token>` header; return `401 Unauthorized` on missing or mismatched tokens.
  - Redact sensitive query parameters (including `token`) in `crates/http/src/log.rs` so webhook tokens never appear in plaintext HTTP access logs.
- In Web `/settings` (`MediaGroup.svelte`), add a hot-reload Webhook subcard under Emby settings strictly obeying ADR-0004's write-only secret policy (read-only callback URL template + client-side draft token generator helper).

### 2. Payload Parsing and Strict `library.new` Scope

- Accept both `application/json` (Emby 4.8+) and `multipart/form-data` (`data` field containing JSON, legacy default) with a bounded body size limit (e.g., 1 MiB). Return `400 Bad Request` on malformed payloads after auth succeeds.
- Process strictly `Event == "library.new"` with `Item.Type` in `{"Movie", "Episode"}`. All other events (including `system.webhooktest`) and other item types (`Series`, `Season`, `Audio`, `MusicAlbum`, `BoxSet`, `Trailer`, `Video`, etc.) are logged and ignored with `200 OK` without broadcasting to **Notification Channels**.

### 3. In-Memory Episode Aggregation, Movie Dedup, and Graceful Shutdown

- **Movies**: Publish immediately to `EventBus` (`SendNotification`) with a built-in **60-second** in-memory `(server_id, item_id)` deduplication window to suppress duplicate callbacks from rapid Emby refresh triggers.
- **Episodes**: Aggregate in memory by `(server_id, series_key, season_number)` using built-in defaults (**5-second** sliding debounce, **30-second** max-wait cap from first episode in the batch). When either the quiet gap or the 30-second cap elapses, flush the current batch and let later episodes start a new batch (so slow multi-minute season scans emit a small number of bounded batch summaries rather than blocking indefinitely). Expand `IndexNumber..=IndexNumberEnd` ranges, deduplicate episode numbers, and format ranges with `format_episodes`. If `SeriesId`/`SeriesName`, season number, or episode number is missing, bypass aggregation and publish immediately so no episode is silently dropped.
- **Shutdown boundary**: On graceful shutdown (`shutdown_rx`), flush all pending in-memory episode batches into the durable SQLite `EventBus` before stopping `EventBus` workers. Loss of ≤30 seconds of buffered episodes on hard `SIGKILL` is an accepted trade-off.

### 4. Structured Notification Contract

- Reuse #243 `Message` directly (`priority: None` to inherit channel defaults, `click_url: None`, no Emby server name line):
  - Movies: `title = "Emby 电影入库"`, `tags = ["emby", "movie"]`, self-contained body with title/(year), optional rating, optional genres, optional 120-char truncated overview.
  - Single episode: `title = "Emby 剧集入库"`, `tags = ["emby", "tv"]`, self-contained body with series name, `SxxExx`, optional episode title, optional 120-char truncated overview.
  - Aggregated episodes: `title = "Emby 剧集入库"`, `tags = ["emby", "tv"]`, concise body with series name, `Sxx`, formatted episode ranges, and episode count (`共 N 集`).

## Consequences

- Operators who disable `console` (`console.enable: false`) cannot receive Emby webhooks until `console` is enabled.
- Deployments exposing `media.server` (`:3100`) publicly for remote players keep their webhook ingress isolated on `console` (`:3200`).
- HTTP access logs across all `bigbrother-http` servers benefit from query-token redaction.
- Future enhancements (optional Emby deep-link `click_url` with an external base URL, poster attachments, or non-`library.new` events) can be added additively without breaking `media.emby.webhook` or `POST /api/webhooks/emby`.
- Slow whole-season scans that span more than 30 seconds or pause over 5 seconds between episodes intentionally split into multiple bounded per-season batch summaries rather than waiting unboundedly for one combined message.
