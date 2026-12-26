use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use chrono::Utc;

use bigbrother_application::ports::{
    EventPublisher, FileIndexRecordInput, FileIndexRepository, FileLocationRecord,
    FileSearchRecord, ImportRecordCreate, ImportRecordFilter, ImportRecordFinalize,
    ImportRecordPage, ImportRecordPaging, ImportRecordRepository, ImportRecordView,
    SubscriptionCreateInput, SubscriptionRecord, SubscriptionRepository,
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    import_record::ImportStatus,
    subscription::SubscriptionMediaType,
};

#[derive(Debug, Clone)]
pub(crate) struct RecordedEvent {
    pub(crate) event_name: &'static str,
    pub(crate) payload: String,
}

#[derive(Clone, Default)]
pub(crate) struct InMemoryEventPublisher {
    events: Arc<Mutex<Vec<RecordedEvent>>>,
}

impl InMemoryEventPublisher {
    pub(crate) fn list_pending(&self, event_name: &str, limit: usize) -> Vec<RecordedEvent> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.event_name == event_name)
            .take(limit)
            .cloned()
            .collect()
    }

    pub(crate) fn recorded_events(&self) -> Vec<RecordedEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl EventPublisher for InMemoryEventPublisher {
    async fn publish_raw(&self, event_name: &'static str, payload_json: String) -> AppResult<()> {
        self.events.lock().unwrap().push(RecordedEvent {
            event_name,
            payload: payload_json,
        });
        Ok(())
    }

    async fn publish_raw_at(
        &self,
        event_name: &'static str,
        payload_json: String,
        _next_attempt_at: chrono::DateTime<Utc>,
    ) -> AppResult<()> {
        self.publish_raw(event_name, payload_json).await
    }
}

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
            state.next_id += 1;
            let id = state.next_id;
            state.records.insert(
                id,
                FileSearchRecord {
                    id,
                    size: input.size,
                    hash_type: input.hash_type.clone(),
                    hash_value: input.hash_value.clone(),
                    locations: vec![FileLocationRecord {
                        file_name: input.file_name.clone(),
                        file_path: input.file_path.clone(),
                        descriptions: input.description.clone().into_iter().collect(),
                    }],
                    rank: 0,
                },
            );
        }
        Ok(())
    }

    async fn search_files(&self, _keyword: &str, _limit: u64) -> AppResult<Vec<FileSearchRecord>> {
        Ok(Vec::new())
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
                status: ImportStatus::Running,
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
        _filter: &ImportRecordFilter,
        paging: ImportRecordPaging,
    ) -> AppResult<ImportRecordPage> {
        let state = self.state.lock().unwrap();
        let items = state
            .records
            .values()
            .rev()
            .take(paging.limit as usize)
            .cloned()
            .collect();
        Ok(ImportRecordPage {
            items,
            next_cursor: None,
        })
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
