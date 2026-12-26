use std::{collections::HashSet, sync::LazyLock};

use serde::{Deserialize, Serialize};
use teloxide::types::{Chat, InlineKeyboardButtonKind, Message, MessageEntityKind};
use tracing::{error, info};
use url::Url;

use crate::reply::TelegramReply;
use bigbrother_application::import::ImportedMedia;
use bigbrother_application::ops::import_summary::{NO_NEW_MEDIA_MESSAGE, format_imported_media};
use bigbrother_application::ports::{
    Event, EventPublisher, Message as OutboundMessage, NotificationPriority, publish_event,
};
use bigbrother_domain::{
    error::AppError,
    share::{ShareFileParser, is_supported_share_url},
};

// --- MediaSource & ProcessMediaSources event ---

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaSource {
    ShareUrl(String),
    Fslink(String),
    TgDocument { file_id: String, file_name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramSourceContext {
    pub channel_post: bool,
    pub reply_to_message_id: Option<i32>,
    pub source_chat_id: i64,
    pub source_message_id: i32,
    pub source_message_link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceContext {
    #[serde(rename = "telegram")]
    Telegram(TelegramSourceContext),
}

impl SourceContext {
    pub fn channel_post(&self) -> bool {
        match self {
            Self::Telegram(ctx) => ctx.channel_post,
        }
    }

    pub fn reply_to_message_id(&self) -> Option<i32> {
        match self {
            Self::Telegram(ctx) => ctx.reply_to_message_id,
        }
    }

    pub fn source_chat_id(&self) -> i64 {
        match self {
            Self::Telegram(ctx) => ctx.source_chat_id,
        }
    }

    pub fn source_message_id(&self) -> i32 {
        match self {
            Self::Telegram(ctx) => ctx.source_message_id,
        }
    }

    pub fn source_message_link(&self) -> Option<&str> {
        match self {
            Self::Telegram(ctx) => ctx.source_message_link.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessMediaSources {
    pub source: MediaSource,
    pub description: Option<String>,
    #[serde(default)]
    pub source_context: Option<SourceContext>,
    #[serde(default)]
    pub channel_post: bool,
    #[serde(default)]
    pub reply_to_message_id: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telegram_bot_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_document_key: Option<String>,
}

impl Event for ProcessMediaSources {
    const NAME: &'static str = "ProcessMediaSources";
}

impl MediaSource {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ShareUrl(_) => "share_url",
            Self::Fslink(_) => "fslink",
            Self::TgDocument { .. } => "tg_document",
        }
    }
}

impl ProcessMediaSources {
    pub fn source_context(&self) -> Option<&SourceContext> {
        self.source_context.as_ref()
    }

    pub fn source_channel_post(&self) -> bool {
        self.source_context
            .as_ref()
            .map(SourceContext::channel_post)
            .unwrap_or(self.channel_post)
    }

    pub fn source_reply_to_message_id(&self) -> Option<i32> {
        self.source_context
            .as_ref()
            .and_then(SourceContext::reply_to_message_id)
            .or(self.reply_to_message_id)
    }

    pub fn source_chat_id(&self) -> Option<i64> {
        self.source_context
            .as_ref()
            .map(SourceContext::source_chat_id)
    }

    pub fn source_message_id(&self) -> Option<i32> {
        self.source_context
            .as_ref()
            .map(SourceContext::source_message_id)
    }

    pub fn source_message_link(&self) -> Option<&str> {
        self.source_context
            .as_ref()
            .and_then(SourceContext::source_message_link)
    }
}

// --- Source extraction ---

pub fn telegram_source_context_from_message(
    msg: &Message,
    channel_post: bool,
    reply_to_message_id: Option<i32>,
) -> SourceContext {
    let source_message_link = match build_source_message_link(&msg.chat, msg.id.0, channel_post) {
        Ok(link) => link,
        Err(err) => {
            error!(
                channel_post,
                source_chat_id = msg.chat.id.0,
                source_message_id = msg.id.0,
                error = %err,
                "Failed to build source message link"
            );
            None
        }
    };

    SourceContext::Telegram(TelegramSourceContext {
        channel_post,
        reply_to_message_id,
        source_chat_id: msg.chat.id.0,
        source_message_id: msg.id.0,
        source_message_link,
    })
}

pub fn extract_media_sources(msg: &Message) -> Vec<MediaSource> {
    let text = msg.text().or(msg.caption()).unwrap_or_default();
    let mut sources = Vec::new();

    // Share URLs
    let urls = extract_urls_from_msg(msg);
    let mut processed_urls = HashSet::new();
    for url in urls {
        if is_supported_share_url(&url) && processed_urls.insert(url.to_string()) {
            sources.push(MediaSource::ShareUrl(url.to_string()));
        }
    }

    // Fslines
    for line in text.lines() {
        if ShareFileParser::is_fslink(line) {
            sources.push(MediaSource::Fslink(line.to_owned()));
        }
    }

    // Documents (.json/.cas)
    if let Some(doc) = msg.document()
        && let Some(file_name) = &doc.file_name
        && (file_name.ends_with(".json") || file_name.ends_with(".cas"))
    {
        sources.push(MediaSource::TgDocument {
            file_id: doc.file.id.to_string(),
            file_name: file_name.clone(),
        });
    }

    sources
}

pub fn message_description(msg: &Message) -> Option<String> {
    msg.text()
        .or(msg.caption())
        .and_then(message_description_from_text)
}

fn message_description_from_text(text: &str) -> Option<String> {
    let description = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !ShareFileParser::is_fslink(line))
        .collect::<Vec<_>>()
        .join("\n");
    let description = description.trim();
    (!description.is_empty()).then_some(description.to_owned())
}

// --- URL extraction (moved from msg.rs) ---

static URL_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"https?://[^\s/$.?#].[^\s]*").expect("Failed to compile URL regex")
});

