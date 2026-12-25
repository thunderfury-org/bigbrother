# Composition Root & Wiring Map

Entrypoints for tracing configuration reload, client lifecycles, and runtime services:

- **App runtime & hot-reload hub**: `src/runtime/context.rs` (`CliContext`, `BusinessRuntime`, `DynamicLibraryGateway`, `EndpointOverrides`)
- **Server bootstrap & routers**: `src/runtime/server.rs` (`run_with_shutdown`, `run_with_shutdown_with_options`, `ServerRuntimeOptions`, HTTP routers, `EventBus`, Telegram polling & delivery); re-exported via `src/lib.rs`; E2E tests in `tests/e2e/main.rs` (`tests/e2e/server_*.rs`)
- **Notification delivery**: `src/runtime/notifications.rs` (`NotificationDeliveryContext`, `on_send_telegram_message`)
- **CLI dispatch & auth helpers**: `src/cli/mod.rs` and `src/runtime/handler.rs` (`run_auth_pan115_with_endpoints`, `run_auth_quark_with_endpoints`)
- **Config coordination**: `crates/config/src/config.rs` (`AppConfig`) and `crates/config/src/coordinator/{mod,patch,validate,views}.rs` (`ConfigCoordinator`, `ConfigReloadHandler`, atomic YAML write, `pending_restart_sections`)
- **Application use cases & ports**: `crates/application/src/{file_index,import,library,subscription,drive_auth,playback,ops}/` and `crates/application/src/ports/` (including `library/library_sync.rs` `LibrarySyncController::from_factory`)
- **Web console HTTP slices & embedded assets**: `crates/http/src/console/{mod,imports,files,library,subscriptions,settings,community,share,response}.rs`, `crates/http/src/media.rs`, `crates/http/src/emby_proxy.rs`, and `crates/web-assets/` (`rust_embed` `web/dist`, served via `crates/http/src/console_assets.rs`)
- **Event bus, migrations & adapters**: `crates/infra/src/event_bus/{mod,worker}.rs` (`EventBus`, `EventWorker`), `crates/application/src/ports/event_bus.rs` (`Message::NAME`), `crates/infra/src/migration/`, `crates/infra/src/repo/`, and `crates/clients/src/`
- **Telegram runtime & ingress**: `crates/telegram/src/lib.rs` (`TelegramRuntimeHandle`, `BotRuntime`, `run_managed`), `crates/telegram/src/document_stage.rs` (`TelegramDocumentStage`), `crates/telegram/src/delete.rs`, and `crates/telegram/src/handler.rs` (`ProcessMediaSourcesHandler::processor_factory`)
- **Frontend settings state & modularized assets**: `web/src/lib/settings/{settingsController.svelte.ts,drivesController.svelte.ts,notificationsController.svelte.ts,sourceSitesController.svelte.ts,integrationTestsController.svelte.ts,settingsReadiness.ts,settingsUrl.ts}`, `web/src/lib/api/`, `web/src/styles/`, and `web/src/routes/SettingsPage.svelte`

When referencing an ADR, list or read actual filenames under `docs/adr/` rather than guessing titles from memory.
