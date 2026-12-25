# Coding Standards

Review-time judgement calls for changes in this repository. Deterministic rules (formatting, `clippy --workspace --all-targets`, `await_holding_lock`, `svelte-check`, tests) are enforced by `make lint` and `make test`. Layer boundaries (`domain`, `application`, `config`, `clients`, `infra`, `web-assets`, `http`, `telegram`) are enforced directly by Cargo workspace dependencies.

## Async Snapshot Isolation

- Capture per-operation snapshots at the outermost task entrypoint before the first `.await`. Downstream domain and application services operate against that frozen snapshot rather than re-reading live `RwLock` handles between intermediate `.await` steps.
- When updating credentials in-place risks mutating an active job's state (such as password updates on `pan123::Client`), produce a new immutable credential snapshot wrapper that shares only non-secret token/lock coordination state as needed, and isolate disk caches cleanly on identity changes.
- Across durable queue boundaries (`EventBus`), never assume the consumer's current active credential matches the credential active at enqueue time: if payload identifiers are credential-scoped (such as Telegram `file_id`), resolve at ingress, bind a non-secret origin fingerprint to the event while retaining bounded originating client snapshots, or drain queued work before switching.

## Staged ADR Rollouts

- When a parent PRD splits an ADR across sequential issues, keep UI badges, banners, and save feedback strictly honest to current runtime behavior. Record an explicit interim boundary comment next to the relevant backend and frontend code citing both the ADR and the follow-up issue. This satisfies `docs/agents/domain.md` Rule 4.

## Boundaries and Module Consistency

- Keep third-party API field names, endpoints, and protocol quirks inside `crates/clients`; translate them into domain/application concepts in adapters under `crates/infra`.
- Map adapter errors into existing `AppError` variants at the boundary via explicit mapping helpers in `crates/infra/src/error_conversions.rs` (no cross-crate `impl From<...> for AppError`); keep HTTP and Telegram transport rendering in `crates/http` and `crates/telegram`, delegating shared HTTP status mapping to `crates/http/src/console/response.rs::app_error_status` (or `upstream_app_error_status` where a route calls an external drive/media service directly and maps upstream failures to `502`).
- Match adjacent modules rather than introducing speculative cross-cutting abstractions or extra shared layers.

## Test Hygiene

- `tools/check_arch.sh` enforces the 300-line cap on inline `#[cfg(test)] mod tests { ... }` modules across `crates/`, `src/`, and `tests/`, and asserts `LEGACY_INLINE_TEST_ALLOWLIST` remains empty. Extract larger unit test suites into sibling `#[cfg(test)] #[path = "*_tests.rs"] mod tests;` files, and place full-stack/DB E2E suites in `tests/e2e/main.rs` using `EndpointOverrides` / `ServerRuntimeOptions` from `src/lib.rs`.
- Keep timing and rate-limit tests deterministic: warm HTTP connections first and assert lower bounds on multi-call client elapsed durations (or paused Tokio time) rather than server-arrival timestamps across cold sockets.

## Web Console UI & Visual Verification

- Start new console pages or major view redesigns with an explicit layout and interaction design pass (controlled reading width, clear visual hierarchy, restrained primary CTAs, and dirty/empty/error states) rather than appending flat `.panel` card grids at the end of backend PRs.
- Preserve `CONTEXT.md` domain boundaries conceptually, but write Web console labels and status text in natural operator-facing Chinese (avoid bilingual developer-jargon parentheses such as `中文（English Term）` or raw booleans/enums).
- Keep route files focused by extracting cohesive sections and reusable controls under `web/src/lib/` instead of letting single `.svelte` routes grow into 1,000+ line monoliths.
- For new console pages or layout/visual changes, inspect rendered desktop (`1280x800`) and mobile (`430x932`) screenshots via headless browser before finishing; do not rely solely on `happy-dom` DOM tests.
