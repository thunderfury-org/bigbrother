# ADR-0008: Media Library Workbench UI and Persisted Per-Drive Sync Records

## Status

Proposed

## Context

[ADR-0006](./0006-multi-drive-library-and-local-media-db.md) replaced live Pan123 directory listings with the local SQLite **Media Library**, while intentionally deferring a dedicated **Media Library** UI and keeping the legacy `/media` ("媒体目录") directory-tree browser plus an in-memory `LibrarySyncController` state.

Operating multi-drive deployments exposed four practical gaps in that interim design:

1. **In-memory global sync state hides drives and resets on restart**: `LibrarySyncController` stores only the latest `SyncReport` in process memory. Running a single-drive sync (e.g., Pan123 only) overwrites the report so other enabled drives (e.g., Pan115) disappear from the UI, CLI `bigbrother sync` runs never appear in the Web console, and restarting the server resets the status to "idle".
2. **Mixed metric scopes create operator ambiguity**: Displaying local `.strm`/subtitle deltas (`created / modified / deleted / unchanged`) right above remote `drive_file` inventory counts (`scanned / upserted / pruned`, which include directory rows) without clear separation causes mismatched numbers.
3. **Directory-only browsing hides rich SQLite media metadata**: SQLite already stores titles, years, categories, seasons, episodes, technical specs (`resolution`, `quality`, `video_codec`, `audio_codec`, `hdr`, `release_group`), active **Drive File** bindings, **Shadowed Drive Files**, and **Orphaned Drive Files**, yet `/media` only exposes folder browsing and whole-item deletion.
4. **No safe path for partial deletion or anomaly cleanup**: Operators cannot delete individual seasons or episodes from the console, inspect `.strm` playback resolution (302 probe), or clean up **Orphaned Drive Files** and unwanted **Shadowed Drive Files** without leaving SQLite and remote drives out of sync.

## Decision

### 1. Promote `/media` from "媒体目录" to the "媒体库 (Media Library)" Workbench

- Rename the Web navigation entry and page identity from "媒体目录" to "媒体库", aligned with [CONTEXT.md](../../CONTEXT.md).
- Adopt a **spec-driven, typographic catalog workbench** ("Archival Media Ledger") instead of a TMDB poster wall:
  - Keep zero external image/API dependency during browsing and avoid TMDB quota consumption or missing-poster placeholders.
  - Default to a backend-paginated, multi-filtered **Catalog List** (filterable by media type, category, **Library Drive**, and anomaly state: duplicate conflicts / orphaned files) with a secondary **Folder Tree** toggle for path-oriented browsing.
  - Provide a slide-over / sticky **Inspector Drawer** showing seasons, episodes, technical spec badges, `.strm` logical paths, bound **Drive File** paths, and a read-only **302 playback probe** + URL copy action.

### 2. Persist per-drive sync records in SQLite (`drive_sync_state`)

- Store each **Library Drive**'s latest **Drive Sync Record** in SQLite so both Web and CLI (`bigbrother sync`) update the same durable state.
- Single-drive sync updates only the targeted drive's record without erasing other drives' records.
- Replace the large top sync card with a compact **Multi-Drive Status Strip** that always displays every enabled **Library Drive**, explicitly separating **Local STRM Deltas** from **Drive Inventory Counts** and surfacing unresolved **Shadowed Drive Files** / **Orphaned Drive Files** via live SQLite aggregation.

### 3. Extend deletion and anomaly cleanup without breaking 1:1 binding rules

- Extend `DeleteMediaService` to support **Season** and **Episode** targets in addition to whole **MediaItem** deletion, keeping identical atomic semantics (remote trash + local `.strm`/subtitle cleanup + DB deletion with empty season/item pruning + Emby incremental notification).
- Allow operators to **cleanup Orphaned Drive Files** (retry remote trash + remove DB row) and **delete unselected Shadowed Drive Files** (remove unwanted duplicate from a secondary drive).
- **Do not** add manual UI re-binding of a `Library File` to a different `Drive File`; automatic winner selection (`size > drive priority > existing binding`) from [ADR-0006](./0006-multi-drive-library-and-local-media-db.md) remains authoritative so Emby `MediaInfo` caches stay consistent behind each `.strm`.

## Consequences

- Requires a new SQLite migration for `drive_sync_state` (keeping `media_item`, `media_season`, `media_episode`, `library_file`, and `drive_file` backward-compatible).
- Adds paginated catalog, item detail tree, season/episode deletion, anomaly cleanup, and 302 probe endpoints alongside existing `/api/media-dirs` compatibility.
- Operators gain full multi-drive visibility, single-episode/season cleanup, and safe duplicate/orphan remediation directly in the Web console.
