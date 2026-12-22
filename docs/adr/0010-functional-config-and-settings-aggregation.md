# ADR-0010: Functional Aggregation of `config.yaml` and Web Settings Console

## Status

Proposed (amends config layout, secret list, reload boundaries, and settings navigation in [ADR-0003](./0003-config-yaml-as-web-source-of-truth.md), [ADR-0004](./0004-web-console-config-reload-and-secret-policy.md), and [ADR-0006](./0006-multi-drive-library-and-local-media-db.md))

## Context

`config.yaml` and the Web `/settings` console grew to 11 flat top-level sections (`drives`, `pan115`, `pan1`, `library`, `tmdb`, `openai`, `telegram`, `emby`, `emby_proxy`, `media_server`, `console`), creating five structural issues:

1. **Naming and semantic ambiguity in `config.yaml`**: Top-level `pan115` (anonymous **Share Link Parser** rate limit) and `pan1` (**Community Source**) sit next to `drives` (which already contains `provider: pan115`), while tiny 1–3 field sections (`library`, `tmdb`, `openai`, `pan115`) fragment the file and `openai` implies OpenAI vendor lock-in despite supporting any OpenAI-compatible LLM endpoint.
2. **Hardcoded single community site**: `pan1` is modeled as a singleton object, blocking future integration of additional sharing forum/community sites.
3. **Coupled Telegram ingest and outbound notifications**: `telegram` conflates **Inbound Message Source** polling with **Notification Channel** delivery, preventing users from routing asynchronous notifications to `ntfy` or other channels independently of Telegram Bot polling.
4. **Duplicated Emby connection credentials**: `emby` (`server_url`, `api_key`) and `emby_proxy` (`upstream_base_url`, `api_key`) require entering the same Emby endpoint and API key twice.
5. **Unbalanced Settings navigation**: `messaging` holds only one card (`telegram`), while `playback` mixes Emby/STRM playback settings with the unrelated read-only `console` listener card.

## Decision

### 1. Re-aggregate `config.yaml` into 6 functional top-level blocks plus read-only `console`

```yaml
drives: [...]                 # 1. Library Drives (multi-instance list)

sources:                      # 2. Inbound sources & parsers
  telegram:                   # Inbound Message Source (polling & interactive replies)
    enabled: false
    bot_token: ""
    user_id: 0
    api_url: ""
  sites:                      # Multi-site Community Sources (replaces singleton pan1)
    - id: pan1-main
      name: "123 分享社区"
      provider: pan1
      enabled: true
      base_url: "https://123panfx.com"
      cookie: ""
      reply_message: "感谢分享,太棒了！"
  parsers:                    # Share Link Parsers (replaces top-level pan115)
    pan115:
      request_interval_ms: 1500

notifications:                # 3. Outbound Notification Channels (multi-instance list)
  - id: tg-main
    name: "Telegram 通知"
    provider: telegram        # Future: ntfy, etc.
    enabled: true
    use_source_bot: true      # Reuse sources.telegram credentials or override explicitly
    bot_token: ""
    chat_id: 0
    api_url: ""

metadata:                     # 4. Identification & metadata
  tmdb:
    api_key: ""
  llm:                        # Replaces openai (OpenAI-compatible LLM title fallback)
    api_key: ""
    base_url: ""
    model: ""

media:                        # 5. Media Library output, STRM server & Emby
  local_path: ""              # Replaces library.local_path
  server:                     # Replaces media_server
    host: 0.0.0.0
    port: 3100
    advertise_base_url: ""
    strm_path_prefix: "/d"
  emby:                       # Merges emby + emby_proxy with shared credentials
    server_url: "http://127.0.0.1:8096"
    api_key: ""
    notify:
      enable: false
      path_mapping:
        local_prefix: ""
        emby_prefix: ""
    proxy:
      enable: false
      host: 0.0.0.0
      port: 8097

console:                      # 6. Read-only in Web UI
  enable: true
  host: 0.0.0.0
  port: 3200
```

- **Fail-fast upgrade check (no silent legacy drop)**: Because single-operator deployments do not carry a legacy flat-YAML compatibility shim (consistent with [ADR-0006](./0006-multi-drive-library-and-local-media-db.md)), loading `config.yaml` detects removed legacy top-level keys (`pan1`, `pan115`, `tmdb`, `openai`, `library`, `media_server`, `emby_proxy`, `telegram`) and fails loudly with clear migration guidance rather than silently discarding them on the next Web save.

