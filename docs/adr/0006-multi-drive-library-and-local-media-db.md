# ADR-0006: Multi-Drive Media Library and Local SQLite Read Model

## Status

Accepted

## Context

BigBrother previously assumed a single **Library Drive** (Pan123), querying Pan123's remote directory tree live during imports, STRM syncs, and deletions, and embedding Pan123's numeric `file_id` directly into `.strm` URLs (`?file_id=<i64>`).

Expanding BigBrother to manage a unified **Media Library** across multiple **Library Drives** (Pan123, Pan115, and Quark, including multiple accounts per provider) introduces four architectural tensions:

1. Remote drive APIs have incompatible ID namespaces (numeric IDs, string IDs, pickcodes), incompatible hashes (MD5 on Pan123/Quark vs SHA1 on Pan115), and strict rate limits.
2. Emby caches `MediaInfo` (codecs, stream indices, duration) and playback progress per `.strm` file; silently switching between different physical encodes behind one `.strm` corrupts playback.
3. Live remote directory lookups on every import and playback couple runtime availability and latency directly to remote drive APIs.
4. Concurrent imports, deletions, and full library syncs across multiple drives create race conditions across remote drives, SQLite, and local `.strm` files.

## Decision

### Dual-layer local SQLite Media Library as primary runtime read model

- Maintain a two-layer **Media Library** schema in local SQLite, strictly separated from the **File Index** (which continues to record raw upstream share observations):
  - **Media Library layer**: structured movies, TV shows, seasons, episodes, and logical **Library Files** (videos and subtitles) with parsed media metadata and logical paths.
  - **Drive File layer**: per-**Library Drive** physical file and directory inventory keyed by `(drive_id, remote_file_id)` (string remote IDs) plus provider-specific playback metadata (such as pickcodes).
- BigBrother mutations (`import`, `delete`) update the local database synchronously after remote mutations succeed.
- Runtime `import` existence/upgrade checks, directory-ID lookups, `playback` resolution, and `DeleteMediaService` queries read the local database first instead of listing remote directories:
  - On import directory-cache miss (or remote "directory not found" from a stale cached ID), BigBrother falls back to remote `ensure_dir` and refreshes the local directory record.
  - On playback local-DB miss or remote `NotFound`, BigBrother returns `404` rather than blindly scanning remote drives.
- Library Sync reconciles `remote drives -> local DB -> local .strm / subtitles` to absorb out-of-band manual changes made in external drive clients.

### Strict 1:1 Library File to Drive File binding

- Each movie or TV episode keeps one best **Library File** across all **Library Drives**, and each **Library File** (one `.strm` or subtitle) binds strictly 1:1 to a single active **Drive File**.
- Cross-drive quality upgrades (e.g., replacing a smaller file on Pan115 with a larger file on Pan123) write the new file, rebind the **Library File** and `.strm`, and then attempt to trash the old **Drive File**. If deleting the old remote file fails, the new import is **not** rolled back; the stale old file is logged/flagged for later cleanup.
- If Library Sync discovers manual duplicates for the same movie/episode across multiple drives, Sync records all **Drive Files** in their drive inventories without deleting any remote file, deterministically binds the single **Library File** by priority (`larger file size > higher-priority drive > existing binding`), and reports the conflict.

### Stable local-ID `.strm` contract and playback resolution

- All **Library Drives** share one unified `library.local_path` for `.strm` and subtitle files; each **Library Drive** defines its own `remote_path`.
- `.strm` URLs reference the stable local **Library File** ID (retaining the logical path suffix for Emby/player filename recognition) rather than any drive's native file ID.
- Playback queries the local database first, then resolves a 302 redirect URL (using per-drive download URL caching keyed by drive, remote ID, and client `User-Agent` when required by the provider).
- Legacy `?file_id=<pan123_i64>` `.strm` URLs remain read-compatible during upgrade: lookup checks local DB for Pan123 `remote_file_id`, and if the local DB has not yet been populated by an initial Sync, falls back to the default Pan123 drive so playback does not break on upgrade.

