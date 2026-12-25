# ADR-0011: Cargo Workspace Modular Architecture and Phased Migration

## Status

Accepted (pending phased rollout: Phase 0–3)

## Context

BigBrother has grown to roughly **101.4k Rust LOC** (47.4k production + 54.0k test, 904 tests across 272 files under `src/`) compiled inside a single binary-only crate ([Cargo.toml](../../Cargo.toml), [src/main.rs](../../src/main.rs), no `src/lib.rs`, no top-level `tests/`), alongside **25.5k Web LOC** (65 files under `web/src/`) embedded via `rust-embed` and [build.rs](../../build.rs).

While the top-level four-layer dependency direction (`interface -> infrastructure -> application -> domain -> error`) remains healthy with zero upward leaks from `domain` or `application` and zero reverse imports from `infrastructure` into `interface`, the single-crate layout now creates five structural friction points:

1. **Single compilation unit and test coupling**: Every change recompiles and relinks all 101k LOC together with heavy dependencies (`sea-orm`, `teloxide`, `axum`, `reqwest`, `lingua`, `rust-embed`). Without `src/lib.rs`, full-stack E2E tests—such as `src/interface/cli/server_tests.rs` (8,050 LOC, 26 E2E tests), `pan115_server_tests.rs` (818 LOC), `quark_server_tests.rs` (739 LOC), and `src/infrastructure/import_workflow_tests.rs` (2,010 LOC)—are forced inside `src/`. Architectural boundaries rely on regex greps in [tools/check_arch.sh](../../tools/check_arch.sh) rather than compiler enforcement.
2. **`interface/cli/` catch-all sprawl (15,953 LOC)**: `config.rs` (1,285 LOC), `context.rs` (1,275 LOC composition root and hot-reload hub), `server.rs` (515 LOC), and E2E server tests all live under `src/interface/cli/`. Six non-CLI files (`config_coordinator/{mod,patch,views}.rs`, `http/emby_proxy.rs`, `telegram/delivery.rs`, `telegram/mod.rs`) therefore depend backward on `interface::cli`.
3. **Fat hubs and concrete seam leaks**:
   - `src/interface/http/console.rs` (1,910 LOC, including ~1,030 inline test lines) centers on a 15-parameter `ConsoleContext` with 10 partial test constructors (`new_without_import` and `new_with_*`) and directly holds concrete `SeaOrmImportRecordRepository` and `SeaOrmSubscriptionRepository` types instead of existing `application::ports` traits.
   - `src/interface/telegram/delivery.rs` (`NotificationDeliveryContext`) now dispatches outbound **Notification Channels** for both Telegram and `ntfy`, yet still resides inside `interface/telegram/`.
   - `config` and `telegram` import pure `ntfy` config validation/defaults and pure **Supported Share Link** / `fslink` parsers (`is_supported_share_url`, `share_provider_kind`, `ShareFileParser`) from `infrastructure`.
   - `src/interface/library_sync.rs` (131 LOC) sits in `interface/` despite depending only on `application` and `error`.
4. **Flat layer sprawl**: `src/application/` places 22 flat files next to only two subdirectories (`import/`, `subscription/`) and a multi-concern `ports/mod.rs` (275 LOC). `src/migration/` (17 files, 1,654 LOC) floats outside the four layers.
5. **Web console growth and rebuild coupling**: `web/src/lib/api.ts` (1,423 LOC, 50 exported functions), `web/src/app.css` (1,958 LOC, 18 section headers), and `web/src/lib/settings/settingsController.svelte.ts` (1,582 LOC) are trending monolithic. Root [build.rs](../../build.rs) watches `web/dist`, coupling frontend asset rebuilds directly to the root binary crate.

