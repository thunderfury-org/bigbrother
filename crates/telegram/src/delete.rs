use teloxide::{
    prelude::*,
    types::{
        CallbackQuery, InlineKeyboardButton, InlineKeyboardMarkup, MaybeInaccessibleMessage,
        Message, ReplyParameters,
    },
};
use tracing::{error, info};

use bigbrother_application::library::delete_media::{DeleteMediaTarget, MediaDeleteCandidate};
use bigbrother_domain::{error::AppError, media::MediaType};

use super::BotRuntime;

const CALLBACK_PREFIX: &str = "del:";
const SELECT_PREFIX: &str = "del:sel:";
const CONFIRM_PREFIX: &str = "del:yes:";
const CANCEL_DATA: &str = "del:cancel";
const MAX_BUTTON_LABEL_CHARS: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DeleteCallbackAction {
    Select(i64),
    Confirm(i64),
    Cancel,
}

pub(super) fn parse_delete_command(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if !trimmed.starts_with('/') {
        return None;
    }

    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let command = parts.next()?;
    let base_command = command.split('@').next().unwrap_or("");
    if base_command != "/delete" {
        return None;
    }

    Some(parts.next().map(str::trim).unwrap_or(""))
}

pub(super) fn parse_delete_callback_data(data: &str) -> Option<DeleteCallbackAction> {
    if data == CANCEL_DATA {
        return Some(DeleteCallbackAction::Cancel);
    }
    if let Some(raw_id) = data.strip_prefix(SELECT_PREFIX) {
        return raw_id
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .map(DeleteCallbackAction::Select);
    }
    if let Some(raw_id) = data.strip_prefix(CONFIRM_PREFIX) {
        return raw_id
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .map(DeleteCallbackAction::Confirm);
    }
    None
}

pub(super) async fn handle_delete_command(
    bot: &teloxide::Bot,
    runtime: &BotRuntime,
    msg: &Message,
    keyword: &str,
) -> ResponseResult<()> {
    let reply_params = ReplyParameters::new(msg.id);

    if keyword.is_empty() {
        if let Err(err) = bot
            .send_message(msg.chat.id, "用法: /delete <关键词>")
            .reply_parameters(reply_params)
            .await
        {
            error!("Failed to send /delete usage hint: {err}");
        }
        return Ok(());
    }

    // Snapshot service synchronously before any `.await` boundary.
    let Some(svc) = runtime.snapshot_delete_media_service() else {
        if let Err(err) = bot
            .send_message(msg.chat.id, "删除媒体服务当前不可用")
            .reply_parameters(reply_params)
            .await
        {
            error!("Failed to send delete service unavailable reply: {err}");
        }
        return Ok(());
    };

    match svc.search_candidates(keyword).await {
        Ok(candidates) if candidates.is_empty() => {
            if let Err(err) = bot
                .send_message(msg.chat.id, format!("未找到匹配 \"{keyword}\" 的媒体目录"))
                .reply_parameters(reply_params)
                .await
            {
                error!("Failed to send empty /delete search result: {err}");
            }
        }
        Ok(candidates) => {
            let prompt = format!(
                "找到 {} 个匹配 \"{keyword}\" 的媒体，请选择要删除的项目：",
                candidates.len()
            );
            let keyboard = build_candidates_keyboard(&candidates);
            if let Err(err) = bot
                .send_message(msg.chat.id, prompt)
                .reply_parameters(reply_params)
                .reply_markup(keyboard)
                .await
            {
                error!("Failed to send /delete candidate keyboard: {err}");
            }
        }
        Err(err) => {
            if let Err(send_err) = bot
                .send_message(msg.chat.id, format!("搜索失败: {err}"))
                .reply_parameters(reply_params)
                .await
            {
                error!("Failed to send /delete search error reply: {send_err}");
            }
        }
    }

    Ok(())
}

