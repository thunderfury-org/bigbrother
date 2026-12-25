use super::*;
use crate::{
    import::identify::{IdentifyOutcome, UnmatchedFile},
    ports::{
        FileIndexRecordInput, FileIndexRepository, FileSearchRecord, ImportRecordCreate,
        ImportRecordFilter, ImportRecordFinalize, ImportRecordPage, ImportRecordPaging,
        ImportRecordRepository, ImportRecordView, SubscriptionCreateInput, SubscriptionRecord,
        SubscriptionRepository,
    },
};
use bigbrother_domain::error::AppError;
use bigbrother_domain::import::inner::{Media, MediaFile};
use bigbrother_domain::import_record::ImportSourceKind;
use bigbrother_domain::share::FileHash;
use bigbrother_domain::subscription::SubscriptionMediaType;
use chrono::Utc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default)]
struct FakeFileRepo {
    recorded: Arc<Mutex<Vec<Vec<FileIndexRecordInput>>>>,
    fail: bool,
}

#[async_trait::async_trait]
impl FileIndexRepository for FakeFileRepo {
    async fn record_files(&self, inputs: &[FileIndexRecordInput]) -> AppResult<()> {
        if self.fail {
            return Err(AppError::Database("index write failed".into(), false));
        }
        self.recorded.lock().unwrap().push(inputs.to_vec());
        Ok(())
    }

    async fn search_files(&self, _keyword: &str, _limit: u64) -> AppResult<Vec<FileSearchRecord>> {
        unimplemented!()
    }

    async fn get_records_by_ids(&self, _ids: &[i64]) -> AppResult<Vec<FileSearchRecord>> {
        unimplemented!()
    }
}

#[derive(Clone, Default)]
struct FakeImportRepo {
    created: Arc<Mutex<Vec<ImportRecordCreate>>>,
}

#[async_trait::async_trait]
impl ImportRecordRepository for FakeImportRepo {
    async fn create(&self, input: &ImportRecordCreate) -> AppResult<i64> {
        let mut created = self.created.lock().unwrap();
        created.push(input.clone());
        Ok(created.len() as i64)
    }

    async fn finalize(&self, _id: i64, _update: &ImportRecordFinalize) -> AppResult<()> {
        Ok(())
    }

    async fn get(&self, _id: i64) -> AppResult<Option<ImportRecordView>> {
        unimplemented!()
    }

    async fn list(
        &self,
        _filter: &ImportRecordFilter,
        _paging: ImportRecordPaging,
    ) -> AppResult<ImportRecordPage> {
        unimplemented!()
    }
}

#[derive(Clone)]
struct FakeIdentifier;

#[async_trait::async_trait]
impl MediaIdentifier for FakeIdentifier {
    async fn identify(&self, _files: Vec<MediaFile>) -> AppResult<IdentifyOutcome> {
        Ok(IdentifyOutcome {
            groups: Vec::new(),
            unmatched: Vec::new(),
        })
    }
}

#[derive(Clone)]
struct FakeImporter {
    calls: Arc<Mutex<usize>>,
    result: AppResult<Vec<ImportedMedia>>,
}

impl Default for FakeImporter {
    fn default() -> Self {
        Self {
            calls: Arc::new(Mutex::new(0)),
            result: Ok(vec![sample_imported_movie()]),
        }
    }
}

#[async_trait::async_trait]
impl MediaImporter for FakeImporter {
    async fn import_groups(
        &self,
        _groups: Vec<Media>,
        _unmatched: Vec<UnmatchedFile>,
    ) -> AppResult<Vec<ImportedMedia>> {
        *self.calls.lock().unwrap() += 1;
        self.result.clone()
    }
}

#[derive(Clone, Default)]
struct FakeSubscriptionRepo {
    records: Arc<Mutex<Vec<SubscriptionRecord>>>,
}

impl FakeSubscriptionRepo {
    fn with_title(title_en: &str) -> Self {
        let repo = Self::default();
        repo.records.lock().unwrap().push(SubscriptionRecord {
            id: 1,
            tmdb_id: 27205,
            media_type: SubscriptionMediaType::Movie,
            title_zh: None,
            title_en: Some(title_en.into()),
            create_time: Utc::now(),
            update_time: Utc::now(),
            year: None,
            poster_path: None,
            overview: None,
        });
        repo
    }
}

#[async_trait::async_trait]
impl SubscriptionRepository for FakeSubscriptionRepo {
    async fn list_all(&self) -> AppResult<Vec<SubscriptionRecord>> {
        Ok(self.records.lock().unwrap().clone())
    }

    async fn get_by_id(&self, id: i64) -> AppResult<Option<SubscriptionRecord>> {
        Ok(self
            .records
            .lock()
            .unwrap()
            .iter()
            .find(|record| record.id == id)
            .cloned())
    }

    async fn find_by_tmdb_id(
        &self,
        tmdb_id: u32,
        media_type: &SubscriptionMediaType,
    ) -> AppResult<Option<SubscriptionRecord>> {
        Ok(self
            .records
            .lock()
            .unwrap()
            .iter()
            .find(|record| record.tmdb_id == tmdb_id && record.media_type == *media_type)
            .cloned())
    }

    async fn create(&self, _input: &SubscriptionCreateInput) -> AppResult<i64> {
        unimplemented!()
    }

