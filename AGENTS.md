# Agent Notes

## Pointers

- **Domain** — before exploring, or when naming or changing import, subscription, file-index, media-source, config, or drive-auth concepts: `docs/agents/domain.md`
- **Wiring** — when tracing composition roots, hot-reload hubs, event bus, or runtime service entrypoints: `docs/agents/wiring.md`
- **Standards** — when reviewing diffs or checking async snapshot, ADR rollout, boundary, or test hygiene conventions: `CODING_STANDARDS.md`
- **Testing** — when writing `wiremock`, `server_tests`, `EventBus`, or Telegram integration tests: `docs/agents/testing-seams.md`
- **PRs** — when opening, reviewing, or merging pull requests: `docs/agents/pr-workflow.md`
- **Triage** — when classifying an issue or deciding whether to implement: `docs/agents/triage-labels.md`
- **Issues** — when creating, reading, labeling, commenting, or closing GitHub issues: `docs/agents/issue-tracker.md`
- **Release** — when tagging, bumping version, or running `make release` / `make release-tag` / `make changelog`: `docs/agents/release.md`

## Architecture

Layered module flow: `interface` -> `infrastructure` -> `application` -> `domain` -> `error` (enforced by `tools/check_arch.sh`). Ports (traits) live in `application/ports`; adapters live in `infrastructure`; composition root is `interface`.

The root crate is `bigbrother` (binary-only; no `--lib`). `web/` is the Svelte console; `make build` compiles it.

## Errors

Use `AppError` and `AppResult`. Map new failures into existing variants; changing the enum is explicit.

## Workflow

If the current branch is `main` or `master`, create a working branch before edits, commits, or PR prep.

Default run: `cargo run -- server --data-dir ./data`.

Before commit or PR: targeted tests first; `make lint` for any code change; `make test` unless the change is a small isolated fix. State skipped checks and why.

Commits use `feat:`, `fix:`, `refactor:`, `support:` with an imperative subject. See `docs/agents/pr-workflow.md` for PR evidence and merge gates.

Runtime config lives at `<data-dir>/config/config.yaml`. `data/` is local SQLite, cache, and logs. Committed samples use placeholders; do not copy from `data/`. Redact tokens, chat IDs, cookies, and drive credentials.