pub(super) async fn handle_delete_callback_query(
    bot: teloxide::Bot,
    runtime: BotRuntime,
    query: CallbackQuery,
) -> ResponseResult<()> {
    let Some(data) = query.data.as_deref() else {
        return Ok(());
    };
    if !data.starts_with(CALLBACK_PREFIX) {
        return Ok(());
    }

    let authorized_user_id = runtime.user_id();
    if query.from.id != authorized_user_id {
        info!(
            user_id = %query.from.id,
            "Ignoring /delete callback query from unauthorized user"
        );
        let _ = bot
            .answer_callback_query(query.id)
            .text("未授权操作")
            .show_alert(true)
            .await;
        return Ok(());
    }

    // Snapshot service synchronously before any `.await` boundary.
    let delete_service = runtime.snapshot_delete_media_service();
    let action = parse_delete_callback_data(data);
    let target_message = callback_message_target(&query);

    let _ = bot.answer_callback_query(query.id.clone()).await;

    let Some((chat_id, message_id)) = target_message else {
        return Ok(());
    };

    let Some(action) = action else {
        let _ = bot
            .edit_message_text(chat_id, message_id, "无效的删除操作参数")
            .await;
        return Ok(());
    };

    match action {
        DeleteCallbackAction::Cancel => {
            if let Err(err) = bot
                .edit_message_text(chat_id, message_id, "已取消删除")
                .await
            {
                error!("Failed to edit canceled delete message: {err}");
            }
        }
        DeleteCallbackAction::Select(media_item_id) => {
            let Some(svc) = delete_service else {
                let _ = bot
                    .edit_message_text(chat_id, message_id, "删除媒体服务当前不可用")
                    .await;
                return Ok(());
            };
            match svc.get_candidate_by_id(media_item_id).await {
                Ok(Some(candidate)) => {
                    let confirm_text = format_confirm_message(&candidate);
                    let keyboard = InlineKeyboardMarkup::new(vec![vec![
                        InlineKeyboardButton::callback(
                            "确认删除",
                            format!("{CONFIRM_PREFIX}{media_item_id}"),
                        ),
                        InlineKeyboardButton::callback("取消", CANCEL_DATA),
                    ]]);
                    if let Err(err) = bot
                        .edit_message_text(chat_id, message_id, confirm_text)
                        .reply_markup(keyboard)
                        .await
                    {
                        error!("Failed to edit /delete confirmation prompt: {err}");
                    }
                }
                Ok(None) => {
                    let _ = bot
                        .edit_message_text(chat_id, message_id, "该媒体记录已不存在或已被删除")
                        .await;
                }
                Err(err) => {
                    let _ = bot
                        .edit_message_text(chat_id, message_id, format!("查询媒体详情失败: {err}"))
                        .await;
                }
            }
        }
        DeleteCallbackAction::Confirm(media_item_id) => {
            let Some(svc) = delete_service else {
                let _ = bot
                    .edit_message_text(chat_id, message_id, "删除媒体服务当前不可用")
                    .await;
                return Ok(());
            };
            let label = match svc.get_candidate_by_id(media_item_id).await {
                Ok(Some(candidate)) => format_candidate_summary(&candidate),
                _ => format!("媒体条目 #{media_item_id}"),
            };

            let result = svc
                .delete_media_items(&[DeleteMediaTarget::MediaItemId {
                    media_item_id,
                    expected_relative_path: None,
                }])
                .await;

            let outcome_text = match result {
                Ok(()) => format!(
                    "已删除媒体: {label}\n远程文件已移入回收站，本地索引与数据库记录已清理。"
                ),
                Err(AppError::NotFound(_)) => "该媒体记录已不存在或已被删除".to_owned(),
                Err(err) => format!("删除失败: {err}"),
            };
            if let Err(err) = bot
                .edit_message_text(chat_id, message_id, outcome_text)
                .await
            {
                error!("Failed to edit /delete outcome message: {err}");
            }
        }
    }

    Ok(())
}

fn callback_message_target(query: &CallbackQuery) -> Option<(ChatId, teloxide::types::MessageId)> {
    match query.message.as_ref()? {
        MaybeInaccessibleMessage::Regular(msg) => Some((msg.chat.id, msg.id)),
        MaybeInaccessibleMessage::Inaccessible(msg) => Some((msg.chat.id, msg.message_id)),
    }
}

fn build_candidates_keyboard(candidates: &[MediaDeleteCandidate]) -> InlineKeyboardMarkup {
    let mut rows: Vec<Vec<InlineKeyboardButton>> = candidates
        .iter()
        .map(|candidate| {
            vec![InlineKeyboardButton::callback(
                format_candidate_button_label(candidate),
                format!("{SELECT_PREFIX}{}", candidate.media_item_id),
            )]
        })
        .collect();
    rows.push(vec![InlineKeyboardButton::callback("取消", CANCEL_DATA)]);
    InlineKeyboardMarkup::new(rows)
}

fn format_candidate_button_label(candidate: &MediaDeleteCandidate) -> String {
    let kind = match candidate.media_type {
        MediaType::Movie => "电影",
        MediaType::Tv => "剧集",
    };
    let year_part = candidate
        .year
        .as_deref()
        .filter(|y| !y.is_empty())
        .map(|y| format!(" ({y})"))
        .unwrap_or_default();
    let drives_part = format_drive_names(candidate);
    let raw = format!("{kind} | {}{year_part} [{drives_part}]", candidate.title);
    truncate_chars(&raw, MAX_BUTTON_LABEL_CHARS)
}

fn format_candidate_summary(candidate: &MediaDeleteCandidate) -> String {
    let year_part = candidate
        .year
        .as_deref()
        .filter(|y| !y.is_empty())
        .map(|y| format!(" ({y})"))
        .unwrap_or_default();
    let drives_part = format_drive_names(candidate);
    format!("{}{year_part} [{drives_part}]", candidate.title)
}

fn format_confirm_message(candidate: &MediaDeleteCandidate) -> String {
    let kind = match candidate.media_type {
        MediaType::Movie => "电影",
        MediaType::Tv => "电视剧",
    };
    let year_part = candidate
        .year
        .as_deref()
        .filter(|y| !y.is_empty())
        .map(|y| format!(" ({y})"))
        .unwrap_or_default();
    let drives_line = if candidate.drives.is_empty() {
        "无".to_owned()
    } else {
        candidate
            .drives
            .iter()
            .map(|d| match d.provider {
                Some(provider) => format!("{} ({})", d.drive_name, drive_provider_label(provider)),
                None => d.drive_name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };

    format!(
        "确认删除以下媒体及关联的网盘文件和本地索引？\n\n名称: {}{year_part}\n类型: {kind}\n路径: {}\n网盘: {drives_line}\n关联文件: {} 个",
        candidate.title, candidate.relative_path, candidate.library_file_count
    )
}

fn drive_provider_label(provider: bigbrother_domain::drive::DriveProviderKind) -> &'static str {
    match provider {
        bigbrother_domain::drive::DriveProviderKind::Pan123 => "123 云盘",
        bigbrother_domain::drive::DriveProviderKind::Pan115 => "115 网盘",
        bigbrother_domain::drive::DriveProviderKind::Quark => "夸克网盘",
    }
}

fn format_drive_names(candidate: &MediaDeleteCandidate) -> String {
    if candidate.drives.is_empty() {
        "未关联网盘".to_owned()
    } else {
        candidate
            .drives
            .iter()
            .map(|d| d.drive_name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

#[cfg(test)]
#[path = "delete_tests.rs"]
mod tests;