pub fn extract_urls_from_msg(msg: &Message) -> Vec<Url> {
    let mut urls = Vec::new();

    if let Some(text) = msg.text() {
        extract_urls_from_text(text, &mut urls);
    }
    if let Some(caption) = msg.caption() {
        extract_urls_from_text(caption, &mut urls);
    }

    if let Some(entities) = msg.caption_entities() {
        for entity in entities {
            if let MessageEntityKind::TextLink { url } = &entity.kind {
                urls.push(url.clone());
            }
        }
    }

    if let Some(reply_markup) = msg.reply_markup() {
        for buttons in &reply_markup.inline_keyboard {
            for button in buttons {
                if let InlineKeyboardButtonKind::Url(url) = &button.kind {
                    urls.push(url.clone());
                }
            }
        }
    }

    urls
}

fn extract_urls_from_text(text: &str, urls: &mut Vec<Url>) {
    if text.is_empty() {
        return;
    }

    for cap in URL_RE.captures_iter(text) {
        if let Some(matched_url) = cap.get(0)
            && let Ok(url) = Url::parse(matched_url.as_str())
        {
            urls.push(url);
        }
    }
}

// --- Notification helpers ---

#[derive(Debug, Clone, Copy, Default)]
struct NotificationMetadata<'a> {
    title: Option<&'a str>,
    priority: Option<NotificationPriority>,
    tags: &'a [&'a str],
}

fn imported_media_notification_metadata(media: &ImportedMedia) -> NotificationMetadata<'static> {
    match media {
        ImportedMedia::Movie {
            has_failed: false, ..
        } => NotificationMetadata {
            title: Some("电影入库完成"),
            priority: None,
            tags: &["import", "movie"],
        },
        ImportedMedia::Movie {
            has_failed: true, ..
        } => NotificationMetadata {
            title: Some("电影入库失败"),
            priority: Some(NotificationPriority::High),
            tags: &["import", "error"],
        },
        ImportedMedia::Tv {
            has_failed: false, ..
        } => NotificationMetadata {
            title: Some("剧集入库完成"),
            priority: None,
            tags: &["import", "tv"],
        },
        ImportedMedia::Tv {
            has_failed: true, ..
        } => NotificationMetadata {
            title: Some("剧集入库失败"),
            priority: Some(NotificationPriority::High),
            tags: &["import", "error"],
        },
        ImportedMedia::Skipped { .. } => NotificationMetadata {
            title: Some("部分文件未识别"),
            priority: None,
            tags: &["import", "skipped"],
        },
    }
}

pub async fn send_import_results(
    event_bus: &dyn EventPublisher,
    source_context: Option<&SourceContext>,
    reply_to: Option<i32>,
    imported: &[ImportedMedia],
) {
    let mut msg_sent = false;
    for media in imported {
        if let Some(summary) = format_imported_media(media) {
            publish_observation_feedback(
                event_bus,
                source_context,
                reply_to,
                "import_result",
                &summary,
                imported_media_notification_metadata(media),
            )
            .await;
            msg_sent = true;
        }
    }
    if !msg_sent {
        publish_observation_feedback(
            event_bus,
            source_context,
            reply_to,
            "no_new_media",
            NO_NEW_MEDIA_MESSAGE,
            NotificationMetadata {
                title: Some("无新媒体入库"),
                priority: Some(NotificationPriority::Low),
                tags: &["import"],
            },
        )
        .await;
    }
}

#[cfg(test)]
#[path = "file_index_notification_tests.rs"]
mod notification_tests;

