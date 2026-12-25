use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use chrono::Utc;

use bigbrother_application::ports::{
    FileIndexRecordInput, FileIndexRepository, FileLocationRecord, FileSearchRecord,
    ImportRecordCreate, ImportRecordFilter, ImportRecordFinalize, ImportRecordPage,
    ImportRecordPaging, ImportRecordRepository, ImportRecordView, MetadataCatalog,
    SubscriptionCreateInput, SubscriptionRecord, SubscriptionRepository,
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    import::{MovieDetail, SearchMovieResult, SearchTvResult, TvDetail},
    subscription::SubscriptionMediaType,
};

#[derive(Default)]
struct FileIndexState {
    next_id: i64,
    records: BTreeMap<i64, FileSearchRecord>,
}

#[derive(Clone, Default)]
pub(crate) struct InMemoryFileIndexRepository {
    state: Arc<Mutex<FileIndexState>>,
}

#[async_trait::async_trait]
impl FileIndexRepository for InMemoryFileIndexRepository {
    async fn record_files(&self, files: &[FileIndexRecordInput]) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        for input in files {
            let existing_id = state
                .records
                .iter()
                .find(|(_, r)| {
                    r.size == input.size
                        && r.hash_type == input.hash_type
                        && r.hash_value == input.hash_value
                })
                .map(|(id, _)| *id);

            let record = match existing_id {
                Some(id) => state.records.get_mut(&id).unwrap(),
                None => {
                    state.next_id += 1;
                    let id = state.next_id;
                    state.records.entry(id).or_insert_with(|| FileSearchRecord {
                        id,
                        size: input.size,
                        hash_type: input.hash_type.clone(),
                        hash_value: input.hash_value.clone(),
                        locations: Vec::new(),
                        rank: 0,
                    })
                }
            };

            let loc = match record
                .locations
                .iter_mut()
                .find(|l| l.file_name == input.file_name && l.file_path == input.file_path)
            {
                Some(existing) => existing,
                None => {
                    record.locations.push(FileLocationRecord {
                        file_name: input.file_name.clone(),
                        file_path: input.file_path.clone(),
                        descriptions: Vec::new(),
                    });
                    record.locations.last_mut().unwrap()
                }
            };

            if let Some(desc) = input
                .description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                && !loc.descriptions.iter().any(|existing| existing == desc)
            {
                loc.descriptions.push(desc.to_owned());
            }
        }
        Ok(())
    }

    async fn search_files(&self, keyword: &str, limit: u64) -> AppResult<Vec<FileSearchRecord>> {
        let trimmed = keyword.trim().to_lowercase();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let normalize = |s: &str| {
            s.chars()
                .map(|ch| {
                    if ch.is_alphanumeric() {
                        ch.to_ascii_lowercase()
                    } else {
                        ' '
                    }
                })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let norm_query = normalize(&trimmed);
        if norm_query.is_empty() {
            return Ok(Vec::new());
        }
        let tokens: Vec<&str> = norm_query.split_whitespace().collect();
        let state = self.state.lock().unwrap();
        let mut ranked: Vec<(i64, FileSearchRecord)> = state
            .records
            .values()
            .filter_map(|record| {
                let mut best_rank: Option<i64> = None;
                for loc in &record.locations {
                    let name = normalize(&loc.file_name);
                    let path = normalize(&loc.file_path);
                    let descs = normalize(&loc.descriptions.join(" "));
                    let combined = format!("{name} {path} {descs}");

                    let rank = if name.contains(&norm_query) {
                        Some(0)
                    } else if path.contains(&norm_query) || descs.contains(&norm_query) {
                        Some(1)
                    } else if tokens.iter().all(|tok| name.contains(tok)) {
                        Some(2)
                    } else if tokens.iter().all(|tok| combined.contains(tok)) {
                        Some(3)
                    } else {
                        None
                    };

                    if let Some(r) = rank {
                        best_rank = Some(best_rank.map_or(r, |prev| prev.min(r)));
                    }
                }
                best_rank.map(|rank| {
                    let mut out = record.clone();
                    out.rank = rank;
                    (rank, out)
                })
            })
            .collect();

        ranked.sort_by(|(rank_a, a), (rank_b, b)| rank_a.cmp(rank_b).then_with(|| a.id.cmp(&b.id)));
        Ok(ranked
            .into_iter()
            .take(limit as usize)
            .map(|(_, record)| record)
            .collect())
    }

    async fn get_records_by_ids(&self, ids: &[i64]) -> AppResult<Vec<FileSearchRecord>> {
        let state = self.state.lock().unwrap();
        Ok(ids
            .iter()
            .filter_map(|id| state.records.get(id).cloned())
            .collect())
    }
}

#[derive(Default)]
struct ImportRecordState {
    next_id: i64,
    records: BTreeMap<i64, ImportRecordView>,
}

#[derive(Clone, Default)]
pub(crate) struct InMemoryImportRecordRepository {
    state: Arc<Mutex<ImportRecordState>>,
}

impl InMemoryImportRecordRepository {
    pub(crate) fn insert_view(&self, mut view: ImportRecordView) -> i64 {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let id = state.next_id;
        view.id = id;
        state.records.insert(id, view);
        id
    }
}

