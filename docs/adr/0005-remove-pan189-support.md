# ADR-0005: Remove Tianyi Cloud (Pan189) Support

## Status

Accepted

## Context

BigBrother previously supported Tianyi Cloud (`pan189`) share-link resolution and authenticated `.cas` rapid-transfer downloads via PC session login and `COOKIE_LOGIN_USER` caching. In practice, Tianyi's PC login flow frequently triggers `-133` secondary device-lock verification failures, imposing ongoing maintenance cost and complicating the Web configuration and drive-authorization model.

## Decision

### Completely remove Pan189 functionality

- Delete the `pan189` API client, share-link resolver, `.cas` download login flow, `pan189` configuration section, and user-facing `pan189` prompts and documentation.
- Narrow **Supported Share Links** to Pan123 and Pan115.

### Backward tolerance for existing data

- `config.yaml` deserialization continues to silently ignore leftover `pan189:` sections so existing configuration files do not fail to parse on startup.
- Historical SQLite `import_record` rows with `source_kind = "pan189"` remain readable without error (falling back via existing unknown-kind handling or preserving display compatibility).

## Considered Options

- **Keep anonymous `pan189` share listing while removing only `pan189` login and `.cas` downloads**: Rejected because partial support creates confusing failures on `.cas` shares while still requiring `pan189` share parser maintenance.
- **Add QR-code or manual cookie authentication for `pan189` in the Web console**: Rejected because the operational value did not justify building and maintaining a dedicated login flow.

## Consequences

- Eliminates `-133` device-lock troubleshooting and keeps Web drive authorization cleanly scoped to Pan123 (plus the `pan1` community cookie).
- Future `cloud.189.cn` URLs are treated as **Unsupported Links** and ignored during source extraction (with private Telegram DMs reporting no valid media source).
- Leftover `pan189` sections in existing `config.yaml` files are ignored on load and omitted when configuration is next saved through the Web console.
