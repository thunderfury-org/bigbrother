# Composition Root & Wiring Map

Entrypoints for tracing configuration reload, client lifecycles, and runtime services:

- **App runtime & hot-reload hub**: `src/interface/cli/context.rs` (`CliContext`, `BusinessRuntime`, `DynamicLibraryGateway`, `#[cfg(test)] TestEndpointOverrides`)
- **Server bootstrap & routers**: `src/interface/cli/server.rs` (`run_with_shutdown`, HTTP routers, `EventBus`, Telegram polling & delivery) with tests in `src/interface/cli/server_tests.rs`
- **Config coordination**: `src/interface/config_coordinator.rs` (`ConfigCoordinator`, `ConfigReloadHandler`, atomic YAML write, `pending_restart_sections`)
- **Background library sync**: `src/interface/library_sync.rs` (`LibrarySyncController::from_factory`)
- **Web console HTTP context & embedded assets**: `src/interface/http/console.rs` (`ConsoleContext` snapshot factories, `rust_embed` `web/dist`)
- **Event bus & event names**: `src/infrastructure/event_bus/{mod,worker}.rs` (`EventBus`, `EventWorker`) and `src/infrastructure/event/mod.rs` (`Message::NAME`)
- **Telegram runtime, delivery & ingress**: `src/interface/telegram/mod.rs` (`TelegramRuntimeHandle`, `run_managed`), `src/interface/telegram/document_stage.rs` (`TelegramDocumentStage`), `src/interface/telegram/delivery.rs` (`TelegramDeliveryContext`), and `src/interface/telegram/handler.rs` (`ProcessMediaSourcesHandler::processor_factory`)
- **Frontend settings state**: `web/src/lib/settingsState.ts` and `web/src/routes/SettingsPage.svelte`

When referencing an ADR, list or read actual filenames under `docs/adr/` rather than guessing titles from memory.