#[async_trait::async_trait]
impl ImportRecordRepository for InMemoryImportRecordRepository {
    async fn create(&self, input: &ImportRecordCreate) -> AppResult<i64> {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let id = state.next_id;
        state.records.insert(
            id,
            ImportRecordView {
                id,
                source_kind: input.source_kind,
                source: input.source.clone(),
                status: bigbrother_domain::import_record::ImportStatus::Running,
                summary_json: None,
                error_kind: None,
                error_message: None,
                created_at: input.created_at,
                updated_at: input.created_at,
                finished_at: None,
            },
        );
        Ok(id)
    }

    async fn finalize(&self, id: i64, update: &ImportRecordFinalize) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        let Some(record) = state.records.get_mut(&id) else {
            return Err(AppError::NotFound(format!("import record {id} not found")));
        };
        record.status = update.status;
        record.summary_json = Some(update.summary_json.clone());
        record.error_kind = update.error_kind.clone();
        record.error_message = update.error_message.clone();
        record.finished_at = Some(update.finished_at);
        record.updated_at = update.finished_at;
        Ok(())
    }

    async fn get(&self, id: i64) -> AppResult<Option<ImportRecordView>> {
        Ok(self.state.lock().unwrap().records.get(&id).cloned())
    }

    async fn list(
        &self,
        filter: &ImportRecordFilter,
        paging: ImportRecordPaging,
    ) -> AppResult<ImportRecordPage> {
        let state = self.state.lock().unwrap();
        let mut items: Vec<ImportRecordView> = state
            .records
            .values()
            .rev()
            .filter(|r| filter.status.is_none_or(|s| r.status == s))
            .filter(|r| filter.source_kind.is_none_or(|k| r.source_kind == k))
            .filter(|r| filter.since.is_none_or(|since| r.created_at >= since))
            .filter(|r| filter.until.is_none_or(|until| r.created_at < until))
            .filter(|r| paging.cursor.is_none_or(|cursor| r.id < cursor))
            .cloned()
            .collect();

        let limit = paging.limit as usize;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|last| last.id)
        } else {
            None
        };

        Ok(ImportRecordPage { items, next_cursor })
    }
}

#[derive(Default)]
struct SubscriptionStateStore {
    next_id: i64,
    records: BTreeMap<i64, SubscriptionRecord>,
}

#[derive(Clone, Default)]
pub(crate) struct InMemorySubscriptionRepository {
    state: Arc<Mutex<SubscriptionStateStore>>,
}

#[async_trait::async_trait]
impl SubscriptionRepository for InMemorySubscriptionRepository {
    async fn list_all(&self) -> AppResult<Vec<SubscriptionRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .records
            .values()
            .cloned()
            .collect())
    }

    async fn get_by_id(&self, id: i64) -> AppResult<Option<SubscriptionRecord>> {
        Ok(self.state.lock().unwrap().records.get(&id).cloned())
    }

    async fn find_by_tmdb_id(
        &self,
        tmdb_id: u32,
        media_type: &SubscriptionMediaType,
    ) -> AppResult<Option<SubscriptionRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .records
            .values()
            .find(|r| r.tmdb_id == tmdb_id && &r.media_type == media_type)
            .cloned())
    }

    async fn create(&self, input: &SubscriptionCreateInput) -> AppResult<i64> {
        let mut state = self.state.lock().unwrap();
        if state
            .records
            .values()
            .any(|r| r.tmdb_id == input.tmdb_id && r.media_type == input.media_type)
        {
            return Err(AppError::InvalidParameter(
                "subscription already exists".to_owned(),
            ));
        }
        state.next_id += 1;
        let id = state.next_id;
        let now = Utc::now();
        state.records.insert(
            id,
            SubscriptionRecord {
                id,
                tmdb_id: input.tmdb_id,
                media_type: input.media_type,
                title_zh: input.title_zh.clone(),
                title_en: input.title_en.clone(),
                year: input.year.clone(),
                poster_path: input.poster_path.clone(),
                overview: input.overview.clone(),
                create_time: now,
                update_time: now,
            },
        );
        Ok(id)
    }

    async fn update_display(
        &self,
        id: i64,
        year: Option<String>,
        poster_path: Option<String>,
        overview: Option<String>,
    ) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        if let Some(record) = state.records.get_mut(&id) {
            record.year = year;
            record.poster_path = poster_path;
            record.overview = overview;
            record.update_time = Utc::now();
        }
        Ok(())
    }

    async fn delete(&self, id: i64) -> AppResult<()> {
        self.state.lock().unwrap().records.remove(&id);
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(crate) struct NoopMetadataCatalog;

#[async_trait::async_trait]
impl MetadataCatalog for NoopMetadataCatalog {
    async fn search_movie(&self, _title: &str, _year: &str) -> AppResult<Vec<SearchMovieResult>> {
        Ok(Vec::new())
    }

    async fn get_movie_detail(&self, _id: u32) -> AppResult<Option<MovieDetail>> {
        Ok(None)
    }

    async fn search_tv(&self, _title: &str, _year: &str) -> AppResult<Vec<SearchTvResult>> {
        Ok(Vec::new())
    }

    async fn get_tv_detail(&self, _id: u32) -> AppResult<Option<TvDetail>> {
        Ok(None)
    }
}
