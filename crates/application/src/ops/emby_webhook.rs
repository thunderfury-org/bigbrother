use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use serde::{Deserialize, Deserializer};
use tokio::{
    sync::{Mutex as AsyncMutex, mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};
use tracing::{debug, error, info, warn};

use crate::{
    ops::import_summary::format_episodes,
    ports::{EventPublisherHandle, Message, publish_event},
};
use bigbrother_domain::error::{AppError, AppResult};

pub const DEFAULT_EPISODE_DEBOUNCE: Duration = Duration::from_secs(5);
pub const DEFAULT_EPISODE_MAX_WAIT: Duration = Duration::from_secs(30);
pub const DEFAULT_MOVIE_DEDUP_TTL: Duration = Duration::from_secs(60);

const MAX_OVERVIEW_CHARS: usize = 120;
const MAX_MULTI_EPISODE_SPAN: u32 = 100;

const MOVIE_TITLE: &str = "Emby 电影入库";
const EPISODE_TITLE: &str = "Emby 剧集入库";
const MOVIE_TAGS: [&str; 2] = ["emby", "movie"];
const EPISODE_TAGS: [&str; 2] = ["emby", "tv"];

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EmbyWebhookPayload {
    #[serde(rename = "Event")]
    pub event: String,
    #[serde(default, rename = "Server")]
    pub server: Option<EmbyWebhookServer>,
    #[serde(default, rename = "Item")]
    pub item: Option<EmbyWebhookItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EmbyWebhookServer {
    #[serde(default, rename = "Id", deserialize_with = "deserialize_optional_id")]
    pub id: Option<String>,
    #[serde(default, rename = "Name")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EmbyWebhookItem {
    #[serde(default, rename = "Id", deserialize_with = "deserialize_optional_id")]
    pub id: Option<String>,
    #[serde(default, rename = "Name")]
    pub name: Option<String>,
    #[serde(default, rename = "Type")]
    pub item_type: Option<String>,
    #[serde(default, rename = "ProductionYear")]
    pub production_year: Option<i32>,
    #[serde(default, rename = "CommunityRating")]
    pub community_rating: Option<f64>,
    #[serde(default, rename = "Genres")]
    pub genres: Option<Vec<String>>,
    #[serde(default, rename = "Overview")]
    pub overview: Option<String>,
    #[serde(default, rename = "SeriesName")]
    pub series_name: Option<String>,
    #[serde(
        default,
        rename = "SeriesId",
        deserialize_with = "deserialize_optional_id"
    )]
    pub series_id: Option<String>,
    #[serde(default, rename = "ParentIndexNumber")]
    pub parent_index_number: Option<i32>,
    #[serde(default, rename = "IndexNumber")]
    pub index_number: Option<i32>,
    #[serde(default, rename = "IndexNumberEnd")]
    pub index_number_end: Option<i32>,
}

fn deserialize_optional_id<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(None);
    };
    let raw = match value {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Null => return Ok(None),
        other => {
            return Err(serde::de::Error::custom(format!(
                "expected string, number, or null for id, got {other}"
            )));
        }
    };
    Ok(trimmed_non_empty(Some(raw.as_str())).map(str::to_owned))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbyWebhookOutcome {
    Published,
    Deduplicated,
    QueuedForAggregation,
    Ignored,
}

impl EmbyWebhookOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Deduplicated => "deduplicated",
            Self::QueuedForAggregation => "queued",
            Self::Ignored => "ignored",
        }
    }
}