### Multi-drive routing, auth, and `config.yaml` layout

- Expand **Supported Share Links** to Pan123, Pan115, and Quark.
- Import routes share links to a matching-provider enabled **Library Drive** first (ordered by priority), and falls back by hash capability (MD5 / SHA1) and priority for hash-only sources (such as **File Index** or `fslink`) or when no matching-provider drive handles the transfer.
  - _Amended by [ADR-0007](./0007-pan115-direct-qr-hybrid-auth-and-hash-routing.md)_: hash-only rapid upload (`Upload` fallback) is restricted to Pan123 (`MD5` / `SHA1`); Pan115 does not accept hash-only uploads.
- Pan123 and Pan115 both use the configurable OpenList-compatible auth server (`https://api.oplist.org` by default) with per-drive **Drive Authorization** caches isolated under `<data-dir>/cache/drives/<drive_id>/`; Quark targets 302 redirect playback (provider-specific API details to be researched and verified per adapter slice).
  - _Amended by [ADR-0007](./0007-pan115-direct-qr-hybrid-auth-and-hash-routing.md)_: Pan115 authenticates and refreshes directly against official 115 QR + PKCE OpenAPI endpoints (with optional `cookie` for share save) without `api.oplist.org`.
- Per ADR-0003 and ADR-0004, `config.yaml` remains the single configuration source of truth with write-only masked secrets and hot reload. Replace top-level `pan123:` and `library.remote_path` with a top-level `drives:` list (`id`, `name`, `provider`, `enabled`, `priority`, `remote_path`, provider credentials) alongside `library.local_path`. No backward-compatibility shim for legacy `pan123:` YAML config is maintained (single-operator deployment).

### Four-layer fine-grained concurrency control

- **Media lock** keyed by `(media_type, tmdb_id)`: serializes `import` and `delete` on the same movie/series while allowing concurrent operations on different media.
- **Drive directory-creation lock** keyed by `(drive_id, normalized_remote_path)`: serializes concurrent `ensure_dir` / `mkdir` calls on the same drive path.
- **Per-drive Sync coordination** keyed by `drive_id`: isolates full remote reconciliation per drive from concurrent writes on that drive without blocking other drives.
- **Lock-free Playback**: playback performs no business write locks (relying on SQLite WAL + `busy_timeout` and per-key singleflight for download URL resolution).

## Considered Options

- **1:N multi-drive failover behind one `.strm`**: Rejected because Emby caches `MediaInfo` and playback position per `.strm`, and Pan115 (SHA1) vs Pan123/Quark (MD5) cannot automatically prove byte identity across providers.
- **Emby multi-version (multiple `.strm` files per movie/episode)**: Rejected to keep library management aligned with the existing single-best-version rule and avoid multi-version naming complexity.
- **Transparent TTL cache instead of a Media Library read model**: Rejected because TTL expiry reintroduces unpredictable remote directory scans on import and playback, and does not provide a durable media catalog for deletion or future Web browsing.
- **Moving drive definitions from `config.yaml` into SQLite**: Rejected because it violates ADR-0003 and splits configuration ownership between YAML and SQLite.
- **Maintaining a legacy `pan123:` YAML migration shim**: Rejected as unnecessary complexity for a single-operator deployment.

## Consequences

- Existing deployments must migrate their `config.yaml` to the `drives:` list format and run one Library Sync to populate the local Media Library database and rewrite `.strm` URLs to local IDs (legacy `?file_id=` playback continues working in the interim).
- Implementation can proceed incrementally across vertical slices: core multi-drive abstractions + local Media Library DB + Pan123 adapter first, followed by Pan115 and Quark adapters.
- A dedicated Web Media Library browsing/poster-wall UI is explicitly out of scope for this milestone; existing Web settings (multi-drive management & auth), sync, and media directory deletion views switch to the multi-drive local DB model.
