# Pull Request Workflow

Checklist for opening, reviewing, and merging PRs in this repository.

## Required PR Contents

- **Summary**: concise list of behavior changes and affected modules.
- **Linked issue**: `Closes #<issue>` (plus parent PRD when applicable).
- **Interface / payload evidence**: concrete request/response payloads, Telegram transcripts, or UI badge/state changes whenever user-visible HTTP, Telegram, or playback behavior changes. When adding a Web console page or changing visual layout, include desktop (`1280x800`) and mobile (`430x932`) rendered visual verification evidence.
- **Test evidence**: exact results from `make lint` and `make test` (note any skipped checks and why).

## Pre-Merge Gates

1. All required CI checks (`check` in `.github/workflows/rust.yaml`) must pass on the current `headSha`.
2. Automated PR review from `chatgpt-codex-connector`: if a `Codex Review Summary` comment shows `codex-review-state` `status: "running"`, wait until `code_review.status` reaches `"completed"` (with 👍 reaction or posted review comments) before merging, unless the user explicitly asks to skip waiting. Address or explicitly disposition any Codex review findings before merge.
3. Squash-merge into `main`, then fast-forward local `main` and remove the merged working branch.