At the same time, BigBrother's delivery contract remains unchanged: **single binary, single Docker image, embedded Web console (`rust-embed`), and local SQLite** for self-hosted operation (consistent with [ADR-0003](./0003-config-yaml-as-web-source-of-truth.md), [ADR-0004](./0004-web-console-config-reload-and-secret-policy.md), [ADR-0006](./0006-multi-drive-library-and-local-media-db.md), and [ADR-0010](./0010-functional-config-and-settings-aggregation.md)). Splitting into separate runtime services, containers, or repositories is explicitly out of scope.

## Decision

### 1. Root-Package Cargo Workspace with 8 Internal Library Crates

Convert the repository into a **root-package Cargo Workspace** (`[workspace] members = [".", "crates/*"]` alongside root `[package] name = "bigbrother"`), sharing version metadata via `[workspace.package]`. Retain the single-binary, single-image, embedded-assets deployment model while enforcing layer boundaries through the Rust compiler and isolating heavy dependencies and test targets.

Target layout:

```text
bigbrother/
├── Cargo.toml                  # [workspace] + root package `bigbrother`, [workspace.package] version
├── src/
│   ├── main.rs                 # Thin binary entrypoint
│   ├── lib.rs                  # Public runtime bootstrap & EndpointOverrides for tests/e2e/
│   ├── cli/                    # Pure clap definitions and subcommand dispatch
│   └── runtime/                # Explicit composition root: AppContext, BusinessRuntime, server bootstrap,
│                               # hot-reload wiring, NotificationDeliveryContext, shutdown signal
├── tests/
│   └── e2e/                    # Single integration test binary (avoids N× linker overhead)
│       ├── main.rs             # server_config / server_telegram / server_pan115 / server_quark /
│       │                       # playback / import_workflow / sync_strm_db
│       └── common/             # Shared wiremock and temporary data_dir fixtures
├── crates/
│   ├── domain/                 # `bigbrother-domain`: error + domain + pure share/fslink parsing + ntfy validators
│   ├── clients/                # `bigbrother-clients`: pure third-party protocol SDKs (0 internal crate deps)
│   ├── config/                 # `bigbrother-config`: AppConfig + ConfigCoordinator (depends only on domain)
│   ├── application/            # `bigbrother-application`: capability-grouped use cases + ports (depends only on domain)
│   ├── infra/                  # `bigbrother-infra`: migration + DB/repo/cache/event_bus + port adapters (sole sea-orm crate)
│   ├── web-assets/             # `bigbrother-web-assets`: ~50 LOC build.rs + rust-embed for web/dist (0 business deps)
│   ├── http/                   # `bigbrother-http`: Console (sliced Axum State) + Media 302 + Emby Proxy (0 infra/sea-orm/teloxide)
│   └── telegram/               # `bigbrother-telegram`: Inbound Message Source polling & commands (0 infra/sea-orm/axum)
├── web/                        # Svelte 5 console (same repo, embedded via web-assets; internally modularized)
├── config/                     # Sample config.yaml
├── docs/                       # ADRs and agent docs
└── tools/                      # check_arch.sh, release.sh, generate_entity.sh
```

Acyclic crate dependency DAG (enforced by Cargo):

```text
domain ◄───────────────┬──────────────┬───────────────┐
  ▲                    │              │               │
  │                  config      application       clients (0 internal deps; builds in parallel)
  │                    ▲           ▲    ▲             ▲
  │                    │           │    └──────┬──────┘
  │                    ├───────────┤           │
  │                    │           │         infra (sole sea-orm + migration crate)
  │              web-assets        │           ▲
  │                    ▲           │           │
  │                    ├────┬──────┤           │
  │                    │    │      │           │
  │                  http   │  telegram        │
  │                    ▲    │      ▲           │
  └────────────────────┴────┴──────┴───────────┴── bigbrother (thin composition root + CLI + tests/e2e)
```

### 2. Crate Boundaries and Zero-Leak Seam Rules