pub async fn send_import_error(
    event_bus: &dyn EventPublisher,
    source_context: Option<&SourceContext>,
    reply_to: Option<i32>,
    prefix: &str,
    error: &AppError,
) {
    let suffix = match error {
        AppError::InvalidParameter(_) => format!("参数错误：{error}"),
        AppError::NotFound(_) => format!("未找到资源：{error}"),
        AppError::Unauthorized(_) => format!("未授权：{error}"),
        AppError::Database(_, _) => format!("数据库错误：{error}"),
        AppError::ExternalService(_, _) => format!("外部服务失败：{error}"),
        AppError::Network(_, _) => format!("网络错误：{error}"),
        AppError::Internal(_) => format!("系统错误：{error}"),
    };
    publish_observation_feedback(
        event_bus,
        source_context,
        reply_to,
        "import_error",
        format!("{prefix}: {suffix}"),
        NotificationMetadata {
            title: Some(prefix),
            priority: Some(NotificationPriority::High),
            tags: &["import", "error"],
        },
    )
    .await;
}

pub(crate) async fn send_observation_feedback(
    event_bus: &dyn EventPublisher,
    source_context: Option<&SourceContext>,
    reply_to: Option<i32>,
    feedback_kind: &'static str,
    text: impl Into<String>,
) {
    publish_observation_feedback(
        event_bus,
        source_context,
        reply_to,
        feedback_kind,
        text,
        NotificationMetadata::default(),
    )
    .await;
}

async fn publish_observation_feedback(
    event_bus: &dyn EventPublisher,
    source_context: Option<&SourceContext>,
    reply_to: Option<i32>,
    feedback_kind: &'static str,
    text: impl Into<String>,
    metadata: NotificationMetadata<'_>,
) {
    let source_message_link = source_context.and_then(SourceContext::source_message_link);
    let text = append_source_message_link_suffix(text, source_message_link);
    let has_source_message_link = source_message_link.is_some();
    let publish_res = if let Some(reply_to_id) = reply_to {
        info!(
            feedback_kind,
            reply_to = reply_to_id,
            channel_post = source_context.is_some_and(SourceContext::channel_post),
            source_chat_id = ?source_context.map(SourceContext::source_chat_id),
            source_message_id = ?source_context.map(SourceContext::source_message_id),
            "Publishing interactive reply"
        );
        let reply_chat_id = source_context
            .map(SourceContext::source_chat_id)
            .filter(|chat_id| *chat_id < 0);
        let reply = TelegramReply::new(text, reply_to_id).with_optional_chat_id(reply_chat_id);
        publish_event(event_bus, &reply).await
    } else {
        info!(
            feedback_kind,
            channel_post = source_context.is_some_and(SourceContext::channel_post),
            source_chat_id = ?source_context.map(SourceContext::source_chat_id),
            source_message_id = ?source_context.map(SourceContext::source_message_id),
            source_message_link = ?source_message_link,
            has_source_message_link,
            "Publishing outbound notification"
        );
        let payload = OutboundMessage::new(text)
            .with_optional_title(metadata.title)
            .with_optional_priority(metadata.priority)
            .with_tags(metadata.tags.iter().copied())
            .with_optional_click_url(source_message_link);
        publish_event(event_bus, &payload).await
    };
    if let Err(e) = publish_res {
        tracing::error!(
            feedback_kind,
            reply_to = ?reply_to,
            "Failed to publish observation feedback event: {e}"
        );
    }
}

#[cfg(test)]
pub(crate) fn format_source_notification_text(
    text: impl Into<String>,
    source_context: Option<&SourceContext>,
) -> String {
    let source_message_link = source_context.and_then(SourceContext::source_message_link);
    append_source_message_link_suffix(text, source_message_link)
}

fn append_source_message_link_suffix(
    text: impl Into<String>,
    source_message_link: Option<&str>,
) -> String {
    let text = text.into();
    let Some(source_message_link) = source_message_link else {
        return text;
    };

    format!("{text}\n\n源消息: {source_message_link}")
}

fn build_source_message_link(
    chat: &Chat,
    message_id: i32,
    channel_post: bool,
) -> Result<Option<String>, String> {
    if !channel_post {
        return Ok(None);
    }

    if let Some(username) = chat.username() {
        return Ok(Some(format!("https://t.me/{username}/{message_id}")));
    }

    let internal_channel_id = chat
        .id
        .0
        .checked_abs()
        .and_then(|value| value.checked_sub(1_000_000_000_000))
        .filter(|value| *value > 0)
        .ok_or_else(|| format!("invalid private channel chat id: {}", chat.id.0))?;

    Ok(Some(format!(
        "https://t.me/c/{internal_channel_id}/{message_id}"
    )))
}

#[cfg(test)]
#[path = "file_index_tests.rs"]
mod tests;
