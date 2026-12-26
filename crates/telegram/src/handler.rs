use tracing::{error, info, warn};

use crate::{
    TelegramDocumentStage, TelegramRuntimeHandle,
    document_stage::download_tg_document_bytes,
    file_index::{MediaSource, ProcessMediaSources, send_import_error, send_import_results},
};
use bigbrother_application::import::media_source_observation::{
    MediaSourceObservation, ObservationNotice, ProcessObservationService,
};
use bigbrother_application::ops::import_summary::{
    source_for_fslink, source_for_share_url, source_for_telegram_document,
};
use bigbrother_application::ports::{EventPublisher, EventPublisherHandle, ShareResolverHandle};
use bigbrother_domain::{
    error::{AppError, AppResult},
    import_record::ImportSource,
    share::{RawFile, ShareFileParser},
};

#[derive(Clone)]
pub struct ProcessMediaSourcesHandler {
    pub processor_factory: std::sync::Arc<dyn Fn() -> ProcessObservationService + Send + Sync>,
    pub event_bus: EventPublisherHandle,
    pub share_resolver: ShareResolverHandle,
    pub telegram: TelegramRuntimeHandle,
    pub document_stage: TelegramDocumentStage,
}

pub async fn on_process_media_sources(
    handler: ProcessMediaSourcesHandler,
    payload: ProcessMediaSources,
) -> AppResult<()> {
    // Capture task snapshot at entry before share resolution & identification run.
    let processor = (handler.processor_factory)();
    let telegram_bot = handler
        .telegram
        .bot_for_origin(payload.telegram_bot_key.as_deref());
    let reply_to = payload.source_reply_to_message_id();
    let source_context = payload.source_context().cloned();
    let error_prefix = error_prefix(&payload.source);
    let staged_document_key = payload.staged_document_key.as_deref();
    info!(
        source_kind = payload.source.kind(),
        channel_post = payload.source_channel_post(),
        reply_to = ?reply_to,
        source_chat_id = ?payload.source_chat_id(),
        source_message_id = ?payload.source_message_id(),
        source_message_link = ?payload.source_message_link(),
        staged_document = staged_document_key.is_some(),
        "Processing media source observation"
    );

    let raw_files = match fetch_raw_files(
        handler.share_resolver.as_ref(),
        &handler.document_stage,
        telegram_bot.as_ref(),
        &payload.source,
        staged_document_key,
    )
    .await
    {
        Ok(files) => files,
        Err(err) if !err.is_retryable() => {
            warn!(error = %err, "skipping permanent error");
            cleanup_staged_document(&handler.document_stage, staged_document_key).await;
            send_import_error(
                handler.event_bus.as_ref(),
                source_context.as_ref(),
                reply_to,
                error_prefix,
                &err,
            )
            .await;
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    info!(
        source_kind = payload.source.kind(),
        raw_file_count = raw_files.len(),
        "Fetched raw files for media source observation"
    );

    let notice = match processor
        .process(observation_from_payload(&payload, raw_files))
        .await
    {
        Ok(notice) => notice,
        Err(err) => {
            if !err.is_retryable() {
                cleanup_staged_document(&handler.document_stage, staged_document_key).await;
            }
            return Err(err);
        }
    };
    cleanup_staged_document(&handler.document_stage, staged_document_key).await;
    deliver_observation_notice(
        handler.event_bus.as_ref(),
        source_context.as_ref(),
        reply_to,
        error_prefix,
        notice,
    )
    .await;
    Ok(())
}

pub async fn on_process_media_sources_exhausted(
    handler: ProcessMediaSourcesHandler,
    payload: ProcessMediaSources,
    error: AppError,
    attempts: u32,
) {
    let reply_to = payload.source_reply_to_message_id();
    let staged_document_key = payload.staged_document_key.as_deref();
    error!(
        source_kind = payload.source.kind(),
        attempts,
        reply_to = ?reply_to,
        staged_document = staged_document_key.is_some(),
        error = %error,
        "Media source processing exhausted retry limit; cleaning up staged document and notifying source"
    );
    cleanup_staged_document(&handler.document_stage, staged_document_key).await;
    let prefix = format!("{}（已达重试上限）", error_prefix(&payload.source));
    send_import_error(
        handler.event_bus.as_ref(),
        payload.source_context(),
        reply_to,
        &prefix,
        &error,
    )
    .await;
}

fn observation_from_payload(
    payload: &ProcessMediaSources,
    raw_files: Vec<RawFile>,
) -> MediaSourceObservation {
    MediaSourceObservation {
        import_source: import_source_of(&payload.source),
        description: payload.description.clone(),
        channel_post: payload.source_channel_post(),
        raw_files,
    }
}

fn import_source_of(source: &MediaSource) -> ImportSource {
    match source {
        MediaSource::ShareUrl(url) => source_for_share_url(url),
        MediaSource::Fslink(raw) => source_for_fslink(raw),
        MediaSource::TgDocument { file_name, .. } => source_for_telegram_document(file_name),
    }
}

fn error_prefix(source: &MediaSource) -> &'static str {
    match source {
        MediaSource::ShareUrl(_) => "分享处理失败",
        MediaSource::Fslink(_) => "秒传处理失败",
        MediaSource::TgDocument { .. } => "JSON/CAS 文件处理失败",
    }
}

async fn fetch_raw_files(
    resolver: &dyn bigbrother_application::ports::ShareResolver,
    stage: &TelegramDocumentStage,
    bot: Option<&teloxide::Bot>,
    source: &MediaSource,
    staged_document_key: Option<&str>,
) -> AppResult<Vec<RawFile>> {
    match source {
        MediaSource::ShareUrl(url) => resolve_share_url_raw_files(resolver, url).await,
        MediaSource::Fslink(fslink) => ShareFileParser::parse_fslink(fslink),
        MediaSource::TgDocument { file_id, file_name } => {
            fetch_tg_document(stage, bot, file_id, file_name, staged_document_key).await
        }
    }
}

async fn resolve_share_url_raw_files(
    resolver: &dyn bigbrother_application::ports::ShareResolver,
    raw_url: &str,
) -> AppResult<Vec<RawFile>> {
    resolver
        .raw_files_from_url(raw_url)
        .await?
        .ok_or_else(|| AppError::InvalidParameter(format!("unsupported share url: {raw_url}")))
}

async fn fetch_tg_document(
    stage: &TelegramDocumentStage,
    bot: Option<&teloxide::Bot>,
    file_id: &str,
    file_name: &str,
    staged_document_key: Option<&str>,
) -> AppResult<Vec<RawFile>> {
    let content = if let Some(key) = staged_document_key {
        match stage.read_bytes(key).await? {
            Some(bytes) => bytes,
            None => {
                warn!(
                    key,
                    file_name,
                    "Staged Telegram document missing on disk; falling back to originating bot"
                );
                let bot = bot.ok_or_else(|| {
                    AppError::InvalidParameter(format!(
                        "staged telegram document missing ({file_name}) and originating bot is unavailable"
                    ))
                })?;
                download_tg_document_bytes(bot, file_id, file_name).await?
            }
        }
    } else {
        let bot = bot.ok_or_else(|| {
            AppError::InvalidParameter(format!(
                "telegram bot is not configured or no longer available; cannot download document ({file_name})"
            ))
        })?;
        download_tg_document_bytes(bot, file_id, file_name).await?
    };

    ShareFileParser::parse_json_bytes(content)
}

async fn cleanup_staged_document(stage: &TelegramDocumentStage, staged_document_key: Option<&str>) {
    if let Some(key) = staged_document_key {
        stage.remove(key).await;
    }
}

async fn deliver_observation_notice(
    event_bus: &dyn EventPublisher,
    source_context: Option<&crate::file_index::SourceContext>,
    reply_to: Option<i32>,
    error_prefix: &str,
    notice: Option<ObservationNotice>,
) {
    match notice {
        Some(ObservationNotice::ImportResults(imported)) => {
            send_import_results(event_bus, source_context, reply_to, &imported).await;
        }
        Some(ObservationNotice::PermanentError { error }) => {
            send_import_error(event_bus, source_context, reply_to, error_prefix, &error).await;
        }
        None => {}
    }
}

#[cfg(test)]
#[path = "handler_tests.rs"]
mod tests;
