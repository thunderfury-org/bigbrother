# ADR-0007: Pan115 Direct QR Hybrid Auth and Hash-Only Routing Boundary

## Status

Accepted (amends Pan115 auth and hash-fallback assumptions in [ADR-0006](./0006-multi-drive-library-and-local-media-db.md))

## Context

Implementing `#221` against the verified Pan115 OpenAPI and `p115client` / OpenList protocols revealed three constraints that conflict with the initial assumptions in [ADR-0006](./0006-multi-drive-library-and-local-media-db.md):

1. **No third-party auth server is required for Pan115**: Unlike Pan123, Pan115 OpenAPI PKCE authorization (`/open/authDeviceCode` + `/open/deviceCodeToToken`) and token refresh (`/open/refreshToken`) do not require a `client_secret`, so third-party proxies such as `https://api.oplist.org` are unnecessary. In addition, each `refresh_token` is single-use and invalidated immediately upon refresh.
2. **Official Pan115 OpenAPI lacks share-save APIs**: OpenAPI covers directory listing, path lookup, folder creation, trashing, renaming, and `User-Agent`-aware `downurl` 302 playback, whereas saving a Pan115 **Supported Share Link** (`share/receive`) exists only on Cookie-authenticated endpoints.
3. **Pan115 cannot perform blind hash-only rapid uploads**: OpenAPI `/open/upload/init` typically returns `status == 7` (`sign_check`) for files `>= 1 MiB`, requiring a byte-range SHA1 challenge over the actual source bytes. A **File Index** or hash-only `fslink` carries only the whole-file hash and size.

## Decision

### Direct official QR + PKCE hybrid authorization for Pan115

- Remove `auth_server_base_url` from Pan115's **Drive Credential** configuration (`Pan115DriveConfig`), keeping only an optional `client_id` (defaulting to a built-in public AppID) plus optional manual overrides for `refresh_token` and `cookie`.
- Authenticate Pan115 directly against official 115 endpoints (`passportapi.115.com`, `qrcodeapi.115.com`, `proapi.115.com`, `115cdn.com`) via Web console (`POST /api/drives/{drive_id}/auth/qrcode` & `GET /api/drives/{drive_id}/auth/qrcode/{session_id}`) and CLI (`bigbrother auth pan115`):
  - **Default hybrid single-scan mode**: scan a standalone client QR code (`alipaymini` by default to avoid evicting web/mobile sessions) to obtain a `cookie`, then immediately use that `cookie` server-side to confirm a PKCE `/open/authDeviceCode` challenge and mint OpenAPI `(access_token, refresh_token)` (falling back to a PKCE QR code if auto-confirmation fails).
  - **Optional OpenAPI-only mode**: scan a PKCE QR code directly without storing a `cookie`.
- Split per-drive **Drive Authorization** caches under `<data-dir>/cache/drives/<drive_id>/` into `open_api_token.json` (rotated OpenAPI token pair) and `web_session.json` (QR-acquired `cookie`, overridden if a manual `cookie` is configured in `config.yaml`).
- Because `refresh_token` rotates on single use and `config.yaml` remains static per [ADR-0003](./0003-config-yaml-as-web-source-of-truth.md), Pan115 `force_reauthorize` refreshes with the latest known `refresh_token` rather than deleting `open_api_token.json` first; only `clear_auth_cache` or changing `client_id` / replacing the manual `refresh_token` wipes cached OpenAPI tokens, while invalidating `web_session.json` on cookie expiry never disturbs OpenAPI authorization.

### Cookie-gated same-provider share save and Pan123-only hash rapid upload

- Route Pan115 **Supported Share Links** only to enabled Pan115 **Library Drives** that currently hold a `cookie` (manual or `web_session.json`). Drives without a `cookie` still handle directory sync, deletion, subtitle download, and `User-Agent`-aware 302 playback; if no enabled Pan115 drive has a `cookie`, return an explicit error requesting QR login or cookie configuration.
- Run `save_from_share` serially per `(drive_id, target_parent_dir_id)`: snapshot OpenAPI `ufile/files` before and after `share/receive` to resolve `(file_id, pick_code)` into `provider_meta_json`, and call `/open/ufile/update` if the saved filename differs from `target_file_name`.
- Narrow hash-only rapid upload capability (`Upload` routing for **File Index** / `fslink` and cross-provider fallbacks) to **Pan123 only** (`MD5` and `SHA1`); Pan115 does not implement blind hash-only `upload`. Library Sync continues recording Pan115 files' `SHA1` hashes in `drive_file`.
- Resolve Pan115 playback via `/open/ufile/downurl` using persisted `pick_code` (falling back once to `/open/folder/get_info` if missing), and cap 302 download URL cache TTL using the URL's `t` expiry parameter (`min(30m, t - now - 5m)`).

## Consequences

- Operators configure Pan115 without third-party auth servers or external token copy-pasting in the common path.
- Existing `Pan115DriveConfig` fields/UI/tests referencing `auth_server_base_url` are removed cleanly in the `#221` implementation PR.
- Hash-only sources (`FileIndex`, `fslink`) deterministically route to Pan123 even when a Pan115 drive has higher priority.
- Cross-drive source-byte `Range` transfers into Pan115 remain out of scope for `#221` and would require a future explicit streaming/range-challenge port if needed.
