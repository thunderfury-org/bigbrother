use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use teloxide::prelude::*;
use tracing::{error, info, warn};

use bigbrother_application::{
    library::delete_media::DeleteMediaService,
    ports::{
        EventPublisher, EventPublisherHandle, Message as OutboundMessage, MessageSender,
        publish_event,
    },
};
use bigbrother_config::{
    config::{AppConfig, TelegramSourceConfig},
    coordinator::{ConfigReloadHandler, EditableSection},
};
use bigbrother_domain::error::{AppError, AppResult};
pub mod delete;
pub mod document_stage;
pub mod export;
pub mod file_index;
pub mod handler;

#[cfg(test)]
pub(crate) mod test_support;

pub use document_stage::TelegramDocumentStage;

#[derive(Clone)]
pub(crate) struct EventPublisherSender(pub(crate) EventPublisherHandle);

impl MessageSender for EventPublisherSender {
    async fn send(&self, payload: &OutboundMessage) -> AppResult<()> {
        publish_event(self.0.as_ref(), payload).await
    }
}

const NO_VALID_MEDIA_SOURCE_MESSAGE: &str =
    "未发现有效分享链接，仅支持 Pan123、115 分享链接，或 fslink、.json/.cas 文件";
const MAX_RETAINED_BOTS: usize = 8;

pub fn telegram_bot_key(token: &str) -> Option<String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    let digest = Sha256::digest(trimmed.as_bytes());
    Some(hex::encode(digest))
}

