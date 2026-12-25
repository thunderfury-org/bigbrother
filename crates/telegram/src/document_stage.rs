use std::{
    io,
    path::{Path, PathBuf},
    pin::Pin,
    sync::atomic::{AtomicU64, Ordering},
    task::{Context, Poll},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use teloxide::{net::Download, prelude::Requester};
use tokio::io::AsyncWrite;
use tracing::warn;

use bigbrother_domain::error::{AppError, AppResult};

// Intentionally mirrored in crates/infra/src/error_conversions.rs so bigbrother-telegram has zero dependency on bigbrother-infra.
pub fn map_teloxide_request_err(e: teloxide::RequestError) -> AppError {
    match e {
        teloxide::RequestError::Network(_) => AppError::Network(e.to_string(), true),
        teloxide::RequestError::RetryAfter(_) => AppError::ExternalService(e.to_string(), true),
        teloxide::RequestError::Api(_)
        | teloxide::RequestError::InvalidJson { .. }
        | teloxide::RequestError::Io(_)
        | teloxide::RequestError::MigrateToChatId(_) => {
            AppError::ExternalService(e.to_string(), false)
        }
    }
}

pub fn map_teloxide_download_err(e: teloxide::DownloadError) -> AppError {
    match e {
        teloxide::DownloadError::Network(_) => AppError::Network(e.to_string(), true),
        teloxide::DownloadError::Io(_) => AppError::Internal(e.to_string()),
    }
}

pub const MAX_TELEGRAM_DOCUMENT_BYTES: u64 = 10 * 1024 * 1024;
pub const DEFAULT_INGRESS_RETRY_DELAYS: &[Duration] =
    &[Duration::from_millis(100), Duration::from_millis(300)];

static NEXT_STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Local staging directory under `<data-dir>/cache/telegram_documents` for `.json`/`.cas` files.
///
/// Staging document bytes at Telegram ingress decouples durable `EventBus` retries from
/// in-memory `teloxide::Bot` tokens across both token hot-reloads and full restarts without
/// persisting rotated tokens outside `config.yaml`.
#[derive(Clone, Debug)]
pub struct TelegramDocumentStage {
    dir: PathBuf,
}

impl TelegramDocumentStage {
    pub fn new(cache_dir: impl AsRef<Path>) -> Self {
        Self {
            dir: cache_dir.as_ref().join("telegram_documents"),
        }
    }

    pub async fn write_bytes(&self, bytes: &[u8]) -> AppResult<String> {
        let size = bytes.len() as u64;
        if size > MAX_TELEGRAM_DOCUMENT_BYTES {
            return Err(AppError::InvalidParameter(format!(
                "Telegram document too large to stage: {size} bytes exceeds 10MB limit"
            )));
        }

        tokio::fs::create_dir_all(&self.dir).await?;
        let key = next_stage_key();
        let tmp_path = self.dir.join(format!("{key}.tmp"));
        let final_path = self.dir.join(&key);

        if let Err(err) = tokio::fs::write(&tmp_path, bytes).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err.into());
        }
        if let Err(err) = tokio::fs::rename(&tmp_path, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err.into());
        }

        Ok(key)
    }

    pub async fn read_bytes(&self, key: &str) -> AppResult<Option<Vec<u8>>> {
        validate_stage_key(key)?;
        let path = self.dir.join(key);
        match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let size = bytes.len() as u64;
                if size > MAX_TELEGRAM_DOCUMENT_BYTES {
                    return Err(AppError::InvalidParameter(format!(
                        "Staged Telegram document too large ({key}): {size} bytes exceeds 10MB limit"
                    )));
                }
                Ok(Some(bytes))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub async fn remove(&self, key: &str) {
        if let Err(err) = validate_stage_key(key) {
            warn!(key, error = %err, "Ignoring invalid staged Telegram document key during removal");
            return;
        }
        match tokio::fs::remove_file(self.dir.join(key)).await {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                warn!(key, error = %err, "Failed to remove staged Telegram document");
            }
        }
    }

    pub async fn cleanup_stale_temp_files(&self, max_age: Duration) -> AppResult<usize> {
        let mut entries = match tokio::fs::read_dir(&self.dir).await {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err.into()),
        };

        let mut removed = 0usize;
        while let Some(entry) = entries.next_entry().await? {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if !name.ends_with(".tmp") {
                continue;
            }
            let Ok(metadata) = entry.metadata().await else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let Ok(modified) = metadata.modified() else {
                continue;
            };
            let Ok(elapsed) = modified.elapsed() else {
                continue;
            };
            if elapsed >= max_age {
                match tokio::fs::remove_file(entry.path()).await {
                    Ok(()) => removed += 1,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => {
                        warn!(
                            path = %entry.path().display(),
                            error = %err,
                            "Failed to clean up stale Telegram stage temp file"
                        );
                    }
                }
            }
        }

        Ok(removed)
    }
}

