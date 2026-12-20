# ADR-0009: Quark Hybrid Cookie + TV OpenAPI Auth and Hashless Share Boundary

## Status

Accepted (amends Quark auth, rapid-upload, and share-indexing assumptions in [ADR-0006](./0006-multi-drive-library-and-local-media-db.md))

## Context

Designing `#222` against the verified Quark Web/PC (`drive-pc.quark.cn/1/clouddrive`) and Quark TV OpenAPI (`open-api-drive.quark.cn`) wire contracts surfaced four constraints that conflict with the initial placeholders in [ADR-0006](./0006-multi-drive-library-and-local-media-db.md):

1. **Web/PC Cookie direct links cannot play via plain 302**: Cookie-authenticated Web/PC endpoints support all write and management operations (directory listing, folder creation, renaming, deletion, same-provider share save, subtitle download), but `/file/download` original-quality URLs enforce account `Cookie` (including rotating `__puus`), `Referer`, and Quark `User-Agent`. Emby and external media players following a 302 redirect fail without those headers.
2. **Quark TV OpenAPI returns header-free original-quality 302 URLs, but is read-only**: `open-api-drive.quark.cn` shares `fid` with Web/PC and returns header-free original-quality 302 URLs via `GET /file?method=download&group_by=source&fid=...`. However, it has no write or share-save endpoints, and QR code exchange / token refresh requires a TV token signing service (default `http://api.extscreen.com/quarkdrive`).
3. **Quark cannot perform single-hash blind rapid upload**: `/1/clouddrive/file/update/hash` requires both `md5` and `sha1`, whereas BigBrother's **File Fingerprint** and `fslink` carry a single hash. [ADR-0007](./0007-pan115-direct-qr-hybrid-auth-and-hash-routing.md) already narrowed blind hash-only `Upload` routing to Pan123.
4. **Quark share listings no longer expose reliable MD5 hashes**: Anonymous share endpoints (`share/sharepage/token` and `share/sharepage/detail`) work without a cookie when sending `Origin`/`Referer: https://pan.quark.cn`, but generally omit usable MD5 values (previously observed in `#112`).

## Considered Options

For Quark playback:

- **Option A (Selected) — Cookie + Quark TV OpenAPI hybrid auth**: mirrors Pan115's dual-credential architecture in [ADR-0007](./0007-pan115-direct-qr-hybrid-auth-and-hash-routing.md), delivers bandwidth-free original-quality 302 playback, and keeps the TV token service URL configurable.
- **Option B (Rejected) — Cookie-only + server-side streaming proxy**: avoids third-party TV token signing, but consumes server egress bandwidth and breaks `#214`'s no-video-proxy boundary.
- **Option C (Rejected) — Cookie-only + Web transcoded 302 (`/file/v2/play/project`)**: header-free 302, but sacrifices original quality, audio/Dolby tracks, and fails on newly saved files without transcodes.

## Decision

### 1. Hybrid Cookie + Quark TV OpenAPI credentials, isolated caches, and half-authorized degradation

- Extend `QuarkDriveConfig` with write-only secret fields `cookie` and optional `refresh_token`, plus non-secret optional `device_id` (auto-generated and cached on first authorization if left blank) and `tv_auth_server_base_url` (default `http://api.extscreen.com/quarkdrive`), following [ADR-0003](./0003-config-yaml-as-web-source-of-truth.md) and [ADR-0004](./0004-web-console-config-reload-and-secret-policy.md).
- Split per-drive **Drive Authorization** caches under `<data-dir>/cache/drives/<drive_id>/` into two isolated files:
  - `web_session.json`: persists rotated `__puus` cookies received via `Set-Cookie` without mutating `config.yaml`; overwritten and invalidated when the operator updates `cookie` in `config.yaml`.
  - `tv_token.json`: persists `(device_id, access_token, refresh_token, expires_at)` for Quark TV OpenAPI.