- **`bigbrother-domain` (`crates/domain`)**: Owns `AppError`/`AppResult` (keeping `From<std::io::Error>` and `From<serde_json::Error>` alongside `AppError`), pure domain models and rules (isolating `lingua` inside `domain/media`), pure **Supported Share Link** / `fslink` parsing (`is_supported_share_url`, `share_provider_kind`, `ShareFileParser`), and pure `ntfy` configuration defaults and validation helpers. Carries no web, DB, or HTTP client framework dependencies.
- **`bigbrother-clients` (`crates/clients`)**: Houses the former `src/infrastructure/client/` tree (Pan123, Pan115 share & drive, Quark, TMDB, Emby, OpenAI/LLM, Pan1 **Community Source**, `ntfy`, Telegram HTTP, and shared retry middleware). Today this subtree already has zero `crate::` references outside `client/`; keeping it zero-dependency against workspace crates lets it compile in parallel with `domain` and `application`.
- **`bigbrother-config` (`crates/config`)**: Houses `AppConfig` (former `src/interface/cli/config.rs`) and `ConfigCoordinator` (former `src/interface/config_coordinator/`). Depends **only** on `bigbrother-domain` (zero `infra`, zero `clients`).
- **`bigbrother-application` (`crates/application`)**: Organizes use cases and matching `ports/` traits into 6–7 cohesive capability modules (`import`, `library`, `file_index`, `subscription`, `drive_auth`, `playback`, `ops`), eliminating the flat 22-file root and splitting the multi-concern `ports/mod.rs`. Absorbs `LibrarySyncController` (from `src/interface/library_sync.rs`) and shared import summary/source formatting helpers. Introduces a minimal `EventBus` port trait so producers and **Inbound Message Source** handlers stop importing the concrete `infrastructure::event_bus::EventBus`. Depends **only** on `bigbrother-domain`.
- **`bigbrother-infra` (`crates/infra`)**: Absorbs `src/migration/`, `infrastructure/{db,entity,repo,cache,event,event_bus}`, and all port adapters (`import`, `share`, `community`, `drive_auth`, `library_update`, `ntfy`, `telegram`, `fs`, `integration_check`, `title_extractor`). It is the **only** workspace crate allowed to depend on `sea-orm`.
  - Database and external adapters deliberately remain together inside `infra` because `TmdbMetadataGateway` uses the SQLite `Cache` and `TitleExtractorService` directly reads/writes `file_location_description`.
  - To satisfy Rust's orphan rule once `AppError` moves to `bigbrother-domain` (and align with `CODING_STANDARDS.md`), replace the four cross-crate `impl From<...> for AppError` in `src/infrastructure/error_conversions.rs` (`sea_orm::DbErr`, `teloxide::RequestError`, `teloxide::DownloadError`, `client::RequestError`) with explicit boundary mapping helpers or an extension trait inside `infra`.
- **`bigbrother-web-assets` (`crates/web-assets`)**: Minimal (~50 LOC) crate containing `build.rs` (creating and watching `../../web/dist`, resolved against `CARGO_MANIFEST_DIR`, and emitting `cargo:rerun-if-changed=../../web/dist`) and the `rust-embed` `Assets` lookup using `#[folder = "../../web/dist"]`. Has zero business dependencies, so rebuilding `web/dist` only invalidates `web-assets` and the final binary link, and editing Rust business logic never re-runs asset embedding.
- **`bigbrother-http` (`crates/http`)**: Hosts the Web Console API (grouped under `console/{imports,files,library,subscriptions,settings,community,share}`), the Media 302 server, and the Emby Proxy. Depends **only** on `domain`, `application`, `config`, and `web-assets` (zero `infra`, zero `sea-orm`, zero `teloxide`).
  - Replace the 15-parameter `ConsoleContext` and its 10 `new_with_*` test constructors with per-slice Axum 0.8 sub-routers composed via independent `.with_state(...)` states, backed exclusively by `application::ports` traits (`ImportRecordRepo`, `SubscriptionRepo`, etc.) with zero concrete `SeaOrm*Repository` imports.
  - Migrate HTTP unit tests away from SQLite `fresh_db()` fixtures to fast in-memory port fakes so `bigbrother-http` has zero `infra`/`sea-orm` dependency even in `[dev-dependencies]`.