pub async fn download_tg_document_bytes(
    bot: &teloxide::Bot,
    file_id: &str,
    file_name: &str,
) -> AppResult<Vec<u8>> {
    let file = bot
        .get_file(teloxide::types::FileId(file_id.to_owned()))
        .await
        .map_err(map_teloxide_request_err)?;
    let size = u64::from(file.meta.size);
    if size > MAX_TELEGRAM_DOCUMENT_BYTES {
        return Err(AppError::InvalidParameter(format!(
            "Telegram document too large ({file_name}): {size} bytes exceeds 10MB limit"
        )));
    }

    let initial_capacity = usize::try_from(size)
        .ok()
        .unwrap_or(0)
        .min(MAX_TELEGRAM_DOCUMENT_BYTES as usize);
    let mut writer = LimitedBuffer::new(initial_capacity, MAX_TELEGRAM_DOCUMENT_BYTES as usize);
    if let Err(err) = bot.download_file(&file.path, &mut writer).await {
        if writer.exceeded() {
            return Err(AppError::InvalidParameter(format!(
                "Telegram document too large ({file_name}): exceeds 10MB limit"
            )));
        }
        return Err(map_teloxide_download_err(err));
    }

    Ok(writer.into_inner())
}

pub async fn download_tg_document_bytes_with_retries(
    bot: &teloxide::Bot,
    file_id: &str,
    file_name: &str,
    retry_delays: &[Duration],
) -> AppResult<Vec<u8>> {
    let mut attempt = 0usize;
    loop {
        match download_tg_document_bytes(bot, file_id, file_name).await {
            Ok(bytes) => return Ok(bytes),
            Err(err) if err.is_retryable() && attempt < retry_delays.len() => {
                let delay = retry_delays[attempt];
                attempt += 1;
                warn!(
                    file_name,
                    file_id,
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    error = %err,
                    "Retrying transient Telegram document download at ingress"
                );
                tokio::time::sleep(delay).await;
            }
            Err(err) => return Err(err),
        }
    }
}

pub fn validate_stage_key(key: &str) -> AppResult<()> {
    if key.is_empty()
        || key.starts_with('.')
        || key.contains("..")
        || key.contains('/')
        || key.contains('\\')
        || !key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(AppError::InvalidParameter(format!(
            "invalid staged Telegram document key: {key}"
        )));
    }
    Ok(())
}

fn next_stage_key() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let seq = NEXT_STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("tgdoc-{nanos}-{pid}-{seq}.bin")
}

struct LimitedBuffer {
    buf: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl LimitedBuffer {
    fn new(capacity: usize, limit: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
            limit,
            exceeded: false,
        }
    }

    fn exceeded(&self) -> bool {
        self.exceeded
    }

    fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

impl AsyncWrite for LimitedBuffer {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.buf.len().saturating_add(buf.len()) > self.limit {
            self.exceeded = true;
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "telegram document exceeds size limit",
            )));
        }
        self.buf.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
#[path = "document_stage_tests.rs"]
mod tests;