- Support half-authorized degradation cleanly:
  - **Cookie-only (no TV token)**: listing/sync, deletion, subtitle download, and same-provider share save work; 302 playback returns an actionable error instructing the operator to complete Quark TV QR authorization or configure `refresh_token`.
  - **TV-token-only (no Cookie)**: listing/sync and 302 playback work; `is_share_save_ready()` returns `false`, and share save, folder creation, deletion, or subtitle download return an actionable error instructing the operator to configure Cookie.
  - **Both ready**: listing/sync prefers Web/PC and 302 playback uses TV OpenAPI. Expiry of one channel never clears the other channel's cache; `clear_auth_cache` wipes both files; `reauthorize` refreshes TV tokens using the latest known `refresh_token`.
- Align authorization status, Web console, and CLI parity:
  - `DriveAuthorizationState::Authorized` requires a valid TV OpenAPI token while `has_cookie` is reported separately (matching Pan115). Connection testing validates every configured channel (TV `user_info` plus `/file/sort` when Cookie is configured), failing if any configured channel is invalid or if TV auth is still missing.
  - Open the Web QR authorization panel for Quark (extending `DriveQrSessionStart` to support Base64 JPEG data URLs returned by `/oauth/authorize`, hiding Pan115-only options), remove temporary Quark readiness placeholders, fix drive hot-reload change detection in `server.rs`, and add `bigbrother auth quark` CLI parity.

### 2. Anonymous share resolution, hashless share boundary, and Pan123-only rapid upload

- Resolve Quark **Supported Share Links** anonymously, decoupled from configured Quark **Library Drives** (consistent with Pan123 and Pan115). Support `pan.quark.cn/s/<pwd_id>`, optional `?pwd=<code>`, and optional `#/list/share/<fid>-...` subdirectory roots (using the trailing 32-hex `fid` as initial `pdir_fid`), without introducing speculative Telegram text password guessing.
- Set Quark's `supported_hash_algorithms` to `&[]`: Quark does not participate in blind hash-only `Upload` routing (Pan123 remains the sole blind rapid-upload target per [ADR-0007](./0007-pan115-direct-qr-hybrid-auth-and-hash-routing.md)).
- Allow `RawFile` entries without a valid 32-hex MD5 to complete same-provider Quark `ShareSave`, while skipping **File Index** recording unless upstream returns a valid MD5. Enforce empty-hash guards so empty hashes neither trigger cross-drive `Upload` fallback in route selection nor persist empty strings into `drive_file` / `library_file` (`NULL` instead).

### 3. String `RawFile` identifiers, deterministic share save, recycle-bin deletion, and 302 TTL caching

- Change `RawFile.id` from `Option<i64>` to `Option<String>` (matching `drive_file.remote_file_id` and `ShareSaveFileRequest.source_file_id`, and eliminating Pan115's `String -> i64 -> String` round-trip) and add `source_file_token: Option<String>` on `RawFile` and `ShareSaveFileRequest` to carry Quark's `share_fid_token`. **File Index** import converts `file_index.id: i64` to/from `String` at its boundary without changing SQLite schemas or `ImportFileResult.id: i64`.
- Implement `save_from_share_with_meta` by calling `POST /1/clouddrive/share/sharepage/save`, polling `GET /1/clouddrive/task` until `status == 2`, reading the new `fid` directly from `data.save_as.save_as_top_fids`, and calling `POST /1/clouddrive/file/rename` when `target_file_name` differs from the original filename.
- Map `trash_library_files` to `POST /1/clouddrive/file/delete` with `action_type: 1` (move to recycle bin, not permanent deletion).
- Keep `download_url_requires_user_agent = false` for Quark (caching by `(drive_id, remote_file_id)`), and extend 302 download URL expiry parsing to inspect `t`, `Expires`, `expires`, and `expired_at` (`min(30m, exp - now - 5m)`, falling back to a conservative 15-minute TTL when absent).

## Consequences

- Closes the `#214` multi-drive milestone with consistent dual-credential auth, original-quality 302 playback, and Web/CLI parity across Pan123, Pan115, and Quark.
- Original-quality Quark 302 playback depends on a TV token signing service, mitigated by making `tv_auth_server_base_url` configurable and overrideable in `TestEndpointOverrides`.
- Placeholder tests that previously treated Quark as an MD5 rapid-upload fallback target will be updated to reflect `supported_hash_algorithms: &[]`.
- Hashless Quark share entries import into Quark **Library Drives** without polluting the **File Index**, preserving **File Fingerprint** invariants for subscription rescans and Pan123 rapid uploads.