#[derive(Debug, PartialEq, Eq)]
enum SourceHandling {
    Ignore,
    NotifyNoValidMediaSource,
    Process { confirm: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TelegramConfigKey {
    enabled: bool,
    bot_token: String,
    user_id: i64,
    api_url: Option<String>,
}

#[derive(Clone)]
pub struct TelegramRuntimeSnapshot {
    key: TelegramConfigKey,
    bot: Option<teloxide::Bot>,
    authorized_user_id: UserId,
    // Normal TgDocument ingress stages bytes into TelegramDocumentStage so queued documents
    // survive both token hot-reloads and restarts without persisting rotated secrets outside
    // config.yaml; retained_bots remains an in-memory fallback for transient ingress download
    // failures and legacy un-staged EventBus rows.
    retained_bots: Vec<(String, teloxide::Bot)>,
}

impl PartialEq for TelegramRuntimeSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for TelegramRuntimeSnapshot {}

impl TelegramRuntimeSnapshot {
    fn from_parts(
        key: TelegramConfigKey,
        bot: Option<teloxide::Bot>,
        authorized_user_id: UserId,
    ) -> Self {
        let retained_bots = bot
            .as_ref()
            .and_then(|active_bot| {
                telegram_bot_key(&key.bot_token).map(|bot_key| vec![(bot_key, active_bot.clone())])
            })
            .unwrap_or_default();
        Self {
            key,
            bot,
            authorized_user_id,
            retained_bots,
        }
    }

    pub fn from_config(config: &TelegramSourceConfig) -> AppResult<Self> {
        let authorized_user_id = u64::try_from(config.user_id)
            .map(UserId)
            .map_err(|_| AppError::InvalidParameter("invalid telegram user id".to_owned()))?;
        let parsed_api_url = match config.get_api_url() {
            Some(api_url) => {
                let url = url::Url::parse(api_url).map_err(|e| {
                    AppError::InvalidParameter(format!("invalid telegram api_url '{api_url}': {e}"))
                })?;
                if url.scheme() != "http" && url.scheme() != "https" {
                    return Err(AppError::InvalidParameter(format!(
                        "invalid telegram api_url '{api_url}': scheme must be http or https"
                    )));
                }
                if url.cannot_be_a_base() {
                    return Err(AppError::InvalidParameter(format!(
                        "invalid telegram api_url '{api_url}': url cannot be a base"
                    )));
                }
                Some(url)
            }
            None => None,
        };

        let trimmed_token = config.bot_token.trim().to_owned();
        let api_url = parsed_api_url.as_ref().map(|url| url.as_str().to_owned());
        let bot = if trimmed_token.is_empty() {
            None
        } else {
            let mut bot = teloxide::Bot::new(trimmed_token.as_str());
            if let Some(url) = parsed_api_url {
                bot = bot.set_api_url(url);
            }
            Some(bot)
        };

        Ok(Self::from_parts(
            TelegramConfigKey {
                enabled: config.enabled,
                bot_token: trimmed_token,
                user_id: config.user_id,
                api_url,
            },
            bot,
            authorized_user_id,
        ))
    }

    #[cfg(test)]
    pub fn bot(&self) -> Option<teloxide::Bot> {
        self.bot.clone()
    }

    pub fn polling_bot(&self) -> Option<teloxide::Bot> {
        if self.key.enabled {
            self.bot.clone()
        } else {
            None
        }
    }

    pub fn bot_for_origin(&self, origin_bot_key: Option<&str>) -> Option<teloxide::Bot> {
        match origin_bot_key {
            None => self.bot.clone(),
            Some(origin_key) => self
                .retained_bots
                .iter()
                .rev()
                .find(|(key, _)| key == origin_key)
                .map(|(_, bot)| bot.clone()),
        }
    }

    pub fn authorized_user_id(&self) -> UserId {
        self.authorized_user_id
    }

    pub fn sender_target(&self) -> Option<(teloxide::Bot, i64)> {
        self.bot.clone().map(|bot| (bot, self.key.user_id))
    }

    fn merge_retained_bots_from(&mut self, previous: &Self) {
        let Some(active_bot) = self.bot.clone() else {
            // Token cleared/revoked: purge retained bots so no further API calls use cleared tokens.
            self.retained_bots.clear();
            return;
        };
        let Some(active_key) = telegram_bot_key(&self.key.bot_token) else {
            self.retained_bots.clear();
            return;
        };

        let mut merged: Vec<(String, teloxide::Bot)> = previous
            .retained_bots
            .iter()
            .filter(|(key, _)| key != &active_key)
            .cloned()
            .collect();
        merged.push((active_key, active_bot));
        if merged.len() > MAX_RETAINED_BOTS {
            let overflow = merged.len() - MAX_RETAINED_BOTS;
            merged.drain(..overflow);
        }
        self.retained_bots = merged;
    }
}

/// Shared atomic Telegram configuration snapshot and reload coordinator handle.
#[derive(Clone)]
pub struct TelegramRuntimeHandle {
    state_tx: Arc<tokio::sync::watch::Sender<TelegramRuntimeSnapshot>>,
}

impl TelegramRuntimeHandle {
    pub fn from_config(config: &TelegramSourceConfig) -> AppResult<Self> {
        let snapshot = TelegramRuntimeSnapshot::from_config(config)?;
        let (state_tx, _) = tokio::sync::watch::channel(snapshot);
        Ok(Self {
            state_tx: Arc::new(state_tx),
        })
    }

    #[cfg(test)]
    pub fn from_bot_for_test(bot: teloxide::Bot, user_id: i64) -> Self {
        let bot_token = bot.token().trim().to_owned();
        let api_url = Some(bot.api_url().as_str().to_owned());
        let authorized_user_id = u64::try_from(user_id)
            .map(UserId)
            .expect("valid test telegram user id");
        let enabled = !bot_token.is_empty();
        let bot = enabled.then_some(bot);
        let snapshot = TelegramRuntimeSnapshot::from_parts(
            TelegramConfigKey {
                enabled,
                bot_token,
                user_id,
                api_url,
            },
            bot,
            authorized_user_id,
        );
        let (state_tx, _) = tokio::sync::watch::channel(snapshot);
        Self {
            state_tx: Arc::new(state_tx),
        }
    }

    pub fn bot_for_origin(&self, origin_bot_key: Option<&str>) -> Option<teloxide::Bot> {
        self.state_tx.borrow().bot_for_origin(origin_bot_key)
    }

    pub fn authorized_user_id(&self) -> UserId {
        self.state_tx.borrow().authorized_user_id()
    }

    pub fn sender_target(&self) -> Option<(teloxide::Bot, i64)> {
        self.state_tx.borrow().sender_target()
    }

    pub fn apply_config(&self, config: &TelegramSourceConfig) -> AppResult<bool> {
        let mut next = TelegramRuntimeSnapshot::from_config(config)?;
        let changed = self.state_tx.send_if_modified(|current| {
            if *current == next {
                false
            } else {
                next.merge_retained_bots_from(current);
                *current = next;
                true
            }
        });
        Ok(changed)
    }

    fn subscribe(&self) -> tokio::sync::watch::Receiver<TelegramRuntimeSnapshot> {
        self.state_tx.subscribe()
    }
}

#[async_trait::async_trait]
impl ConfigReloadHandler for TelegramRuntimeHandle {
    async fn on_section_updated(
        &self,
        section: EditableSection,
        _previous: &AppConfig,
        current: &AppConfig,
    ) {
        if section != EditableSection::SourcesTelegram {
            return;
        }
        match self.apply_config(&current.sources.telegram) {
            Ok(true) => info!("Reloaded Telegram inbound source configuration"),
            Ok(false) => {}
            Err(err) => error!("Failed to reload Telegram inbound source configuration: {err}"),
        }
    }
}

pub type DeleteMediaServiceFactory = Arc<dyn Fn() -> DeleteMediaService + Send + Sync>;

#[derive(Clone)]
pub struct BotRuntime {
    pub telegram: TelegramRuntimeHandle,
    notify: EventPublisherSender,
    event_bus: EventPublisherHandle,
    document_stage: TelegramDocumentStage,
    delete_media_factory: Option<DeleteMediaServiceFactory>,
}

pub struct BotRuntimeArgs {
    pub telegram: TelegramRuntimeHandle,
    pub event_bus: EventPublisherHandle,
    pub document_stage: TelegramDocumentStage,
    pub delete_media_factory: Option<DeleteMediaServiceFactory>,
}

impl BotRuntime {
    pub fn new(args: BotRuntimeArgs) -> Self {
        let notify = EventPublisherSender(args.event_bus.clone());
        Self {
            telegram: args.telegram,
            notify,
            event_bus: args.event_bus,
            document_stage: args.document_stage,
            delete_media_factory: args.delete_media_factory,
        }
    }

    fn user_id(&self) -> UserId {
        self.telegram.authorized_user_id()
    }

    fn notify_service(&self) -> &EventPublisherSender {
        &self.notify
    }

    fn event_bus(&self) -> &dyn EventPublisher {
        self.event_bus.as_ref()
    }

    fn document_stage(&self) -> &TelegramDocumentStage {
        &self.document_stage
    }

    pub(crate) fn snapshot_delete_media_service(&self) -> Option<DeleteMediaService> {
        self.delete_media_factory.as_ref().map(|factory| factory())
    }
}

const DEFAULT_INITIAL_RETRY_DELAY: Duration = Duration::from_secs(5);
const DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

enum SessionStop {
    Completed,
    Reload,
    Shutdown,
}

pub async fn run_managed(runtime: BotRuntime, shutdown_rx: tokio::sync::watch::Receiver<bool>) {
    run_managed_with_options(
        runtime,
        shutdown_rx,
        DEFAULT_INITIAL_RETRY_DELAY,
        DEFAULT_GRACEFUL_SHUTDOWN_TIMEOUT,
    )
    .await;
}

async fn run_managed_with_options(
    runtime: BotRuntime,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    initial_retry_delay: Duration,
    graceful_shutdown_timeout: Duration,
) {
    let mut config_rx = runtime.telegram.subscribe();

    loop {
        if *shutdown_rx.borrow() {
            info!("Telegram managed runtime shutdown requested before starting");
            break;
        }

        let current = config_rx.borrow_and_update().clone();
        let Some(bot) = current.polling_bot() else {
            info!(
                "Telegram inbound source is disabled or bot_token is empty; polling staying idle"
            );
            tokio::select! {
                res = config_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                }
                _ = shutdown_rx.wait_for(|&s| s) => {
                    info!("Shutting down idle Telegram bot runtime...");
                    break;
                }
            }
            continue;
        };

        let (session_stop_tx, session_stop_rx) = tokio::sync::watch::channel(false);
        let mut session_handle = tokio::spawn(run_session_with_retry(
            bot,
            runtime.clone(),
            session_stop_rx,
            initial_retry_delay,
            graceful_shutdown_timeout,
        ));

        let stop_reason = tokio::select! {
            res = &mut session_handle => {
                if let Err(err) = res && !err.is_cancelled() {
                    error!("Telegram managed session task panicked or failed: {err}");
                }
                SessionStop::Completed
            }
            res = config_rx.changed() => {
                match res {
                    Ok(()) => SessionStop::Reload,
                    Err(_) => SessionStop::Shutdown,
                }
            }
            _ = shutdown_rx.wait_for(|&s| s) => SessionStop::Shutdown,
        };

        match stop_reason {
            SessionStop::Reload => {
                info!("Telegram config updated; restarting polling session");
                let _ = session_stop_tx.send(true);
                let _ = session_handle.await;
            }
            SessionStop::Shutdown => {
                let _ = session_stop_tx.send(true);
                let _ = session_handle.await;
                break;
            }
            SessionStop::Completed => {
                if *shutdown_rx.borrow() {
                    break;
                }
                if config_rx.has_changed().unwrap_or(false) {
                    continue;
                }
                warn!(
                    "Telegram dispatcher session ended unexpectedly; restarting in {:?}",
                    initial_retry_delay
                );
                tokio::select! {
                    _ = tokio::time::sleep(initial_retry_delay) => {}
                    res = config_rx.changed() => {
                        if res.is_err() {
                            break;
                        }
                    }
                    _ = shutdown_rx.wait_for(|&s| s) => {
                        break;
                    }
                }
            }
        }
    }
}

async fn run_session_with_retry(
    bot: teloxide::Bot,
    runtime: BotRuntime,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    initial_retry_delay: Duration,
    graceful_shutdown_timeout: Duration,
) {
    let handler = dptree::entry()
        .branch(Update::filter_channel_post().endpoint(handle_channel_post))
        .branch(Update::filter_message().endpoint(handle_message))
        .branch(Update::filter_callback_query().endpoint(delete::handle_delete_callback_query));

    let mut backoff = initial_retry_delay;
    let max_backoff = Duration::from_secs(60);

    loop {
        if *shutdown_rx.borrow() {
            info!("Telegram bot shutdown requested before starting");
            break;
        }

        info!("Starting Telegram bot dispatcher...");

        let bot_for_task = bot.clone();
        let handler_for_task = handler.clone();
        let runtime_for_task = runtime.clone();

        let mut dispatcher = Dispatcher::builder(bot_for_task.clone(), handler_for_task)
            .dependencies(dptree::deps![runtime_for_task])
            .build();

        let shutdown_token = dispatcher.shutdown_token();
        let mut shutdown_watch = shutdown_rx.clone();

        let mut dispatch_handle = tokio::spawn(async move {
            let listener = teloxide::update_listeners::polling_default(bot_for_task).await;
            let error_handler = teloxide::error_handlers::LoggingErrorHandler::with_custom_text(
                "An error from the update listener",
            );
            dispatcher
                .try_dispatch_with_listener(listener, error_handler)
                .await
        });

        tokio::select! {
            join_res = &mut dispatch_handle => {
                match join_res {
                    Ok(Ok(())) => {
                        info!("Telegram bot dispatcher stopped gracefully");
                        break;
                    }
                    Ok(Err(err)) => {
                        if *shutdown_rx.borrow() {
                            info!("Telegram bot stopping due to shutdown signal");
                            break;
                        }
                        warn!(
                            "Telegram bot initialization failed: {err}. Retrying in {:?} in background...",
                            backoff
                        );
                        tokio::select! {
                            _ = tokio::time::sleep(backoff) => {}
                            _ = async { let _ = shutdown_rx.wait_for(|&s| s).await; } => {
                                info!("Telegram bot retry cancelled by shutdown signal");
                                break;
                            }
                        }
                        backoff = (backoff * 2).min(max_backoff);
                    }
                    Err(join_err) => {
                        if *shutdown_rx.borrow() || join_err.is_cancelled() {
                            info!("Telegram bot stopping due to shutdown signal");
                            break;
                        }
                        error!("Telegram bot task failed unexpectedly: {join_err}");
                        tokio::select! {
                            _ = tokio::time::sleep(backoff) => {}
                            _ = async { let _ = shutdown_rx.wait_for(|&s| s).await; } => {
                                info!("Telegram bot retry cancelled by shutdown signal");
                                break;
                            }
                        }
                        backoff = (backoff * 2).min(max_backoff);
                    }
                }
            }
            _ = async { let _ = shutdown_watch.wait_for(|&s| s).await; } => {
                info!("Shutdown signal received, stopping Telegram bot...");
                match shutdown_token.shutdown() {
                    Ok(shutdown_fut) => {
                        if tokio::time::timeout(graceful_shutdown_timeout, shutdown_fut)
                            .await
                            .is_err()
                        {
                            warn!("Telegram bot graceful shutdown timed out, aborting task");
                            dispatch_handle.abort();
                        }
                        let _ = dispatch_handle.await;
                    }
                    Err(_) => {
                        dispatch_handle.abort();
                        let _ = dispatch_handle.await;
                    }
                }
                break;
            }
        }
    }
}

async fn handle_channel_post(
    bot: teloxide::Bot,
    runtime: BotRuntime,
    msg: Message,
) -> ResponseResult<()> {
    let sources = file_index::extract_media_sources(&msg);
    let source_context = file_index::telegram_source_context_from_message(&msg, true, None);
    if matches!(
        decide_source_handling(true, &sources),
        SourceHandling::Ignore
    ) {
        info!(
            source_chat_id = source_context.source_chat_id(),
            source_message_id = source_context.source_message_id(),
            source_message_link = ?source_context.source_message_link(),
            extracted_media_sources = 0,
            "Skipping channel source record without media sources"
        );
        return Ok(());
    }

    let description = file_index::message_description(&msg);
    info!(
        source_chat_id = source_context.source_chat_id(),
        source_message_id = source_context.source_message_id(),
        source_message_link = ?source_context.source_message_link(),
        extracted_media_sources = sources.len(),
        "Received channel source record with media sources"
    );

    stage_and_publish_sources(
        &bot,
        &runtime,
        sources,
        description,
        &source_context,
        true,
        None,
    )
    .await;

    Ok(())
}

async fn handle_message(
    bot: teloxide::Bot,
    runtime: BotRuntime,
    msg: Message,
) -> ResponseResult<()> {
    info!("Received message from {:?}", msg.chat);

    let authorized_user_id = runtime.user_id();
    if msg.from.as_ref().is_none_or(|u| u.id != authorized_user_id) {
        info!("Ignoring message from unauthorized user: {:?}", msg.from);
        return Ok(());
    }

    if let Some(text) = msg.text()
        && let Some(keyword) = delete::parse_delete_command(text)
    {
        return delete::handle_delete_command(&bot, &runtime, &msg, keyword).await;
    }

    let sources = file_index::extract_media_sources(&msg);
    let description = file_index::message_description(&msg);
    let reply_to = msg.from.as_ref().map(|_| msg.id.0);
    let source_context = file_index::telegram_source_context_from_message(&msg, false, reply_to);
    info!(
        source_chat_id = source_context.source_chat_id(),
        source_message_id = source_context.source_message_id(),
        source_message_link = ?source_context.source_message_link(),
        extracted_media_sources = sources.len(),
        "Received private source record"
    );
    let handling = decide_source_handling(false, &sources);

    let confirm = match handling {
        SourceHandling::Ignore => return Ok(()),
        SourceHandling::NotifyNoValidMediaSource => {
            if let Err(err) = runtime
                .notify_service()
                .send(&OutboundMessage::new(
                    NO_VALID_MEDIA_SOURCE_MESSAGE,
                    reply_to,
                ))
                .await
            {
                error!("Failed to send no-valid-media-source message: {err}");
            }
            return Ok(());
        }
        SourceHandling::Process { confirm } => confirm,
    };

    let total_sources = sources.len();
    let published_sources = stage_and_publish_sources(
        &bot,
        &runtime,
        sources,
        description,
        &source_context,
        false,
        reply_to,
    )
    .await;

    if !published_sources.is_empty() {
        let confirm = if published_sources.len() == total_sources {
            confirm
        } else {
            import_start_message(&published_sources)
        };
        file_index::send_observation_notification(
            runtime.notify_service(),
            Some(&source_context),
            reply_to,
            "import_start",
            confirm,
        )
        .await;
    }

    Ok(())
}

async fn stage_and_publish_sources(
    bot: &teloxide::Bot,
    runtime: &BotRuntime,
    sources: Vec<file_index::MediaSource>,
    description: Option<String>,
    source_context: &file_index::SourceContext,
    channel_post: bool,
    reply_to_message_id: Option<i32>,
) -> Vec<file_index::MediaSource> {
    let bot_key = telegram_bot_key(bot.token());
    let mut published_sources = Vec::new();

    for source in sources {
        let (telegram_bot_key, staged_document_key) = match &source {
            file_index::MediaSource::TgDocument { file_id, file_name } => {
                match document_stage::download_tg_document_bytes_with_retries(
                    bot,
                    file_id,
                    file_name,
                    document_stage::DEFAULT_INGRESS_RETRY_DELAYS,
                )
                .await
                {
                    Ok(bytes) => match runtime.document_stage().write_bytes(&bytes).await {
                        Ok(stage_key) => (bot_key.clone(), Some(stage_key)),
                        Err(err) => {
                            warn!(
                                file_name = %file_name,
                                error = %err,
                                "Failed to stage downloaded Telegram document to cache; falling back to deferred fetch"
                            );
                            (bot_key.clone(), None)
                        }
                    },
                    Err(err) if !err.is_retryable() => {
                        warn!(
                            file_name = %file_name,
                            error = %err,
                            "Skipping permanent Telegram document error at ingress"
                        );
                        file_index::send_import_error(
                            runtime.notify_service(),
                            Some(source_context),
                            reply_to_message_id,
                            "JSON/CAS 文件处理失败",
                            &err,
                        )
                        .await;
                        continue;
                    }
                    Err(err) => {
                        warn!(
                            file_name = %file_name,
                            error = %err,
                            "Failed to download Telegram document at ingress; falling back to deferred fetch"
                        );
                        (bot_key.clone(), None)
                    }
                }
            }
            file_index::MediaSource::ShareUrl(_) | file_index::MediaSource::Fslink(_) => {
                (None, None)
            }
        };

        let event = file_index::ProcessMediaSources {
            source: source.clone(),
            description: description.clone(),
            source_context: Some(source_context.clone()),
            channel_post,
            reply_to_message_id,
            telegram_bot_key,
            staged_document_key: staged_document_key.clone(),
        };
        info!(
            source_kind = event.source.kind(),
            source_chat_id = ?event.source_chat_id(),
            source_message_id = ?event.source_message_id(),
            source_message_link = ?event.source_message_link(),
            staged_document = event.staged_document_key.is_some(),
            "Publishing ProcessMediaSources event"
        );
        match publish_event(runtime.event_bus(), &event).await {
            Ok(()) => published_sources.push(source),
            Err(err) => {
                if let Some(stage_key) = staged_document_key.as_deref() {
                    runtime.document_stage().remove(stage_key).await;
                }
                error!("Failed to publish ProcessMediaSources event: {err}");
            }
        }
    }

    published_sources
}

fn decide_source_handling(
    channel_post: bool,
    sources: &[file_index::MediaSource],
) -> SourceHandling {
    if sources.is_empty() {
        return if channel_post {
            SourceHandling::Ignore
        } else {
            SourceHandling::NotifyNoValidMediaSource
        };
    }

    SourceHandling::Process {
        confirm: import_start_message(sources),
    }
}

fn import_start_message(sources: &[file_index::MediaSource]) -> String {
    match sources {
        [file_index::MediaSource::ShareUrl(url)] => format!("开始处理分享: {url}"),
        [file_index::MediaSource::Fslink(_)] => "开始处理秒传".to_owned(),
        [file_index::MediaSource::TgDocument { file_name, .. }] => {
            format!("开始处理文件: {file_name}")
        }
        _ => format!("发现 {} 个有效来源，开始处理", sources.len()),
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
