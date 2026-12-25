use super::*;
use bigbrother_application::ports::{FileIndexRecordInput, FileSearchRecord};
use bigbrother_domain::share::{FileHash, RawFile};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct FakeResolver {
    files_by_url: HashMap<String, Vec<RawFile>>,
}

#[async_trait::async_trait]
impl ShareResolver for FakeResolver {
    async fn raw_files_from_url(&self, url: &str) -> AppResult<Option<Vec<RawFile>>> {
        Ok(self.files_by_url.get(url).cloned())
    }
}

#[derive(Clone, Default)]
struct SpyFileRepo {
    recorded: Arc<Mutex<Vec<FileIndexRecordInput>>>,
}

#[async_trait::async_trait]
impl FileIndexRepository for SpyFileRepo {
    async fn record_files(&self, files: &[FileIndexRecordInput]) -> AppResult<()> {
        self.recorded.lock().unwrap().extend_from_slice(files);
        Ok(())
    }

    async fn search_files(&self, _keyword: &str, _limit: u64) -> AppResult<Vec<FileSearchRecord>> {
        Ok(Vec::new())
    }

    async fn get_records_by_ids(&self, _ids: &[i64]) -> AppResult<Vec<FileSearchRecord>> {
        Ok(Vec::new())
    }
}

#[derive(Clone, Default)]
struct SpyStateRepo {
    records: Arc<Mutex<HashMap<String, TelegramExportStateRecord>>>,
}

#[async_trait::async_trait]
impl TelegramExportStateRepository for SpyStateRepo {
    async fn get(
        &self,
        source_type: &str,
        source_value: &str,
    ) -> AppResult<Option<TelegramExportStateRecord>> {
        Ok(self
            .records
            .lock()
            .unwrap()
            .get(&state_key(source_type, source_value))
            .cloned())
    }

    async fn upsert(&self, record: &TelegramExportStateRecord) -> AppResult<()> {
        self.records.lock().unwrap().insert(
            state_key(&record.source_type, &record.source_value),
            record.clone(),
        );
        Ok(())
    }
}

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("bigbrother-{name}-{}.json", std::process::id()))
}

#[test]
fn merges_sources_deduplicates_and_keeps_first_description() {
    let root: ExportRoot = serde_json::from_str(
        r#"{
            "messages": [
                {
                    "id": 1,
                    "text": "desc one\nhttps://115.com/s/share-id?rc=abc"
                },
                {
                    "id": 2,
                    "text": "desc two\nhttps://115.com/s/share-id?rc=abc"
                }
            ]
        }"#,
    )
    .unwrap();

    let mut state = HashMap::new();
    merge_sources_into_state(&root, &mut state);

    let values = state.values().collect::<Vec<_>>();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].description.as_deref(), Some("desc one"));
    assert_eq!(values[0].status, STATUS_PENDING);
}

#[tokio::test]
async fn skips_succeeded_entries_by_default_and_retries_failed() {
    let input = temp_path("telegram-export-input-db");
    fs::write(
        &input,
        r#"{
            "messages": [
                {
                    "id": 1,
                    "text": "desc\nhttps://115.com/s/share-id?rc=abc"
                }
            ]
        }"#,
    )
    .unwrap();

    let state_repo = SpyStateRepo::default();
    state_repo
        .upsert(&TelegramExportStateRecord {
            source_type: "url".into(),
            source_value: "https://115.com/s/share-id?rc=abc".into(),
            description: Some("desc".into()),
            status: STATUS_SUCCEEDED.into(),
            error: None,
            attempt_count: 2,
            first_seen_at: "2026-01-01T00:00:00Z".into(),
            last_attempt_at: "2026-01-01T00:00:00Z".into(),
        })
        .await
        .unwrap();

    let file_repo = SpyFileRepo::default();
    let runner =
        TelegramExportIndexRunner::new(FakeResolver::default(), file_repo.clone(), state_repo);
    runner.run(input.to_str().unwrap(), 0, false).await.unwrap();

    assert!(file_repo.recorded.lock().unwrap().is_empty());
    fs::remove_file(input).unwrap();
}

#[tokio::test]
async fn processes_fslink_and_records_file_index_with_description() {
    let input = temp_path("telegram-export-fslink-input-db");
    fs::write(
        &input,
        r#"{"messages":[{"id":1,"text":"资源说明\n123FSLinkV2$aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#100#movie.mkv"}]}"#,
    )
    .unwrap();

    let file_repo = SpyFileRepo::default();
    let runner = TelegramExportIndexRunner::new(
        FakeResolver::default(),
        file_repo.clone(),
        SpyStateRepo::default(),
    );
    runner.run(input.to_str().unwrap(), 0, false).await.unwrap();

    let recorded = file_repo.recorded.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].file_name, "movie.mkv");
    assert_eq!(recorded[0].description.as_deref(), Some("资源说明"));
    fs::remove_file(input).unwrap();
}