    async fn update_display(
        &self,
        _id: i64,
        _year: Option<String>,
        _poster_path: Option<String>,
        _overview: Option<String>,
    ) -> AppResult<()> {
        unimplemented!()
    }

    async fn delete(&self, _id: i64) -> AppResult<()> {
        unimplemented!()
    }
}

fn sample_raw_file() -> RawFile {
    RawFile {
        id: None,
        source_file_token: None,
        name: "Inception.2010.1080p.mkv".into(),
        hash: FileHash::Md5("a".repeat(32)),
        size: 1000,
        path: "/share".into(),
    }
}

fn sample_imported_movie() -> ImportedMedia {
    ImportedMedia::Movie {
        title: "Inception".into(),
        year: "2010".into(),
        size: 1000,
        cost: Duration::from_secs(1),
        has_failed: false,
    }
}

fn observation(description: Option<String>, channel_post: bool) -> MediaSourceObservation {
    MediaSourceObservation {
        import_source: ImportSource {
            kind: ImportSourceKind::Pan115,
            raw: "https://115.com/s/share-id?rc=abc".into(),
        },
        description,
        channel_post,
        raw_files: vec![sample_raw_file()],
    }
}

fn service(
    file_index: FakeFileRepo,
    import_repo: FakeImportRepo,
    importer: FakeImporter,
    subscriptions: FakeSubscriptionRepo,
) -> ProcessObservationService {
    ProcessObservationService::new(
        FileIndexService::new(file_index),
        RecordedImportService::new(import_repo),
        FakeIdentifier,
        importer,
        subscriptions,
    )
}

fn assert_import_results(notice: Option<ObservationNotice>) {
    match notice {
        Some(ObservationNotice::ImportResults(items)) => {
            assert_eq!(items, vec![sample_imported_movie()]);
        }
        other => panic!("expected import results, got {other:?}"),
    }
}

#[tokio::test]
async fn imports_raw_files_for_direct_message() {
    let import_repo = FakeImportRepo::default();
    let created = import_repo.created.clone();
    let importer = FakeImporter::default();
    let import_calls = importer.calls.clone();

    let outcome = service(
        FakeFileRepo::default(),
        import_repo,
        importer,
        FakeSubscriptionRepo::default(),
    )
    .process(observation(Some("Inception 2010".into()), false))
    .await
    .unwrap();

    assert_import_results(outcome);
    assert_eq!(*import_calls.lock().unwrap(), 1);
    assert_eq!(
        created.lock().unwrap()[0].source_kind,
        ImportSourceKind::Pan115
    );
    assert_eq!(
        created.lock().unwrap()[0].source,
        "https://115.com/s/share-id?rc=abc"
    );
}

#[tokio::test]
async fn file_index_failure_does_not_block_import() {
    let file_index = FakeFileRepo {
        recorded: Arc::new(Mutex::new(Vec::new())),
        fail: true,
    };
    let importer = FakeImporter::default();
    let import_calls = importer.calls.clone();

    let outcome = service(
        file_index,
        FakeImportRepo::default(),
        importer,
        FakeSubscriptionRepo::default(),
    )
    .process(observation(Some("Inception 2010".into()), false))
    .await
    .unwrap();

    assert_import_results(outcome);
    assert_eq!(*import_calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn channel_post_without_subscription_match_skips_import() {
    let importer = FakeImporter::default();
    let import_calls = importer.calls.clone();
    let file_index = FakeFileRepo::default();
    let recorded = file_index.recorded.clone();

    let outcome = service(
        file_index,
        FakeImportRepo::default(),
        importer,
        FakeSubscriptionRepo::with_title("Inception"),
    )
    .process(observation(Some("Breaking Bad S01".into()), true))
    .await
    .unwrap();

    assert!(outcome.is_none());
    assert_eq!(*import_calls.lock().unwrap(), 0);
    assert_eq!(recorded.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn channel_post_with_matching_title_imports() {
    let importer = FakeImporter::default();
    let import_calls = importer.calls.clone();

    let outcome = service(
        FakeFileRepo::default(),
        FakeImportRepo::default(),
        importer,
        FakeSubscriptionRepo::with_title("Inception"),
    )
    .process(observation(Some("分享：Inception 2010".into()), true))
    .await
    .unwrap();

    assert_import_results(outcome);
    assert_eq!(*import_calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn permanent_import_error_returns_notice() {
    let importer = FakeImporter {
        calls: Arc::new(Mutex::new(0)),
        result: Err(AppError::InvalidParameter("library rejected".into())),
    };

    let outcome = service(
        FakeFileRepo::default(),
        FakeImportRepo::default(),
        importer,
        FakeSubscriptionRepo::default(),
    )
    .process(observation(None, false))
    .await
    .unwrap();

    match outcome {
        Some(ObservationNotice::PermanentError { error }) => {
            assert!(error.to_string().contains("library rejected"));
        }
        other => panic!("expected permanent error, got {other:?}"),
    }
}

#[tokio::test]
async fn retryable_import_error_bubbles_up() {
    let importer = FakeImporter {
        calls: Arc::new(Mutex::new(0)),
        result: Err(AppError::Network("import timeout".into(), true)),
    };

    let err = service(
        FakeFileRepo::default(),
        FakeImportRepo::default(),
        importer,
        FakeSubscriptionRepo::default(),
    )
    .process(observation(None, false))
    .await
    .unwrap_err();

    assert!(matches!(err, AppError::Network(_, true)));
}