- **`bigbrother-telegram` (`crates/telegram`)**: Hosts Telegram **Inbound Message Source** polling, message/export handlers, `TelegramDocumentStage`, and interactive commands/delete flows. Depends **only** on `domain`, `application`, `config`, and `teloxide` (zero `infra`, zero `sea-orm`, zero `axum`).
  - `NotificationDeliveryContext` (which routes outbound **Notification Channels** across both Telegram and `ntfy`) moves out of `telegram/` into the root composition root (`src/runtime/notifications.rs`) — coordinate with open issue #243, which already covers decoupling `NotificationDeliveryContext` from `src/interface/telegram/delivery.rs` and evolving the notification contract.
- **Root `bigbrother` (`src/main.rs`, `src/lib.rs`, `src/cli/`, `src/runtime/`)**: Thin CLI (`clap` definitions + subcommand dispatch) and explicit composition root (`AppContext`, `BusinessRuntime`, server bootstrap, hot-reload wiring, `NotificationDeliveryContext`, and OS shutdown signal handling). Removes the tiny standalone `src/util/` module (51 LOC) by placing `signal` inside `src/runtime/` and relocating the tracing guard helper where used.

### 3. Integration and E2E Test Architecture

- Consolidate full-stack and DB-backed integration tests (`server_tests.rs`, `pan115_server_tests.rs`, `quark_server_tests.rs`, `import_workflow_tests.rs`, `playback_tests.rs`, `sync_strm_db_tests.rs`) under a **single Cargo integration test binary** at `tests/e2e/main.rs`, organized into scenario submodules with shared fixtures in `tests/e2e/common/`, avoiding repeated link overhead across separate `tests/*.rs` binaries.
- Promote `#[cfg(test)] TestEndpointOverrides` (currently in `src/interface/cli/context.rs`) to a normal runtime injection option (e.g., `EndpointOverrides` / `ServerRuntimeOptions`, optionally gated behind a `test-support` feature) so `tests/e2e/` compiles cleanly without relying on library-internal `#[cfg(test)]` hooks.
- Drain all 15 files currently listed in `LEGACY_INLINE_TEST_ALLOWLIST` in [tools/check_arch.sh](../../tools/check_arch.sh), starting with `console.rs`'s ~1,030 inline test lines, extracting them into sibling `*_tests.rs` files.

### 4. Web Frontend and Toolchain Alignment

- Keep `web/` in the same repository embedded via `bigbrother-web-assets`; **do not** introduce cross-language DTO code generation (`ts-rs` or OpenAPI codegen) at this stage.
- Internally split the three overgrown frontend files along the same capability lines as the backend:
  - `web/src/lib/api.ts` → `web/src/lib/api/*` (barrel-exported or imported per domain)
  - `web/src/app.css` → `web/src/styles/*`
  - `web/src/lib/settings/settingsController.svelte.ts` → cohesive per-section state helpers
- Update repository tooling alongside the corresponding workspace phase:
  - [Dockerfile](../../Dockerfile): adjust `cargo-chef` planner/builder stages to copy `crates/*/Cargo.toml`.
  - [Makefile](../../Makefile): run `fmt`, `clippy`, and `test` across `--workspace`.
  - [tools/release.sh](../../tools/release.sh): bump version in `[workspace.package]` rather than assuming a single top-level `version = ...`.
  - [tools/generate_entity.sh](../../tools/generate_entity.sh): target `crates/infra/src/entity/model`.
  - [tools/check_arch.sh](../../tools/check_arch.sh): remove layer-import grep checks superseded by Cargo's dependency graph; retain rules the compiler cannot enforce (inline test line caps, legacy allowlist draining, workspace-specific hygiene).

## Considered Options