#[tokio::test]
async fn retry_all_reprocesses_succeeded_entries() {
    let input = temp_path("telegram-export-retry-all-input-db");
    fs::write(
        &input,
        r#"{
            "messages": [
                {
                    "id": 1,
                    "text": "desc\nhttps://115.com/s/share-id?rc=abc"
                }
            ]
        }"#,
    )
    .unwrap();

    let state_repo = SpyStateRepo::default();
    state_repo
        .upsert(&TelegramExportStateRecord {
            source_type: "url".into(),
            source_value: "https://115.com/s/share-id?rc=abc".into(),
            description: Some("desc".into()),
            status: STATUS_SUCCEEDED.into(),
            error: None,
            attempt_count: 1,
            first_seen_at: "2026-01-01T00:00:00Z".into(),
            last_attempt_at: "2026-01-01T00:00:00Z".into(),
        })
        .await
        .unwrap();

    let file_repo = SpyFileRepo::default();
    let runner = TelegramExportIndexRunner::new(
        FakeResolver {
            files_by_url: HashMap::from([(
                "https://115.com/s/share-id?rc=abc".into(),
                vec![RawFile {
                    id: None,
                    source_file_token: None,
                    name: "movie.mkv".into(),
                    hash: FileHash::Md5("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                    size: 100,
                    path: "/".into(),
                }],
            )]),
        },
        file_repo.clone(),
        state_repo,
    );
    runner.run(input.to_str().unwrap(), 0, true).await.unwrap();

    assert_eq!(file_repo.recorded.lock().unwrap().len(), 1);
    fs::remove_file(input).unwrap();
}

#[tokio::test]
async fn stores_error_message_when_url_processing_fails() {
    let input = temp_path("telegram-export-error-input-db");
    fs::write(
        &input,
        r#"{
            "messages": [
                {
                    "id": 1,
                    "text": "desc\nhttps://115.com/s/share-id?rc=abc"
                }
            ]
        }"#,
    )
    .unwrap();

    let state_repo = SpyStateRepo::default();
    let runner = TelegramExportIndexRunner::new(
        FakeResolver::default(),
        SpyFileRepo::default(),
        state_repo.clone(),
    );
    runner.run(input.to_str().unwrap(), 0, false).await.unwrap();

    let state = state_repo.records.lock().unwrap();
    assert_eq!(state.len(), 1);
    let record = state.values().next().unwrap();
    assert_eq!(record.status, STATUS_FAILED);
    assert!(
        record
            .error
            .as_deref()
            .is_some_and(|e| e.contains("unsupported share url"))
    );
    fs::remove_file(input).unwrap();
}

#[tokio::test]
async fn fslink_parse_failure_marks_record_permanent_failed() {
    let input = temp_path("telegram-export-fslink-invalid");
    fs::write(
        &input,
        r#"{"messages":[{"id":1,"text":"123FSLinkV2$1tR77Cnb9Rax8VlFVVtSeh#"}]}"#,
    )
    .unwrap();

    let state_repo = SpyStateRepo::default();
    let runner = TelegramExportIndexRunner::new(
        FakeResolver::default(),
        SpyFileRepo::default(),
        state_repo.clone(),
    );
    runner.run(input.to_str().unwrap(), 0, false).await.unwrap();

    let state = state_repo.records.lock().unwrap();
    let record = state.values().next().expect("expected one record");
    assert_eq!(record.source_type, "fslink");
    assert_eq!(record.status, STATUS_PERMANENT_FAILED);
    assert!(
        record
            .error
            .as_deref()
            .is_some_and(|e| e.contains("invalid fslink"))
    );
    fs::remove_file(input).unwrap();
}

#[tokio::test]
async fn fslink_path_is_not_delayed() {
    let input = temp_path("telegram-export-fslink-no-delay");
    fs::write(
        &input,
        r#"{"messages":[{"id":1,"text":"123FSLinkV2$aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#100#movie.mkv"}]}"#,
    )
    .unwrap();

    let runner = TelegramExportIndexRunner::new(
        FakeResolver::default(),
        SpyFileRepo::default(),
        SpyStateRepo::default(),
    );

    let start = std::time::Instant::now();
    runner
        .run(input.to_str().unwrap(), 200, false)
        .await
        .unwrap();
    let elapsed = start.elapsed();

    assert!(elapsed < Duration::from_millis(200));
    fs::remove_file(input).unwrap();
}

#[tokio::test]
async fn skips_permanent_failed_entries_by_default() {
    let input = temp_path("telegram-export-skip-permanent-failed");
    fs::write(
        &input,
        r#"{
            "messages": [
                {
                    "id": 1,
                    "text": "desc\nhttps://115.com/s/share-id?rc=abc"
                }
            ]
        }"#,
    )
    .unwrap();

    let state_repo = SpyStateRepo::default();
    state_repo
        .upsert(&TelegramExportStateRecord {
            source_type: "url".into(),
            source_value: "https://115.com/s/share-id?rc=abc".into(),
            description: Some("desc".into()),
            status: STATUS_PERMANENT_FAILED.into(),
            error: Some("external service error: share cancelled, 此分享不存在".into()),
            attempt_count: 1,
            first_seen_at: "2026-01-01T00:00:00Z".into(),
            last_attempt_at: "2026-01-01T00:00:00Z".into(),
        })
        .await
        .unwrap();

    let file_repo = SpyFileRepo::default();
    let runner =
        TelegramExportIndexRunner::new(FakeResolver::default(), file_repo.clone(), state_repo);
    runner.run(input.to_str().unwrap(), 0, false).await.unwrap();

    assert!(file_repo.recorded.lock().unwrap().is_empty());
    fs::remove_file(input).unwrap();
}

#[test]
fn classifies_non_retryable_external_service_as_permanent_failed() {
    let err = AppError::ExternalService("share cancelled, 此分享不存在".into(), false);

    assert_eq!(classify_error_status(&err), STATUS_PERMANENT_FAILED);
}

#[test]
fn keeps_retryable_external_service_as_failed() {
    let err = AppError::ExternalService("too many requests".into(), true);
    assert_eq!(classify_error_status(&err), STATUS_FAILED);
}

#[test]
fn keeps_non_external_service_errors_as_failed() {
    let err = AppError::InvalidParameter("unsupported share url".into());

    assert_eq!(classify_error_status(&err), STATUS_FAILED);
}
