use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex as StdMutex, MutexGuard},
    time::Duration,
};

use tokio::{
    sync::{Mutex as AsyncMutex, mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};
use tracing::{error, info, warn};

use crate::{
    ops::import_summary::format_episodes,
    ports::{EventPublisherHandle, Message, publish_event},
};
use bigbrother_domain::error::AppResult;

pub const DEFAULT_EPISODE_DEBOUNCE: Duration = Duration::from_secs(5);
pub const DEFAULT_EPISODE_MAX_WAIT: Duration = Duration::from_secs(30);
pub const DEFAULT_MOVIE_DEDUP_TTL: Duration = Duration::from_secs(60);

const MAX_OVERVIEW_CHARS: usize = 120;
const MAX_MULTI_EPISODE_SPAN: u32 = 100;

const MOVIE_TITLE: &str = "Emby 电影入库";
const EPISODE_TITLE: &str = "Emby 剧集入库";
const MOVIE_TAGS: [&str; 2] = ["emby", "movie"];
const EPISODE_TAGS: [&str; 2] = ["emby", "tv"];

#[derive(Debug, Clone, PartialEq)]
pub struct EmbyWebhookEvent {
    pub event: String,
    pub server: Option<EmbyWebhookServer>,
    pub item: Option<EmbyWebhookItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbyWebhookServer {
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmbyWebhookItem {
    pub id: Option<String>,
    pub name: Option<String>,
    pub item_type: Option<String>,
    pub production_year: Option<i32>,
    pub community_rating: Option<f64>,
    pub genres: Option<Vec<String>>,
    pub overview: Option<String>,
    pub series_name: Option<String>,
    pub series_id: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_number_end: Option<i32>,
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MovieDedupKey {
    server_id: String,
    item_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum SeriesKey {
    Id(String),
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SeasonBatchKey {
    server_id: String,
    series_key: SeriesKey,
    season_number: u32,
}

struct EpisodeIngest {
    key: SeasonBatchKey,
    series_name: String,
    episodes: Vec<u32>,
    episode_name: Option<String>,
    overview: Option<String>,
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
        ingest: EpisodeIngest,
        ack: oneshot::Sender<()>,
    },
    FlushAndShutdown {
        ack: oneshot::Sender<usize>,
    },
}

#[derive(Clone)]
pub struct EmbyWebhookService {
    publisher: EventPublisherHandle,
    movie_dedup: Arc<StdMutex<HashMap<MovieDedupKey, Instant>>>,
    movie_dedup_ttl: Duration,
    tx: mpsc::UnboundedSender<AggregatorCommand>,
    task: Arc<AsyncMutex<Option<JoinHandle<()>>>>,
}

impl EmbyWebhookService {
    pub fn new(publisher: EventPublisherHandle) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let worker_publisher = publisher.clone();
        let handle = tokio::spawn(run_aggregator(
            worker_publisher,
            rx,
            DEFAULT_EPISODE_DEBOUNCE,
            DEFAULT_EPISODE_MAX_WAIT,
        ));
        Self {
            publisher,
            movie_dedup: Arc::new(StdMutex::new(HashMap::new())),
            movie_dedup_ttl: DEFAULT_MOVIE_DEDUP_TTL,
            tx,
            task: Arc::new(AsyncMutex::new(Some(handle))),
        }
    }

    pub async fn handle_event(&self, payload: EmbyWebhookEvent) -> AppResult<EmbyWebhookOutcome> {
        let event_name = payload.event.trim();
        if event_name != "library.new" {
            info!(
                event = event_name,
                "Ignoring unsupported Emby webhook event"
            );
            return Ok(EmbyWebhookOutcome::Ignored);
        }

        let Some(item) = payload.item.as_ref() else {
            info!(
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
                info!(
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

    fn lock_movie_dedup(&self) -> MutexGuard<'_, HashMap<MovieDedupKey, Instant>> {
        self.movie_dedup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    async fn handle_movie(
        &self,
        server_id: &str,
        item: &EmbyWebhookItem,
    ) -> AppResult<EmbyWebhookOutcome> {
        let dedup_key = trimmed_non_empty(item.id.as_deref()).map(|item_id| MovieDedupKey {
            server_id: server_id.to_owned(),
            item_id: item_id.to_owned(),
        });
        let seen_now = Instant::now();

        if let Some(key) = dedup_key.as_ref() {
            let mut cache = self.lock_movie_dedup();
            cache.retain(|_, seen_at| {
                seen_now.saturating_duration_since(*seen_at) < self.movie_dedup_ttl
            });
            if cache.contains_key(key) {
                info!(
                    server_id = key.server_id.as_str(),
                    item_id = key.item_id.as_str(),
                    "Deduplicated duplicate Emby movie webhook"
                );
                return Ok(EmbyWebhookOutcome::Deduplicated);
            }
            cache.insert(key.clone(), seen_now);
        }

        let msg = format_movie_message(item);
        if let Err(err) = publish_event(self.publisher.as_ref(), &msg).await {
            if let Some(key) = dedup_key.as_ref() {
                let mut cache = self.lock_movie_dedup();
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
        let season_number = item.season_number.and_then(|v| u32::try_from(v).ok());
        let episodes = expand_episode_numbers(item.episode_number, item.episode_number_end);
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
            Some(id) => SeriesKey::Id(id.to_owned()),
            None => SeriesKey::Name(series_name.to_owned()),
        };
        let key = SeasonBatchKey {
            server_id: server_id.to_owned(),
            series_key,
            season_number,
        };
        let (ack_tx, ack_rx) = oneshot::channel();
        let fallback_series_name = series_name.to_owned();
        let fallback_episodes = episodes.clone();
        let fallback_episode_name = episode_name.clone();
        let fallback_overview = overview.clone();
        let send_res = self.tx.send(AggregatorCommand::Ingest {
            ingest: EpisodeIngest {
                key,
                series_name: series_name.to_owned(),
                episodes,
                episode_name,
                overview,
            },
            ack: ack_tx,
        });
        if send_res.is_err() || ack_rx.await.is_err() {
            warn!(
                series_name = fallback_series_name.as_str(),
                season_number, "Emby webhook aggregator is closed; publishing episode immediately"
            );
            let msg = format_episode_batch_message(
                &fallback_series_name,
                season_number,
                &fallback_episodes.into_iter().collect(),
                fallback_episode_name.as_deref(),
                fallback_overview.as_deref(),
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
                    cmd = rx.recv() => {
                        if !handle_aggregator_command(
                            &publisher,
                            &mut batches,
                            cmd,
                            debounce,
                            max_wait,
                        ).await {
                            break;
                        }
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        flush_expired_batches(
                            &publisher,
                            &mut batches,
                            debounce,
                            max_wait,
                            Instant::now(),
                        ).await;
                    }
                }
            }
            None => {
                let cmd = rx.recv().await;
                if !handle_aggregator_command(&publisher, &mut batches, cmd, debounce, max_wait)
                    .await
                {
                    break;
                }
            }
        }
    }
}

async fn handle_aggregator_command(
    publisher: &EventPublisherHandle,
    batches: &mut HashMap<SeasonBatchKey, EpisodeBatch>,
    cmd: Option<AggregatorCommand>,
    debounce: Duration,
    max_wait: Duration,
) -> bool {
    match cmd {
        Some(AggregatorCommand::Ingest { ingest, ack }) => {
            let now = Instant::now();
            // Flush expired batches before ingesting so a race between `rx.recv()` and
            // `sleep_until(deadline)` never extends or merges into an expired batch.
            flush_expired_batches(publisher, batches, debounce, max_wait, now).await;
            ingest_episode(batches, ingest, now);
            let _ = ack.send(());
            true
        }
        Some(AggregatorCommand::FlushAndShutdown { ack }) => {
            let flushed = flush_all_batches(publisher, batches).await;
            let _ = ack.send(flushed);
            false
        }
        None => {
            let _ = flush_all_batches(publisher, batches).await;
            false
        }
    }
}

fn ingest_episode(
    batches: &mut HashMap<SeasonBatchKey, EpisodeBatch>,
    ingest: EpisodeIngest,
    now: Instant,
) {
    let EpisodeIngest {
        key,
        series_name,
        episodes,
        episode_name,
        overview,
    } = ingest;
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
        let label = format!("{series_name} S{season_number:02}E{ep:02}");
        return build_episode_message(
            label,
            Some(season_number),
            Some(ep),
            single_episode_name,
            single_overview,
        );
    }

    let ordered: Vec<u32> = episodes.iter().copied().collect();
    let label = format!(
        "{series_name} S{season_number:02} {}（共 {} 集）",
        format_episodes(&ordered),
        ordered.len()
    );
    Message::new(format!("📺 Emby 新剧集入库：{label}"))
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

    if header_parts.is_empty() {
        let fallback = trimmed_non_empty(episode_name).unwrap_or("未知剧集");
        return build_episode_message(fallback.to_owned(), None, None, None, overview);
    }

    let mut label = header_parts.join(" ");
    let single_ep = if episodes.len() == 1 {
        Some(episodes[0])
    } else {
        None
    };
    if episodes.len() > 1 {
        label.push_str(&format!("（共 {} 集）", episodes.len()));
    }
    build_episode_message(label, season_number, single_ep, episode_name, overview)
}

fn build_episode_message(
    mut label: String,
    season_number: Option<u32>,
    single_episode: Option<u32>,
    episode_name: Option<&str>,
    overview: Option<&str>,
) -> Message {
    if let Some(ep_name) = trimmed_non_empty(episode_name)
        && !is_redundant_episode_name(ep_name, season_number, single_episode)
    {
        label.push_str(&format!(" - {ep_name}"));
    }

    let mut lines = vec![format!("📺 Emby 新剧集入库：{label}")];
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
    let candidates_no_season = [
        ep.to_string(),
        format!("{ep:02}"),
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
