use tracing::{info, warn};

use crate::{
    application::media_source_observation::{MediaSourceObservation, ObservationNotice},
    application::ports::MessageSender,
    domain::import_record::ImportSource,
    domain::share::RawFile,
    error::{AppError, AppResult},
    infrastructure::share::file_parser::ShareFileParser,
    interface::import::{source_for_fslink, source_for_share_url, source_for_telegram_document},
    interface::runtime::{NotifyService, ObservationProcessor, ShareResolverRuntimeService},
    interface::telegram::{
        TelegramRuntimeHandle,
        file_index::{MediaSource, ProcessMediaSources, send_import_error, send_import_results},
    },
};

const MAX_TELEGRAM_DOCUMENT_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct ProcessMediaSourcesHandler {
    pub processor_factory: std::sync::Arc<dyn Fn() -> ObservationProcessor + Send + Sync>,
    pub notify_service: NotifyService,
    pub share_resolver: ShareResolverRuntimeService,
    pub(crate) telegram: TelegramRuntimeHandle,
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
    info!(
        source_kind = payload.source.kind(),
        channel_post = payload.source_channel_post(),
        reply_to = ?reply_to,
        source_chat_id = ?payload.source_chat_id(),
        source_message_id = ?payload.source_message_id(),
        source_message_link = ?payload.source_message_link(),
        "Processing media source observation"
    );

    let raw_files = match fetch_raw_files(
        &handler.share_resolver,
        telegram_bot.as_ref(),
        &payload.source,
    )
    .await
    {
        Ok(files) => files,
        Err(err) if !err.is_retryable() => {
            warn!(error = %err, "skipping permanent error");
            send_import_error(
                &handler.notify_service,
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

    let notice = processor
        .process(observation_from_payload(&payload, raw_files))
        .await?;
    deliver_observation_notice(
        &handler.notify_service,
        source_context.as_ref(),
        reply_to,
        error_prefix,
        notice,
    )
    .await;
    Ok(())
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
    resolver: &dyn crate::application::ports::ShareResolver,
    bot: Option<&teloxide::Bot>,
    source: &MediaSource,
) -> AppResult<Vec<RawFile>> {
    match source {
        MediaSource::ShareUrl(url) => resolve_share_url_raw_files(resolver, url).await,
        MediaSource::Fslink(fslink) => ShareFileParser::parse_fslink(fslink),
        MediaSource::TgDocument { file_id, file_name } => {
            fetch_tg_document(bot, file_id, file_name).await
        }
    }
}

async fn resolve_share_url_raw_files(
    resolver: &dyn crate::application::ports::ShareResolver,
    raw_url: &str,
) -> AppResult<Vec<RawFile>> {
    resolver
        .raw_files_from_url(raw_url)
        .await?
        .ok_or_else(|| AppError::InvalidParameter(format!("unsupported share url: {raw_url}")))
}

async fn fetch_tg_document(
    bot: Option<&teloxide::Bot>,
    file_id: &str,
    file_name: &str,
) -> AppResult<Vec<RawFile>> {
    use teloxide::net::Download;
    use teloxide::prelude::Requester;

    let bot = bot.ok_or_else(|| {
        AppError::InvalidParameter(format!(
            "telegram bot is not configured or no longer available; cannot download document ({file_name})"
        ))
    })?;

    let file = bot
        .get_file(teloxide::types::FileId(file_id.to_string()))
        .await?;
    let size = u64::from(file.meta.size);
    if size > MAX_TELEGRAM_DOCUMENT_BYTES {
        return Err(AppError::InvalidParameter(format!(
            "Telegram document too large ({file_name}): {size} bytes exceeds 10MB limit"
        )));
    }

    let mut content = Vec::with_capacity(file.meta.size.try_into().unwrap_or_default());
    bot.download_file(&file.path, &mut content).await?;
    ShareFileParser::parse_json_bytes(content)
}

async fn deliver_observation_notice(
    notify_service: &impl MessageSender,
    source_context: Option<&crate::interface::telegram::file_index::SourceContext>,
    reply_to: Option<i32>,
    error_prefix: &str,
    notice: Option<ObservationNotice>,
) {
    match notice {
        Some(ObservationNotice::ImportResults(imported)) => {
            send_import_results(notify_service, source_context, reply_to, &imported).await;
        }
        Some(ObservationNotice::PermanentError { error }) => {
            send_import_error(
                notify_service,
                source_context,
                reply_to,
                error_prefix,
                &error,
            )
            .await;
        }
        None => {}
    }
}

#[cfg(test)]
#[path = "handler_tests.rs"]
mod tests;
