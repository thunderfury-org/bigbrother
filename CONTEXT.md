# BigBrother

BigBrother ingests media-related sources from Telegram messages, imports supported share contents into a local library, and keeps playback-facing artifacts in sync. This context distinguishes between message noise, supported import sources, and actual import failures so operators receive actionable feedback without Telegram spam.

## Language

**Media Source**:
An input extracted from a Telegram message that BigBrother can attempt to process.
_Avoid_: link, attachment, payload

**Supported Share Link**:
A share URL from a provider BigBrother explicitly knows how to resolve into raw files.
_Avoid_: valid URL, effective link

**Unsupported Link**:
A URL found in a Telegram message that is not a share URL from any provider BigBrother supports.
_Avoid_: invalid share link, failed import

**Importable Message**:
A Telegram message that contains at least one **Media Source** after source extraction and filtering.
_Avoid_: valid message, usable post

**Source Record**:
One upstream input carrier from which BigBrother can extract zero or more **Media Sources**.
A **Source Record** may be a live Telegram message, a channel post, or a historical export record.
_Avoid_: raw event, payload, telegram-only message

**Media Source Observation**:
One concrete **Media Source** extracted from one **Source Record** and treated as an independently trackable processing unit.
_Avoid_: task URL, whole-message job

**Source Message Link**:
A Telegram jump link that points back to the original channel message from which a **Media Source** was extracted.
It is one unified field at the application boundary, but the concrete URL format depends on whether the channel has a public username.
_Avoid_: fixed channel URL, reply link

**Import Failure**:
A failure that occurs while processing a **Media Source** BigBrother recognizes and has decided to handle.
_Avoid_: ignored link, unsupported link

**File Fingerprint**:
A file identity observation recorded from a single hash algorithm together with file size.
One **File Fingerprint** carries either MD5 or SHA1, but not both.
_Avoid_: logical file, merged file identity

**File Hash**:
The single observed hash attached to a file observation, represented as one algorithm-tagged value rather than parallel optional fields.
_Avoid_: etag, dual-hash identity

**File Index**:
The searchable collection of observed **File Fingerprints** and their seen locations.
It does not merge different hashes into one record, even if they may refer to the same real file.
_Avoid_: deduplicated file catalog, canonical file identity

**Source Tag**:
A short release-scene token that describes distribution channel or source and must not become part of a media title candidate.
_Avoid_: title word, release group

