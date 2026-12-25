# Agent Notes

## Pointers

- **Domain** — before exploring, or when naming or changing import, subscription, file-index, media-source, config, or drive-auth concepts: `docs/agents/domain.md`
- **Wiring** — when tracing composition roots, hot-reload hubs, event bus, or runtime service entrypoints: `docs/agents/wiring.md`
- **Standards** — when reviewing diffs or checking async snapshot, ADR rollout, boundary, or test hygiene conventions: `CODING_STANDARDS.md`
- **Testing** — when writing `wiremock`, `tests/e2e/`, `EventBus`, or Telegram integration tests: `docs/agents/testing-seams.md`
- **PRs** — when opening, reviewing, or merging pull requests: `docs/agents/pr-workflow.md`
- **Triage** — when classifying an issue or deciding whether to implement: `docs/agents/triage-labels.md`
- **Issues** — when creating, reading, labeling, commenting, or closing GitHub issues: `docs/agents/issue-tracker.md`
- **Release** — when tagging, bumping version, or running `make release` / `make release-tag` / `make changelog`: `docs/agents/release.md`

## Architecture

Root-package Cargo workspace (`bigbrother` root crate + 8 internal library crates under `crates/`). Layer boundaries are enforced by Cargo dependencies:

- `bigbrother-domain` (`crates/domain`): `AppError`/`AppResult`, pure domain models, share/fslink parsing, `ntfy` validators.
- `bigbrother-clients` (`crates/clients`): pure third-party protocol SDKs (zero internal workspace crate deps).
- `bigbrother-config` (`crates/config`): `AppConfig` and `ConfigCoordinator` (depends only on `domain`).
- `bigbrother-application` (`crates/application`): capability-grouped use cases and `ports/` traits (depends only on `domain`).
- `bigbrother-infra` (`crates/infra`): migrations, DB/repo/cache/`EventBus`, and port adapters (sole `sea-orm` crate).
- `bigbrother-web-assets` (`crates/web-assets`): `rust-embed` + `build.rs` for `web/dist`.
- `bigbrother-http` (`crates/http`): Console API slices, Media 302 server, Emby Proxy (zero `infra`/`sea-orm`/`teloxide`).
- `bigbrother-telegram` (`crates/telegram`): Inbound Message Source polling, document staging, and commands (zero `infra`/`sea-orm`/`axum`).
- `bigbrother` (`src/main.rs`, `src/lib.rs`, `src/cli/`, `src/runtime/`, `tests/e2e/`): thin CLI, explicit composition root, public runtime options (`EndpointOverrides`, `ServerRuntimeOptions`), and the single full-stack E2E integration test binary (`tests/e2e/main.rs`).

`web/` is the Svelte console (split into `web/src/lib/api/`, `web/src/styles/`, and `web/src/lib/settings/`); `make build` compiles it. `tools/check_arch.sh` enforces hygiene rules the compiler cannot (300-line inline `#[cfg(test)] mod tests` cap across `crates/`, `src/`, and `tests/`, empty `LEGACY_INLINE_TEST_ALLOWLIST`). Crate `test-support` features are enabled only in `[dev-dependencies]`.

## Errors

Use `AppError` and `AppResult`. Map new failures into existing variants; changing the enum is explicit.

## Workflow

If the current branch is `main` or `master`, create a working branch before edits, commits, or PR prep.

Default run: `cargo run -- server --data-dir ./data`.

Before commit or PR: targeted tests first (`cargo test --workspace --lib`, `cargo test --test e2e`, or `cargo test -p <crate> <filter>`); `cargo check --bin bigbrother` when changing crate boundaries or `test-support` gates; `make lint` for any code change; `make test` unless the change is a small isolated fix. State skipped checks and why.

Commits use `feat:`, `fix:`, `refactor:`, `support:` with an imperative subject. See `docs/agents/pr-workflow.md` for PR evidence and merge gates.

Runtime config lives at `<data-dir>/config/config.yaml`. `data/` is local SQLite, cache, and logs. Committed samples use placeholders; do not copy from `data/`. Redact tokens, chat IDs, cookies, and drive credentials.