### 2. Decouple Inbound Message Source (`sources.telegram`) from Notification Channels (`notifications`)

- **In-band vs async delivery**: Interactive replies during Telegram DM/command sessions (`reply_to` original messages) belong to `sources.telegram`. Asynchronous import/system notifications (previously dispatched via `EventBusPublisher` directly to Telegram) route exclusively to enabled entries in `notifications`.
- **Independent lifecycles**: Disabling `sources.telegram.enabled` stops Bot long-polling while still allowing `notifications` (including a Telegram `notifications` channel with `use_source_bot: true` or standalone credentials) to send outbound alerts. Conversely, `sources.telegram` can remain active while async notifications route solely to non-Telegram channels such as `ntfy`.
- **Implementation scope**: This ADR establishes the multi-channel `notifications` schema, Web UI CRUD/testing layout, and Telegram channel migration first; `ntfy` and additional channel adapters plug into this abstraction in subsequent increments.

### 3. Merge `emby` and `emby_proxy` under `media.emby` without mixing reload semantics

- `media.emby` shares one `server_url` and `api_key` across incremental library refresh (`notify`) and playback 302 rewriting (`proxy`), eliminating duplicate credential entry.
- **Layered reload preservation**: `media.emby.server_url`, `media.emby.api_key`, and `media.emby.notify` hot-reload immediately (with `EmbyProxyContext` reading live `server_url` / `api_key` updates or only flagging restart when `proxy` listener fields change); only changes to `media.emby.proxy.{enable, host, port}` (and `media.server`) require a process restart.
- Small sibling hot-reload sections within one functional domain (`metadata.tmdb` + `metadata.llm`; `sources.sites` / `sources.parsers`) may be grouped into cohesive UI forms, while hot-reload sections and restart-required sections (`media.server`, `media.emby.proxy.{enable, host, port}`) remain cleanly separated in save actions or restart badges.

### 4. Restructure `/settings` into 5 functional tabs and compact `console` info

The Web Settings left rail comprises 5 substantive functional groups:

1. **媒体网盘** (`drives`) — Library Drive CRUD, priority ordering, and Drive Authorization.
2. **来源与解析** (`sources`) — `sources.telegram` inbound toggle/credentials, multi-site `sources.sites` list, and `sources.parsers` rate-limit rules.
3. **通知渠道** (`notifications`) — Multi-channel outbound notification list (Telegram channel first; extensible for `ntfy` etc.) with per-channel connectivity testing.
4. **识别与元数据** (`metadata`) — Merged TMDB + LLM title-parsing configuration and connectivity checks.
5. **媒体库与播放** (`media`) — `media.local_path` (hot-reload), `media.server` (STRM redirect service, restart-required), and unified `media.emby` (shared connection + `notify` + `proxy`).

The read-only `console` listener summary (`enable`, `host`, `port`) moves out of the main functional tabs into a compact status/info entry (alongside the config file path footer/modal in the settings shell), keeping every primary tab focused on operator-editable workflows. When future global operational settings (e.g., log level, retention) are introduced, a dedicated "系统与服务" tab can be promoted cleanly.

## Considered Options

- **Keep `config.yaml` flat and regroup only the Web UI**: Rejected because `pan1`/`pan115` naming ambiguity, duplicate Emby credentials, singleton community site, and coupled `telegram` schema would persist in YAML and block multi-site / multi-channel extensibility.
- **Keep a 6th "系统与服务" tab solely for read-only `console`**: Rejected to avoid repeating the current single-card empty-tab problem (`messaging`).
- **Keep silent ignore of unknown top-level keys on load**: Rejected because upgrading an existing flat `config.yaml` would appear empty and risk overwriting secrets on save.

## Consequences

- `AppConfig`, `ConfigCoordinator`, HTTP `/api/config/*`, CLI consumers, `SettingsPage`, and integration checks will migrate together to the 6-block `config.yaml` schema and 5-tab `/settings` IA.
- Existing deployments upgrading across this change must restructure their `config.yaml` according to the fail-fast migration message before starting.
- Adding future community sites (under `sources.sites`) or notification channels such as `ntfy` (under `notifications`) requires no further top-level `config.yaml` or `/settings` navigation restructuring.