pub fn parse_emby_webhook_payload(bytes: &[u8]) -> AppResult<EmbyWebhookPayload> {
    let payload: EmbyWebhookPayload = serde_json::from_slice(bytes)
        .map_err(|err| AppError::InvalidParameter(format!("invalid Emby webhook JSON: {err}")))?;
    if payload.event.trim().is_empty() {
        return Err(AppError::InvalidParameter(
            "Emby webhook payload Event cannot be empty".to_owned(),
        ));
    }
    Ok(payload)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SeasonBatchKey {
    server_id: String,
    series_key: String,
    season_number: u32,
}

struct EpisodeBatch {
    series_name: String,
    episodes: BTreeSet<u32>,
    single_episode_name: Option<String>,
    single_overview: Option<String>,
    first_seen: Instant,
    last_seen: Instant,
}

impl EpisodeBatch {
    fn deadline(&self, debounce: Duration, max_wait: Duration) -> Instant {
        (self.last_seen + debounce).min(self.first_seen + max_wait)
    }
}

enum AggregatorCommand {
    Ingest {
        key: SeasonBatchKey,
        series_name: String,
        episodes: Vec<u32>,
        episode_name: Option<String>,
        overview: Option<String>,
        ack: oneshot::Sender<()>,
    },
    FlushAndShutdown {
        ack: oneshot::Sender<usize>,
    },
}

#[derive(Clone)]
pub struct EmbyWebhookService {
    publisher: EventPublisherHandle,
    movie_dedup: Arc<StdMutex<HashMap<(String, String), Instant>>>,
    movie_dedup_ttl: Duration,
    tx: mpsc::UnboundedSender<AggregatorCommand>,
    task: Arc<AsyncMutex<Option<JoinHandle<()>>>>,
}

impl EmbyWebhookService {
    pub fn new(publisher: EventPublisherHandle) -> Self {
        Self::with_timings(
            publisher,
            DEFAULT_EPISODE_DEBOUNCE,
            DEFAULT_EPISODE_MAX_WAIT,
            DEFAULT_MOVIE_DEDUP_TTL,
        )
    }

    pub fn with_timings(
        publisher: EventPublisherHandle,
        debounce: Duration,
        max_wait: Duration,
        movie_dedup_ttl: Duration,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let worker_publisher = publisher.clone();
        let handle = tokio::spawn(run_aggregator(worker_publisher, rx, debounce, max_wait));
        Self {
            publisher,
            movie_dedup: Arc::new(StdMutex::new(HashMap::new())),
            movie_dedup_ttl,
            tx,
            task: Arc::new(AsyncMutex::new(Some(handle))),
        }
    }

    pub async fn handle_payload(
        &self,
        payload: EmbyWebhookPayload,
    ) -> AppResult<EmbyWebhookOutcome> {
        let event_name = payload.event.trim();
        if event_name != "library.new" {
            debug!(
                event = event_name,
                "Ignoring unsupported Emby webhook event"
            );
            return Ok(EmbyWebhookOutcome::Ignored);
        }

        let Some(item) = payload.item.as_ref() else {
            debug!(
                event = event_name,
                "Ignoring Emby library.new webhook without Item"
            );
            return Ok(EmbyWebhookOutcome::Ignored);
        };

        let server_id = payload
            .server
            .as_ref()
            .and_then(|s| trimmed_non_empty(s.id.as_deref()))
            .unwrap_or("")
            .to_owned();

        match item.item_type.as_deref().map(str::trim) {
            Some("Movie") => self.handle_movie(&server_id, item).await,
            Some("Episode") => self.handle_episode(&server_id, item).await,
            other => {
                debug!(
                    event = event_name,
                    item_type = other.unwrap_or(""),
                    "Ignoring unsupported Emby webhook item type"
                );
                Ok(EmbyWebhookOutcome::Ignored)
            }
        }
    }

    pub async fn shutdown_and_flush(&self) -> usize {
        let (ack_tx, ack_rx) = oneshot::channel();
        let flushed = if self
            .tx
            .send(AggregatorCommand::FlushAndShutdown { ack: ack_tx })
            .is_ok()
        {
            ack_rx.await.unwrap_or(0)
        } else {
            0
        };

        let handle = self.task.lock().await.take();
        if let Some(handle) = handle {
            let _ = handle.await;
        }
        flushed
    }

    async fn handle_movie(
        &self,
        server_id: &str,
        item: &EmbyWebhookItem,
    ) -> AppResult<EmbyWebhookOutcome> {
        let dedup_key = trimmed_non_empty(item.id.as_deref())
            .map(|item_id| (server_id.to_owned(), item_id.to_owned()));
        let seen_now = Instant::now();

        if let Some(key) = dedup_key.as_ref() {
            let mut cache = self
                .movie_dedup
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache.retain(|_, seen_at| {
                seen_now.saturating_duration_since(*seen_at) < self.movie_dedup_ttl
            });
            if cache.contains_key(key) {
                info!(
                    server_id = key.0.as_str(),
                    item_id = key.1.as_str(),
                    "Deduplicated duplicate Emby movie webhook"
                );
                return Ok(EmbyWebhookOutcome::Deduplicated);
            }
            cache.insert(key.clone(), seen_now);
        }

        let msg = format_movie_message(item);
        if let Err(err) = publish_event(self.publisher.as_ref(), &msg).await {
            if let Some(key) = dedup_key.as_ref() {
                let mut cache = self
                    .movie_dedup
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if cache.get(key) == Some(&seen_now) {
                    cache.remove(key);
                }
            }
            return Err(err);
        }

        Ok(EmbyWebhookOutcome::Published)
    }

    async fn handle_episode(
        &self,
        server_id: &str,
        item: &EmbyWebhookItem,
    ) -> AppResult<EmbyWebhookOutcome> {
        let series_name = trimmed_non_empty(item.series_name.as_deref());
        let series_id = trimmed_non_empty(item.series_id.as_deref());
        let season_number = item.parent_index_number.and_then(|v| u32::try_from(v).ok());
        let episodes = expand_episode_numbers(item.index_number, item.index_number_end);
        let episode_name = trimmed_non_empty(item.name.as_deref()).map(str::to_owned);
        let overview = format_overview(item.overview.as_deref());

        let (Some(series_name), Some(season_number)) = (series_name, season_number) else {
            let msg = format_incomplete_episode_message(
                series_name,
                season_number,
                &episodes,
                episode_name.as_deref(),
                overview.as_deref(),
            );
            publish_event(self.publisher.as_ref(), &msg).await?;
            return Ok(EmbyWebhookOutcome::Published);
        };

        if episodes.is_empty() {
            let msg = format_incomplete_episode_message(
                Some(series_name),
                Some(season_number),
                &episodes,
                episode_name.as_deref(),
                overview.as_deref(),
            );
            publish_event(self.publisher.as_ref(), &msg).await?;
            return Ok(EmbyWebhookOutcome::Published);
        }

        let series_key = match series_id {
            Some(id) => format!("id:{id}"),
            None => format!("name:{series_name}"),
        };
        let key = SeasonBatchKey {
            server_id: server_id.to_owned(),
            series_key,
            season_number,
        };
        let (ack_tx, ack_rx) = oneshot::channel();
        let send_res = self.tx.send(AggregatorCommand::Ingest {
            key: key.clone(),
            series_name: series_name.to_owned(),
            episodes: episodes.clone(),
            episode_name: episode_name.clone(),
            overview: overview.clone(),
            ack: ack_tx,
        });
        if send_res.is_err() || ack_rx.await.is_err() {
            warn!(
                series_name,
                season_number, "Emby webhook aggregator is closed; publishing episode immediately"
            );
            let msg = format_episode_batch_message(
                series_name,
                season_number,
                &episodes.into_iter().collect(),
                episode_name.as_deref(),
                overview.as_deref(),
            );
            publish_event(self.publisher.as_ref(), &msg).await?;
            return Ok(EmbyWebhookOutcome::Published);
        }

        Ok(EmbyWebhookOutcome::QueuedForAggregation)
    }
}

async fn run_aggregator(
    publisher: EventPublisherHandle,
    mut rx: mpsc::UnboundedReceiver<AggregatorCommand>,
    debounce: Duration,
    max_wait: Duration,
) {
    let mut batches: HashMap<SeasonBatchKey, EpisodeBatch> = HashMap::new();

    loop {
        let next_deadline = batches
            .values()
            .map(|batch| batch.deadline(debounce, max_wait))
            .min();

        match next_deadline {
            Some(deadline) => {
                tokio::select! {
                    cmd = rx.recv() => match cmd {
                        Some(AggregatorCommand::Ingest {
                            key,
                            series_name,
                            episodes,
                            episode_name,
                            overview,
                            ack,
                        }) => {
                            ingest_episode(
                                &mut batches,
                                key,
                                series_name,
                                episodes,
                                episode_name,
                                overview,
                                Instant::now(),
                            );
                            let _ = ack.send(());
                        }
                        Some(AggregatorCommand::FlushAndShutdown { ack }) => {
                            let flushed = flush_all_batches(&publisher, &mut batches).await;
                            let _ = ack.send(flushed);
                            break;
                        }
                        None => {
                            let _ = flush_all_batches(&publisher, &mut batches).await;
                            break;
                        }
                    },
                    _ = tokio::time::sleep_until(deadline) => {
                        flush_expired_batches(&publisher, &mut batches, debounce, max_wait, Instant::now()).await;
                    }
                }
            }
            None => match rx.recv().await {
                Some(AggregatorCommand::Ingest {
                    key,
                    series_name,
                    episodes,
                    episode_name,
                    overview,
                    ack,
                }) => {
                    ingest_episode(
                        &mut batches,
                        key,
                        series_name,
                        episodes,
                        episode_name,
                        overview,
                        Instant::now(),
                    );
                    let _ = ack.send(());
                }
                Some(AggregatorCommand::FlushAndShutdown { ack }) => {
                    let flushed = flush_all_batches(&publisher, &mut batches).await;
                    let _ = ack.send(flushed);
                    break;
                }
                None => break,
            },
        }
    }
}

fn ingest_episode(
    batches: &mut HashMap<SeasonBatchKey, EpisodeBatch>,
    key: SeasonBatchKey,
    series_name: String,
    episodes: Vec<u32>,
    episode_name: Option<String>,
    overview: Option<String>,
    now: Instant,
) {
    let entry = batches.entry(key).or_insert_with(|| EpisodeBatch {
        series_name: series_name.clone(),
        episodes: BTreeSet::new(),
        single_episode_name: None,
        single_overview: None,
        first_seen: now,
        last_seen: now,
    });
    entry.last_seen = now;
    if entry.series_name.is_empty() {
        entry.series_name = series_name;
    }
    entry.episodes.extend(episodes);
    if entry.episodes.len() == 1 {
        if entry.single_episode_name.is_none() {
            entry.single_episode_name = episode_name;
        }
        if entry.single_overview.is_none() {
            entry.single_overview = overview;
        }
    } else {
        entry.single_episode_name = None;
        entry.single_overview = None;
    }
}

async fn flush_expired_batches(
    publisher: &EventPublisherHandle,
    batches: &mut HashMap<SeasonBatchKey, EpisodeBatch>,
    debounce: Duration,
    max_wait: Duration,
    now: Instant,
) {
    let expired_keys: Vec<SeasonBatchKey> = batches
        .iter()
        .filter(|(_, batch)| batch.deadline(debounce, max_wait) <= now)
        .map(|(key, _)| key.clone())
        .collect();
    if expired_keys.is_empty() {
        return;
    }

    let mut ready: Vec<(SeasonBatchKey, EpisodeBatch)> = expired_keys
        .into_iter()
        .filter_map(|key| batches.remove_entry(&key))
        .collect();
    publish_sorted_batches(publisher, &mut ready).await;
}

async fn flush_all_batches(
    publisher: &EventPublisherHandle,
    batches: &mut HashMap<SeasonBatchKey, EpisodeBatch>,
) -> usize {
    if batches.is_empty() {
        return 0;
    }
    let mut ready: Vec<(SeasonBatchKey, EpisodeBatch)> = batches.drain().collect();
    publish_sorted_batches(publisher, &mut ready).await
}

async fn publish_sorted_batches(
    publisher: &EventPublisherHandle,
    ready: &mut Vec<(SeasonBatchKey, EpisodeBatch)>,
) -> usize {
    ready.sort_by(|(ka, ba), (kb, bb)| ba.first_seen.cmp(&bb.first_seen).then_with(|| ka.cmp(kb)));

    let mut published = 0usize;
    for (key, batch) in ready.drain(..) {
        let msg = format_episode_batch_message(
            &batch.series_name,
            key.season_number,
            &batch.episodes,
            batch.single_episode_name.as_deref(),
            batch.single_overview.as_deref(),
        );
        match publish_event(publisher.as_ref(), &msg).await {
            Ok(()) => {
                published += 1;
            }
            Err(err) => {
                error!(
                    server_id = key.server_id.as_str(),
                    series_name = batch.series_name.as_str(),
                    season = key.season_number,
                    error = %err,
                    "Failed to publish aggregated Emby episode webhook notification"
                );
            }
        }
    }
    published
}

fn expand_episode_numbers(start: Option<i32>, end: Option<i32>) -> Vec<u32> {
    let Some(start) = start.and_then(|v| u32::try_from(v).ok()) else {
        return Vec::new();
    };
    let effective_end = match end.and_then(|v| u32::try_from(v).ok()) {
        Some(end) if end > start => {
            let max_end = start.saturating_add(MAX_MULTI_EPISODE_SPAN - 1);
            if end > max_end {
                warn!(
                    start,
                    end,
                    capped_end = max_end,
                    "Capping oversized Emby IndexNumberEnd span"
                );
                max_end
            } else {
                end
            }
        }
        _ => start,
    };
    (start..=effective_end).collect()
}

fn format_movie_message(item: &EmbyWebhookItem) -> Message {
    let name = trimmed_non_empty(item.name.as_deref()).unwrap_or("未知电影");
    let header = match item.production_year.filter(|&year| year > 0) {
        Some(year) => format!("🎬 Emby 新电影入库：{name} ({year})"),
        None => format!("🎬 Emby 新电影入库：{name}"),
    };

    let mut lines = vec![header];
    if let Some(rating) = item.community_rating.filter(|r| r.is_finite() && *r > 0.0) {
        lines.push(format!("⭐ 评分：{rating:.1}"));
    }
    if let Some(genres) = item.genres.as_ref() {
        let cleaned: Vec<&str> = genres
            .iter()
            .filter_map(|genre| trimmed_non_empty(Some(genre.as_str())))
            .collect();
        if !cleaned.is_empty() {
            lines.push(format!("🏷️ 类型：{}", cleaned.join(" / ")));
        }
    }
    if let Some(overview) = format_overview(item.overview.as_deref()) {
        lines.push(format!("📝 简介：{overview}"));
    }

    Message::new(lines.join("\n"))
        .with_title(MOVIE_TITLE)
        .with_tags(MOVIE_TAGS)
}

fn format_episode_batch_message(
    series_name: &str,
    season_number: u32,
    episodes: &BTreeSet<u32>,
    single_episode_name: Option<&str>,
    single_overview: Option<&str>,
) -> Message {
    if episodes.len() == 1 {
        let ep = *episodes.iter().next().expect("checked single episode");
        let mut header = format!("📺 Emby 新剧集入库：{series_name} S{season_number:02}E{ep:02}");
        if let Some(ep_name) = trimmed_non_empty(single_episode_name)
            && !is_redundant_episode_name(ep_name, Some(season_number), Some(ep))
        {
            header.push_str(&format!(" - {ep_name}"));
        }
        let mut lines = vec![header];
        if let Some(overview) = single_overview {
            lines.push(format!("📝 简介：{overview}"));
        }
        return Message::new(lines.join("\n"))
            .with_title(EPISODE_TITLE)
            .with_tags(EPISODE_TAGS);
    }

    let ordered: Vec<u32> = episodes.iter().copied().collect();
    let range = format_episodes(&ordered);
    let body = format!(
        "📺 Emby 新剧集入库：{series_name} S{season_number:02} {range}（共 {} 集）",
        ordered.len()
    );
    Message::new(body)
        .with_title(EPISODE_TITLE)
        .with_tags(EPISODE_TAGS)
}

fn format_incomplete_episode_message(
    series_name: Option<&str>,
    season_number: Option<u32>,
    episodes: &[u32],
    episode_name: Option<&str>,
    overview: Option<&str>,
) -> Message {
    let mut header_parts: Vec<String> = Vec::new();
    if let Some(series) = series_name {
        header_parts.push(series.to_owned());
    }

    let season_ep = match (season_number, episodes.len()) {
        (Some(season), 1) => Some(format!("S{season:02}E{:02}", episodes[0])),
        (Some(season), n) if n > 1 => Some(format!("S{season:02} {}", format_episodes(episodes))),
        (Some(season), _) => Some(format!("S{season:02}")),
        (None, 1) => Some(format!("E{:02}", episodes[0])),
        (None, n) if n > 1 => Some(format_episodes(episodes)),
        (None, _) => None,
    };
    if let Some(tag) = season_ep {
        header_parts.push(tag);
    }

    let single_ep = if episodes.len() == 1 {
        Some(episodes[0])
    } else {
        None
    };
    let mut header = if header_parts.is_empty() {
        let fallback = trimmed_non_empty(episode_name).unwrap_or("未知剧集");
        format!("📺 Emby 新剧集入库：{fallback}")
    } else {
        let mut h = format!("📺 Emby 新剧集入库：{}", header_parts.join(" "));
        if let Some(ep_name) = trimmed_non_empty(episode_name)
            && !is_redundant_episode_name(ep_name, season_number, single_ep)
        {
            h.push_str(&format!(" - {ep_name}"));
        }
        h
    };

    if episodes.len() > 1 {
        let mut unique: Vec<u32> = episodes.to_vec();
        unique.sort_unstable();
        unique.dedup();
        header.push_str(&format!("（共 {} 集）", unique.len()));
    }

    let mut lines = vec![header];
    if let Some(overview) = overview {
        lines.push(format!("📝 简介：{overview}"));
    }
    Message::new(lines.join("\n"))
        .with_title(EPISODE_TITLE)
        .with_tags(EPISODE_TAGS)
}

fn format_overview(raw: Option<&str>) -> Option<String> {
    let collapsed = raw?.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() > MAX_OVERVIEW_CHARS {
        let prefix: String = collapsed.chars().take(MAX_OVERVIEW_CHARS).collect();
        Some(format!("{}…", prefix.trim_end()))
    } else {
        Some(collapsed)
    }
}

fn is_redundant_episode_name(name: &str, season: Option<u32>, episode: Option<u32>) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return true;
    }
    let Some(ep) = episode else {
        return false;
    };

    let lower = trimmed.to_ascii_lowercase();
    let ep_s = ep.to_string();
    let ep_pad = format!("{ep:02}");
    let candidates_no_season = [
        ep_s.clone(),
        ep_pad.clone(),
        format!("e{ep}"),
        format!("e{ep:02}"),
        format!("ep{ep}"),
        format!("ep{ep:02}"),
        format!("ep {ep}"),
        format!("ep {ep:02}"),
        format!("ep. {ep}"),
        format!("ep. {ep:02}"),
        format!("ep.{ep}"),
        format!("ep.{ep:02}"),
        format!("episode {ep}"),
        format!("episode {ep:02}"),
        format!("第{ep}集"),
        format!("第 {ep} 集"),
        format!("第{ep:02}集"),
        format!("第 {ep:02} 集"),
    ];
    if candidates_no_season.contains(&lower) {
        return true;
    }

    if let Some(s) = season {
        let season_candidates = [
            format!("s{s}e{ep}"),
            format!("s{s}e{ep:02}"),
            format!("s{s:02}e{ep}"),
            format!("s{s:02}e{ep:02}"),
        ];
        if season_candidates.contains(&lower) {
            return true;
        }
    }

    false
}

fn trimmed_non_empty(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
#[path = "emby_webhook_tests.rs"]
mod tests;