- **Single crate with `src/lib.rs` + `tests/` only**: Rejected because it leaves all 47.4k production LOC in one compilation unit, keeps `sea-orm`/`teloxide`/`axum`/`lingua`/`rust-embed` coupled in every rebuild, and still relies on shell grep scripts to enforce layer boundaries.
- **5-crate (`core` merging `domain` + `application`) or 6-crate workspace (keeping `config`/`http`/`telegram` inside root `bigbrother`)**: Rejected because it leaves `axum`, `teloxide`, and `config` coupled in the root crate and sacrifices fast isolated builds/tests when iterating on HTTP routes or Telegram handlers.
- **Splitting `bigbrother-infra` into `bigbrother-db` + `bigbrother-adapters`**: Rejected for now because `TmdbMetadataGateway` and `TitleExtractorService` directly depend on SQLite `Cache`/`DatabaseConnection`; splitting them prematurely would introduce pass-through indirection without meaningful decoupling.
- **Top-level vertical slices instead of layered crates with intra-layer capability grouping**: Rejected because BigBrother is a single bounded context (`CONTEXT.md`) backed by one SQLite database with cross-capability workflows such as `subscription::rescan` (combining **File Index**, TMDB lookup, import, and **Subscription** filtering), which would create heavy churn and a sprawling `shared/` bucket.
- **Pure virtual workspace (`apps/bigbrother/`) instead of root package `bigbrother`**: Rejected because keeping `bigbrother` as the root package preserves `cargo run -- server` ergonomics and minimizes churn in `Dockerfile`, `Makefile`, and `tools/release.sh`.
- **Multiple `tests/*.rs` binaries or a separate `crates/e2e-tests` package**: Rejected because multiple `tests/*.rs` binaries multiply linker time for `sea-orm`/`teloxide`/`axum`, while a separate package complicates default `cargo test` invocations.
- **Multi-process/multi-binary deployment split, external SDK publishing, or Rust-to-TS DTO codegen (`ts-rs`/OpenAPI)**: Out of scope; none of the current pain points require separate deployable artifacts or cross-language codegen pipelines.

## Consequences

### Positive

- **Compiler-enforced boundaries**: Cargo's crate graph prevents upward or cross-adapter imports (`http` cannot touch `sea-orm` or `teloxide`; `config` and `telegram` cannot touch `infra`; `clients` cannot touch business types).
- **Parallel incremental builds and faster targeted tests**: `bigbrother-clients` builds in parallel with `domain`/`application`; `web/dist` changes only rebuild `web-assets` and relink the binary; `http`, `telegram`, `domain`, and `application` unit tests run without compiling SQLite or unrelated protocol crates.
- **Cleaner navigation for humans and agents**: `src/cli/` returns to pure CLI dispatch, `src/runtime/` becomes the unmistakable composition root, `application/` and `ports/` mirror business capabilities, and `ConsoleContext` shrinks into isolated Axum route slices.
- **True E2E isolation**: `tests/e2e/` exercises the public runtime entrypoint without library-internal `#[cfg(test)]` backdoors.

### Trade-offs and Risks

- **Explicit visibility discipline**: Moving modules across crate boundaries requires promoting cross-crate items from `pub(crate)` to `pub`, so internal crate surfaces must be kept intentionally small to preserve module depth.
- **Explicit error mapping in `infra`**: Replacing the four cross-crate `impl From<...> for AppError` adds minor boilerplate at adapter boundaries, though it improves error-context locality.
- **Tooling updates during migration**: `Dockerfile`, `Makefile`, `tools/release.sh`, and `tools/generate_entity.sh` must move in lockstep with crate extraction so CI and releases stay green.
- **Documentation drift discipline**: Do not update `AGENTS.md`, `docs/agents/wiring.md`, `docs/agents/testing-seams.md`, or `CODING_STANDARDS.md` ahead of code; update each reference in the phase PR that actually moves the corresponding path.

## Phased Migration Roadmap

