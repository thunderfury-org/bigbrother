# Coding Standards

Review-time judgement calls for changes in this repository. Deterministic rules (formatting, `clippy --all-targets`, `await_holding_lock`, layer-import direction, `svelte-check`, tests) are enforced by `make lint` and `make test`.

## Async Snapshot Isolation

- Capture per-operation snapshots at the outermost task entrypoint before the first `.await`. Downstream domain and application services operate against that frozen snapshot rather than re-reading live `RwLock` handles between intermediate `.await` steps.
- When updating credentials in-place risks mutating an active job's state (such as password updates on `pan123::Client`), produce a new immutable credential snapshot wrapper that shares only non-secret token/lock coordination state as needed, and isolate disk caches cleanly on identity changes.
- Across durable queue boundaries (`EventBus`), never assume the consumer's current active credential matches the credential active at enqueue time: if payload identifiers are credential-scoped (such as Telegram `file_id`), resolve at ingress, bind a non-secret origin fingerprint to the event while retaining bounded originating client snapshots, or drain queued work before switching.

## Staged ADR Rollouts

- When a parent PRD splits an ADR across sequential issues, keep UI badges, banners, and save feedback strictly honest to current runtime behavior. Record an explicit interim boundary comment next to the relevant backend and frontend code citing both the ADR and the follow-up issue. This satisfies `docs/agents/domain.md` Rule 4.

## Boundaries and Module Consistency

- Keep third-party API field names, endpoints, and protocol quirks inside `infrastructure/client`; translate them into domain/application concepts in adapters.
- Map adapter errors into existing `AppError` variants at the boundary; keep HTTP and Telegram transport rendering in `interface`.
- Match adjacent modules rather than introducing speculative cross-cutting abstractions or extra shared layers.

## Test Hygiene

- `tools/check_arch.sh` enforces the 300-line cap on inline `#[cfg(test)] mod tests { ... }` modules for new and non-grandfathered files; when substantially modifying a grandfathered file in `LEGACY_INLINE_TEST_ALLOWLIST`, extract its tests into a sibling `#[cfg(test)] #[path = "*_tests.rs"] mod tests;` file and remove it from the allowlist.
- Keep timing and rate-limit tests deterministic: warm HTTP connections first and assert lower bounds on multi-call client elapsed durations (or paused Tokio time) rather than server-arrival timestamps across cold sockets.