**Subscription**:
A user-registered TMDB target (a movie or a whole TV series) that acts as the sole positive-allow gate for **Media Source** import. A **Subscription** is purely passive: BigBrother does not actively reach out to external systems to find content for it. It is applied at three points:
  - new channel-post **Source Record** ingest: two layers.
      * Layer 1 (cheap prefilter): the message description must contain at least one subscription's title text (`title_zh` or `title_en`).
      * Layer 2 (precise): after raw file parsing and TMDB lookup, the resolved `tmdb_id` must match a subscription.
  - manual rescan: a single operator-triggered, best-effort scan of the **File Index** for one **Subscription** by title text, then verified via TMDB lookup; misses are expected (e.g. obfuscated file names won't be found).
  - direct messages bypass both layers and are imported regardless of subscriptions (treated as explicit operator intent).
_Avoid_: follow, watch, auto-tracking (these imply active fetching, which this system does not do); keyword (which this concept replaces).

**Library Drive**:
A configured cloud drive instance (Pan123, Pan115, or Quark; multiple accounts per provider allowed) where BigBrother writes imported media, manages a library directory tree, and resolves playback download URLs.
_Avoid_: target pan, storage backend

**Drive Credential**:
Operator-supplied long-lived identity input used to obtain authorization for a **Library Drive**.
_Avoid_: token, auth cache, login state

**Drive Authorization**:
A short-lived, refreshable access grant obtained from a **Drive Credential** for a specific **Library Drive** that can expire, be reissued, or be cleared independently; configuring a **Drive Credential** does not mean a valid **Drive Authorization** exists.
_Avoid_: credential, login config, cache

**Media Library**:
The unified catalog of organized movies, TV shows, seasons, episodes, and their playback files managed across all configured **Library Drives**, distinct from the raw upstream observations in the **File Index**.
_Avoid_: file index, drive mirror, cache

**Library File**:
One logical video or subtitle entry belonging to a movie or TV episode in the **Media Library**, exposed to Emby as a single stable playback entry.
_Avoid_: remote file, replica set, raw file

**Drive File**:
A physical file or directory stored on a specific **Library Drive**, identified within that drive's own namespace and bound to at most one active **Library File**.
_Avoid_: library entry, file fingerprint, global file_id

**Orphaned Drive File**:
A **Drive File** that is no longer bound to any **Library File** and could not be removed from its **Library Drive** during replacement or cleanup (e.g., due to a failed remote delete or missing drive), awaiting operator review or retry cleanup.
_Avoid_: duplicate file, stale library item

**Shadowed Drive File**:
An active, unbound **Drive File** on a secondary **Library Drive** that represents the same movie or episode slot as an active **Library File** bound to another **Library Drive**, kept on the remote drive while excluded from `.strm` playback.
_Avoid_: orphaned file, backup replica

**Drive Sync Record**:
The persisted per-**Library Drive** record of the latest reconciliation run (timestamp, outcome, error summary, and both **Media Library** `.strm` delta counts and **Drive File** inventory counts), shared across Web and CLI runs.
_Avoid_: global sync status, in-memory job state

**Community Source**:
An external forum or thread catalog instance (such as the 123 sharing community or future sharing sites) accessed with an operator session cookie to unlock hidden share links; multiple site instances may be configured, and each is distinct from a **Library Drive** or **Share Link Parser**.
_Avoid_: pan1 drive, cloud drive

**Share Link Parser**:
A rate-limited upstream resolver configuration (such as anonymous 115 share-link parsing intervals) that translates **Supported Share Links** into inspectable files; distinct from a **Library Drive** and a **Community Source**.
_Avoid_: drive adapter, pan115 library drive

**Inbound Message Source**:
An external messaging intake channel (such as Telegram Bot polling) that receives user-submitted **Media Sources**, historical exports, and operator commands, and emits interactive replies within that conversation.
_Avoid_: notification channel, outbound alert

**Interactive Reply**:
An in-band response bound to an **Inbound Message Source** conversation (such as replying to an operator's Telegram direct message), delivered independently of **Notification Channels**.
_Avoid_: outbound notification, broadcast alert

**Notification Channel**:
A configured outbound delivery target (such as a Telegram channel or ntfy topic) that broadcasts asynchronous import and system results, independent of **Inbound Message Sources** and **Emby Library Refresh** hooks.
_Avoid_: inbound bot, emby refresh notification

**Emby Library Refresh**:
An outbound refresh hook sent from BigBrother to Emby after local **Media Library** files change, distinct from **Notification Channels** and **Emby Webhooks**.
_Avoid_: emby notification, emby webhook

**Emby Webhook**:
An inbound event callback pushed from Emby to BigBrother when Emby indexes media, forwarded to **Notification Channels** without producing a **Media Source** or suppressing BigBrother import alerts.
_Avoid_: emby notify, inbound message source, import notification

## Relationships

- A Telegram message may contain zero or more **Media Sources**
- A **Source Record** may yield zero or more **Media Sources**
- A **Supported Share Link** is a kind of **Media Source**
- An **Unsupported Link** is not a **Media Source**
- An **Importable Message** contains at least one **Media Source**
- One **Media Source Observation** is extracted from exactly one **Source Record**
- One **Media Source Observation** contains exactly one **Media Source**
- One **Media Source Observation** may carry zero or one **Source Message Link**
- An **Import Failure** can only occur for a **Media Source**, never for an **Unsupported Link**
- A **File Index** contains one or more **File Fingerprints**
- A **File Fingerprint** is identified by file size plus exactly one hash value
- A **File Fingerprint** carries one **File Hash**
- Two different hashes may coexist in the **File Index** even when they refer to the same real-world file
- A **Supported Share Link** whose upstream entries lack a verifiable **File Fingerprint** can still be imported via same-provider transfer into a **Library Drive**, while skipping **File Index** recording
- A **Source Tag** may appear inside a raw media filename but is not part of any parsed title candidate
- A channel-post **Media Source** is imported only if both its description text matches some **Subscription** title AND its resolved `tmdb_id` is covered by a **Subscription**
- A direct-message **Media Source** is imported regardless of **Subscriptions**
- BigBrother may have multiple **Library Drives** (across Pan123, Pan115, and Quark, including multiple instances of the same provider), all contributing to one unified **Media Library**
- Each **Library Drive** has its own **Drive Credential** and **Drive Authorization**
- A **Drive Credential** is used to establish or renew a **Drive Authorization** for its **Library Drive**
- A **Drive Authorization** may be valid, expired, or absent independently of whether a **Drive Credential** is configured
- Changing the identity of a **Drive Credential** invalidates any previously obtained **Drive Authorization** for that **Library Drive**
- The **Media Library** is distinct from the **File Index**: the **File Index** records raw upstream file observations, whereas the **Media Library** records organized media and their active **Drive Files**
- Each **Library File** binds to exactly one active **Drive File** so Emby sees consistent media metadata per playback entry
- A movie or TV episode keeps one best **Library File** across all **Library Drives**; upgrading to a better file on another **Library Drive** replaces the active binding
- When replacing an old **Drive File** fails to delete the remote file, it becomes an **Orphaned Drive File** rather than rolling back the upgrade
- When multiple **Library Drives** hold active files for the same slot, only the winning **Drive File** binds to the **Library File**; the remaining candidates become **Shadowed Drive Files**
- Each **Library Drive** maintains its own **Drive Sync Record** so syncing one drive updates only that drive's status without erasing other drives' records
- A **Community Source** may yield one or more **Supported Share Links** after unlocking a thread, and multiple **Community Source** sites may coexist, none of which is a **Library Drive** or share-link provider
- A **Share Link Parser** configures how **Supported Share Links** are anonymously resolved and rate-limited, independently of any **Library Drive** or **Community Source**
- An **Inbound Message Source** handles interactive command/session replies in-band, whereas asynchronous system results are broadcast to enabled **Notification Channels**; one Telegram Bot credential may optionally serve both or be configured independently
- An **Interactive Reply** belongs strictly to its originating **Inbound Message Source** conversation and is isolated from asynchronous **Notification Channel** broadcasts and delivery failures
- An **Emby Webhook** is an inbound notification trigger from Emby to **Notification Channels** and never produces a **Media Source** or modifies the **Media Library**
- **Emby Webhook** notifications remain independent of BigBrother's own **Media Library** import notifications and **Emby Library Refresh** hooks

## Example dialogue

> **Dev:** "A forwarded Telegram message includes a TMDB page and one Pan123 share URL. Do both count as media sources?"
> **Domain expert:** "No. The Pan123 URL is a **Supported Share Link**, so the message is **Importable**. The TMDB page is an **Unsupported Link** and should be ignored."

> **Dev:** "Quark reports a file with MD5, and another source later reports what seems to be the same file with SHA1. Should BigBrother merge them?"
> **Domain expert:** "No. Those are two **File Fingerprints** in the **File Index**. BigBrother may show both, because the index records observations, not a canonical logical file."

> **Dev:** "The operator just saved their Pan123 username and password. Does that mean the **Library Drive** is authorized?"
> **Domain expert:** "Not yet. They only saved a **Drive Credential**. A valid **Drive Authorization** still has to be obtained from it, and clearing that **Drive Authorization** later does not delete the saved **Drive Credential**."

> **Dev:** "Should we group the 123 sharing forum cookie under drive authentication alongside Pan123?"
> **Domain expert:** "No. Pan123 is our **Library Drive**. The 123 sharing forum is a **Community Source** whose session cookie unlocks threads to reveal **Supported Share Links**."

> **Dev:** "A movie exists on both Pan115 (10 GB) and Pan123 (25 GB) after someone manually copied files in a drive client. Should both **Drive Files** attach to the same **Library File** so playback can fail over between them?"
> **Domain expert:** "No. Each **Library File** binds to exactly one active **Drive File** (here, the larger 25 GB file) so Emby never sees conflicting media metadata behind one playback entry. Both **Drive Files** remain recorded in their drive inventories, and sync never deletes manually placed remote files."

> **Dev:** "Should we store organized movie and episode entries inside the **File Index** tables?"
> **Domain expert:** "No. The **File Index** only stores raw **File Fingerprints** observed in upstream shares and exports. Organized movies, episodes, **Library Files**, and **Drive Files** belong to the **Media Library**."

> **Dev:** "A self-hosted `ntfy` channel is down and timing out. Should a user's Telegram DM confirmation wait behind `ntfy` retries because both use the notification queue?"
> **Domain expert:** "No. The DM confirmation is an **Interactive Reply** belonging to the **Inbound Message Source**, not an outbound **Notification Channel** broadcast. It must be delivered on an isolated path unaffected by outbound channel outages."

> **Dev:** "BigBrother already notifies Telegram when it finishes importing a movie into the **Media Library**. When Emby scans the file and fires an **Emby Webhook**, should we suppress one of the two notifications or route it under `sources`?"
> **Domain expert:** "Neither. The **Emby Webhook** reports that Emby has indexed and scraped the title for playback (including titles added outside BigBrother). It does not carry a **Media Source**, so it stays distinct from **Inbound Message Sources** and broadcasts independently to **Notification Channels**."

## Flagged ambiguities

- "无效链接" was ambiguous between **Unsupported Link** and **Import Failure** — resolved: unsupported provider URLs are ignored during source extraction, while failures on supported sources remain visible to the user.
- "文件索引" was ambiguous between a canonical merged file catalog and an observation index — resolved: **File Index** stores separate **File Fingerprints** per observed hash and does not merge MD5 and SHA1 views.
- "`etag`" was ambiguous with HTTP terminology — resolved: the domain concept is **File Hash**, a single algorithm-tagged file fingerprint value.
- "导入 JSON" was ambiguous between ingesting a prebuilt index dump and replaying historical Telegram exports — resolved: this flow consumes a **Source Record** and tracks work per **Media Source Observation**.
- "`DSNP` 这类词" was ambiguous between title text and source metadata — resolved: treat it as a **Source Tag**, not as a title candidate or release group.
- "网盘认证" was ambiguous between configured account input and active access state — resolved: separate **Drive Credential** (long-lived operator input) from **Drive Authorization** (short-lived, refreshable, clearable access grant).
- "`pan1` 社区" was ambiguous with cloud drive providers — resolved: treat it as a **Community Source** that unlocks threads to reveal **Supported Share Links**, not a cloud drive.
- "`pan115` 分享解析间隔" was previously grouped with **Library Drives** in console settings — resolved: treat it as **Share Link Parser** configuration under `sources.parsers` alongside multi-site **Community Sources** (`sources.sites`), separate from **Library Drives** (`drives`).
- Telegram Bot serving both ingest and notifications — resolved: separate **Inbound Message Source** (`sources.telegram`, handling polling and interactive replies) from **Notification Channel** (`notifications`, supporting Telegram, future `ntfy`, etc., with optional credential reuse).
- `openai` naming and split `emby` / `emby_proxy` credentials — resolved: rename `openai` to generic `llm` under `metadata`, and unify local **Media Library** path, STRM server, and shared Emby connection (`notify` + `proxy`) under `media`.
- Supported share-link providers after removing `pan189` and adding Quark — resolved: **Supported Share Links** cover Pan123, Pan115, and Quark; Pan189 remains removed (see `docs/adr/0005-remove-pan189-support.md` and `docs/adr/0006-multi-drive-library-and-local-media-db.md`).
- "媒体库数据" vs "文件索引" — resolved: **Media Library** tracks organized movies, TV shows, seasons, episodes, **Library Files**, and **Drive Files** across **Library Drives**, whereas **File Index** only tracks raw upstream **File Fingerprints** observed in shares and exports.
- "多网盘单条媒体 1:N 副本" vs "1:1 绑定" — resolved: each **Library File** binds strictly 1:1 to one active **Drive File** because Emby caches `MediaInfo` and playback position per `.strm` entry and providers expose incompatible hashes (MD5 vs SHA1).
- "媒体目录" vs "媒体库" — resolved: the unified Web management surface is **Media Library** (cataloging movies, TV shows, seasons, episodes, **Library Files**, and **Drive Files**), replacing the legacy directory-tree naming "媒体目录".
- "孤儿文件" vs "跨网盘重复冲突" — resolved: an **Orphaned Drive File** is an unbound leftover whose remote deletion failed during replacement, whereas a **Shadowed Drive File** is an active manual/multi-drive duplicate that lost the 1:1 winner selection.
- "单盘同步后其他盘消失" / "同步统计口径混淆" — resolved: each **Library Drive** owns a persisted **Drive Sync Record** separating local `.strm` deltas from remote **Drive File** inventory counts.
- "无有效哈希的夸克分享条目能否写入文件索引" — resolved: a **Supported Share Link** without a verifiable **File Fingerprint** (such as Quark share entries lacking a real MD5) still supports same-provider import into a **Library Drive**, but skips **File Index** recording so **File Fingerprint** invariants remain intact (see `docs/adr/0009-quark-hybrid-cookie-tv-auth-and-hashless-share-boundary.md`).
- "交互回复与异步通知共用 `SendNotification` 队列" — resolved: separate **Interactive Replies** bound to an **Inbound Message Source** from asynchronous **Notification Channel** broadcasts into isolated durable queues, while keeping outbound multi-channel retries bounded and non-blocking (see `docs/adr/0012-event-bus-delivery-isolation-and-bounded-retry.md`).
- "Emby 通知" / "Emby 新媒体入库通知" was ambiguous between outbound Emby scan triggers (`media.emby.notify`), BigBrother **Media Library** import completion alerts, and inbound Emby callbacks — resolved: separate **Emby Library Refresh** (`media.emby.notify`, BigBrother → Emby) from **Emby Webhook** (`media.emby.webhook`, Emby → BigBrother → **Notification Channels**), and keep **Emby Webhook** alerts independent of BigBrother import completion alerts (see `docs/adr/0013-emby-webhook-ingress-and-episode-aggregation.md`).
