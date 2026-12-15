# ADR-0004: Web Console Configuration Reload, Default Enablement, and Secret Policy

## Status

Accepted

## Context

Supporting zero-configuration onboarding and managing drive authorization, external integrations, and service settings from the Web console surfaces three coupled constraints:

1. Historically, `console.enable` defaulted to `false`, leaving fresh deployments with an empty data directory without a Web UI.
2. The Web console has no built-in user authentication, yet configuration management touches passwords, cookies, API keys, and bot tokens as well as listener ports that could lock out the console itself.
3. Business clients and Telegram polling can be reconfigured cleanly at runtime, whereas HTTP server bindings are established at process startup.

## Decision

### Default-enabled console and self-lockout guardrail

- Change `console.enable` default from `false` to `true` (default bind `0.0.0.0:3200`) so starting from an empty data directory immediately exposes the Web console for onboarding.
- Keep the `console` configuration section read-only in the Web UI (changes must be edited in `config.yaml` and applied via restart) so operators cannot disable the console or misbind its listener and lock themselves out.

### Trusted-network assumption and write-only secrets

- Do not add built-in Web login authentication in this iteration; the console continues to assume deployment behind a trusted network, Tailscale, or an authenticating reverse proxy.
- Enforce strict write-only and masked handling for all 7 secret fields (`pan123.password`, `pan1.cookie`, `tmdb.api_key`, `openai.api_key`, `telegram.bot_token`, `emby.api_key`, `emby_proxy.api_key`), while treating `pan123.username` as a non-secret identifier:
  - Read endpoints never return plaintext secrets; each secret returns `{ configured, preview }`, where keys, tokens, and cookies expose only a short masked summary and `pan123.password` always returns `preview: null`.
  - Write endpoints use tri-state semantics (`keep`, `set(value)`, `clear`) so blank inputs preserve existing secrets while explicit clearing remains supported.

### Layered reload semantics

- **Hot-reloaded immediately on save**: `pan123`, `pan115`, `pan1`, `tmdb`, `openai`, `emby`, `library`, and `telegram`. When `telegram.bot_token` is empty, the Telegram runtime stays idle without retry log spam; when updated, it restarts its polling dispatcher and refreshes outbound and document-download handles automatically.
- **Restart-required sections**: `media_server` (the entire section, including `advertise_base_url`, to avoid split reload semantics within one section), `emby_proxy`, and `console` (read-only). Pending-restart banners are computed dynamically by comparing current on-disk configuration against the startup snapshot.
- **In-flight task isolation**: Active imports and STRM syncs use snapshot-per-operation so saving configuration neither interrupts running jobs nor blocks updates.

### Pan123 authorization and connectivity checks

- Keep Pan123's single authorization mechanism (`username` + `password` + `auth_server_base_url` with cached `refresh_token` renewal and headless OAuth fallback); do not introduce parallel manual-token or browser-OAuth flows.
- Expose Pan123 authorization status, connection testing, force re-authorization (sharing application logic with `bigbrother auth pan123`), and token cache clearing in the Web console. Saving credentials never triggers external login automatically; changing `username` or `auth_server_base_url` automatically clears cached tokens and `PanLibraryGateway`'s directory cache to prevent cross-account contamination.
- Provide read-only connectivity tests against currently saved configuration for `pan1` (homepage `var uid > 0` check), `tmdb`, `openai`, `emby`, and `telegram` (`getMe`).

### Console navigation

- Add a single top-level navigation item, `系统设置` (`/settings`), organized as a left navigation rail (collapsing to a horizontal strip on mobile) with `网盘与来源` (Drive & Sources, featuring unified Pan123 authorization and credentials) as the first group, paired with a unified top readiness strip that surfaces Pan123 authorization attention and pending-restart notices.

## Considered Options

- **Add built-in Web login authentication**: Deferred to keep configuration onboarding decoupled from user and session management; mitigated by strict write-only secret handling.
- **Require restart for all configuration or hot-rebind HTTP listeners in-process**: Rejected because requiring restarts for every key/credential change defeats zero-restart onboarding, while hot-rebinding the console HTTP listener risks severing the active request.
- **Support multiple parallel Pan123 auth mechanisms**: Rejected to avoid maintaining diverging credential and token lifecycles.

## Consequences

- Fresh deployments can start with an empty data directory, configure all integrations in the Web UI, verify connectivity, and run without restarting unless `media_server` or `emby_proxy` listener settings are changed.
- Existing deployments without an explicit `console:` block in `config.yaml` will have the Web console enabled on `0.0.0.0:3200` unless `console.enable: false` is set; any deployment reachable outside a private network must be protected by reverse-proxy authentication.