Each phase is designed to land as one or more independently mergeable, CI-green PRs:

### Phase 0 — Single-Crate Seam Cleanup (no `Cargo.toml` workspace change)

1. Add `src/lib.rs` alongside `src/main.rs` (zero behavioral change).
2. Relocate pure **Supported Share Link** / `fslink` parsing and pure `ntfy` config validation/defaults into `domain`.
3. Move `src/interface/library_sync.rs` into `application`.
4. Move `NotificationDeliveryContext` out of `src/interface/telegram/delivery.rs` into the runtime composition layer (coordinate with open issue #243 to avoid duplicating or conflicting with its notification-decoupling and contract changes).
5. Refactor `ConsoleContext` into per-slice Axum `.with_state(...)` sub-routers backed by `application::ports` traits (removing `SeaOrmImportRecordRepository` and `SeaOrmSubscriptionRepository` imports from `console.rs`), and extract `console.rs`'s ~1,030 inline test lines into a sibling `*_tests.rs` file.
6. Introduce a thin `EventBus` port trait in `application::ports` and switch Telegram/handler callers to it.
7. Replace the four cross-crate `impl From<...> for AppError` in `src/infrastructure/error_conversions.rs` with explicit boundary mapping helpers.

### Phase 1 — Workspace Bootstrap and Zero-Dependency High-Leverage Crates

1. Convert root `Cargo.toml` to a root-package Cargo Workspace with `[workspace.package]` version management.
2. Extract `crates/web-assets` (move `build.rs` and `rust-embed` asset lookup, keeping both paths workspace-root-relative via `../../web/dist` for `build.rs` and `#[folder = "../../web/dist"]`).
3. Extract `crates/clients` (move `src/infrastructure/client/`).
4. Extract `crates/domain` (move `error` + `domain` + Phase 0 pure helpers).
5. Update `Dockerfile`, `Makefile`, `tools/release.sh`, and `tools/check_arch.sh` for workspace layout.

### Phase 2 — Core Business and Persistence Split

1. Extract `crates/application`, reorganizing flat files and `ports/` into the 6–7 capability subdirectories (`import`, `library`, `file_index`, `subscription`, `drive_auth`, `playback`, `ops`).
2. Extract `crates/infra`, absorbing `src/migration/` alongside DB/repo/cache/event_bus and all port adapters; update `tools/generate_entity.sh`.
3. Confirm `sea-orm` appears **only** in `crates/infra` (and root composition wiring only where passing the database handle, if any—prefer keeping DB handle construction inside `infra`).

### Phase 3 — Interface Isolation, E2E Extraction, and Web Modularization

1. Extract `crates/config` (former `interface/cli/config.rs` + `interface/config_coordinator/`).
2. Extract `crates/http`, migrating remaining `fresh_db()` HTTP tests to in-memory port fakes so `bigbrother-http` carries zero `infra`/`sea-orm` dependencies even in dev-dependencies.
3. Extract `crates/telegram` (zero `infra`/`sea-orm`/`axum`).
4. Organize root `src/` into `main.rs`, `lib.rs`, `cli/`, and `runtime/` (retiring `src/util/`).
5. Promote `TestEndpointOverrides` to a normal runtime injection option (e.g., `EndpointOverrides` / `ServerRuntimeOptions`), move full-stack/DB E2E tests into `tests/e2e/main.rs` + `tests/e2e/common/`, and finish draining `LEGACY_INLINE_TEST_ALLOWLIST` in `tools/check_arch.sh`.
6. In an independent frontend PR, split `web/src/lib/api.ts` → `web/src/lib/api/*`, `web/src/app.css` → `web/src/styles/*`, and modularize `web/src/lib/settings/settingsController.svelte.ts`.
7. Update `AGENTS.md`, `docs/agents/wiring.md`, `docs/agents/testing-seams.md`, and `CODING_STANDARDS.md` to match the final workspace paths and slimmed `tools/check_arch.sh`.
