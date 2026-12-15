use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;
use teloxide::types::{CallbackQuery, Message};
use wiremock::{
    Mock, MockServer, Request, Respond, ResponseTemplate,
    matchers::{method, path},
};

use super::*;
use crate::application::{
    delete_media::DeleteMediaService,
    library_locks::LibraryLockCoordinator,
    ports::{
        CommitLibraryFileInput, DriveFileUpsert, DriveRegistry, EpisodeSlotInput, FileStore,
        LibraryFileMetadataInput, LibraryGateway, LocalEntry, MediaItemUpsert,
        MediaLibraryRepository, NoopLibraryUpdateNotifier, RegisteredDrive,
    },
};
use crate::domain::{
    drive::DriveProviderKind, import::LibraryFile, library::LibraryFileRole, media::MediaType,
    share::FileHash,
};
use crate::error::AppResult;
use crate::infrastructure::{
    event::publisher::EventBusPublisher, event_bus::EventBus,
    repo::media_library::SeaOrmMediaLibraryRepository,
};
use crate::interface::cli::config::TelegramConfig;
use crate::interface::telegram::{
    BotRuntime, BotRuntimeArgs, TelegramDocumentStage, TelegramRuntimeHandle, handle_message,
};
use crate::migration::{Migrator, MigratorTrait};

#[derive(Clone, Default)]
struct FakeLibraryGateway {
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    list_calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeLibraryGateway {
    async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }
    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        unimplemented!()
    }
    async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
        unimplemented!()
    }
    async fn mkdir_library_dir(
        &self,
        _parent_dir_id: &str,
        _folder_name: &str,
    ) -> AppResult<String> {
        unimplemented!()
    }
    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        self.trashed.lock().unwrap().push(file_ids.to_vec());
        Ok(())
    }
    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        unimplemented!()
    }
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        unimplemented!()
    }
}

#[derive(Clone)]
struct FakeDriveRegistry(Vec<RegisteredDrive>);

impl DriveRegistry for FakeDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.0.clone()
    }
    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.0.iter().find(|d| d.drive_id == drive_id).cloned()
    }
}

#[derive(Clone, Default)]
struct RecordingFileStore {
    removed_dirs: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl FileStore for RecordingFileStore {
    async fn read_to_string_if_exists(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn metadata_len_if_exists(&self, _path: &str) -> AppResult<Option<u64>> {
        Ok(None)
    }
    async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn write(&self, _path: &str, _content: &[u8]) -> AppResult<()> {
        Ok(())
    }
    async fn read_dir(&self, _path: &str) -> AppResult<Vec<LocalEntry>> {
        Ok(Vec::new())
    }
    async fn remove_file(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_file_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_dirs.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

#[derive(Clone, Default)]
struct CapturedBotCalls {
    sent_messages: Arc<Mutex<Vec<serde_json::Value>>>,
    edited_messages: Arc<Mutex<Vec<serde_json::Value>>>,
    callback_answers: Arc<Mutex<Vec<serde_json::Value>>>,
}

async fn mount_telegram_api_mocks(server: &MockServer, token: &str) -> CapturedBotCalls {
    let calls = CapturedBotCalls::default();

    struct RecordAndReturnMessage(Arc<Mutex<Vec<serde_json::Value>>>);
    impl Respond for RecordAndReturnMessage {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            self.0.lock().unwrap().push(body.clone());
            let chat_id = body.get("chat_id").and_then(|v| v.as_i64()).unwrap_or(42);
            let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
            ResponseTemplate::new(200).set_body_json(json!({
                "ok": true,
                "result": {
                    "message_id": 500,
                    "date": 1_700_000_000,
                    "chat": { "id": chat_id, "type": "private" },
                    "text": text
                }
            }))
        }
    }

    struct RecordAndReturnTrue(Arc<Mutex<Vec<serde_json::Value>>>);
    impl Respond for RecordAndReturnTrue {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            self.0.lock().unwrap().push(body);
            ResponseTemplate::new(200).set_body_json(json!({
                "ok": true,
                "result": true
            }))
        }
    }

    Mock::given(method("POST"))
        .and(path(format!("/bot{token}/SendMessage")))
        .respond_with(RecordAndReturnMessage(calls.sent_messages.clone()))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path(format!("/bot{token}/EditMessageText")))
        .respond_with(RecordAndReturnMessage(calls.edited_messages.clone()))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path(format!("/bot{token}/AnswerCallbackQuery")))
        .respond_with(RecordAndReturnTrue(calls.callback_answers.clone()))
        .mount(server)
        .await;

    calls
}

async fn setup_runtime_with_seeded_tv() -> (
    MockServer,
    CapturedBotCalls,
    teloxide::Bot,
    BotRuntime,
    sea_orm::DatabaseConnection,
    FakeLibraryGateway,
    FakeLibraryGateway,
    RecordingFileStore,
    i64,
) {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();

    let repo = SeaOrmMediaLibraryRepository::new(db.clone());
    let ep1 = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "Breaking Bad".to_owned(),
                original_title: Some("Breaking Bad".to_owned()),
                year: Some("2008".to_owned()),
                category: Some("电视剧".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: "r-bb-1".to_owned(),
                parent_remote_file_id: None,
                file_name: "S01E01.mkv".to_owned(),
                remote_path:
                    "/MediaA/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv"
                        .to_owned(),
                is_dir: false,
                size: 100,
                hash: Some(FileHash::from_type_and_value("md5", "a1").unwrap()),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path:
                    "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv".to_owned(),
                file_name: "S01E01.mkv".to_owned(),
                extension: "mkv".to_owned(),
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    repo.commit_library_file_binding(&CommitLibraryFileInput {
        media_item: MediaItemUpsert {
            media_type: MediaType::Tv,
            tmdb_id: 1396,
            title: "Breaking Bad".to_owned(),
            original_title: Some("Breaking Bad".to_owned()),
            year: Some("2008".to_owned()),
            category: Some("电视剧".to_owned()),
            subcategory: Some("欧美".to_owned()),
            library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
        },
        episode: Some(EpisodeSlotInput {
            season_number: 1,
            season_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
            episode_number: 2,
            second_episode_number: None,
        }),
        drive_file: DriveFileUpsert {
            drive_id: "pan115-alt".to_owned(),
            remote_file_id: "r-bb-2".to_owned(),
            parent_remote_file_id: None,
            file_name: "S01E02.mkv".to_owned(),
            remote_path: "/MediaB/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv"
                .to_owned(),
            is_dir: false,
            size: 100,
            hash: Some(FileHash::from_type_and_value("sha1", "a2").unwrap()),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Video,
            subtitle_lang: None,
            logical_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv"
                .to_owned(),
            file_name: "S01E02.mkv".to_owned(),
            extension: "mkv".to_owned(),
            resolution: None,
            quality: None,
            video_codec: None,
            audio_codec: None,
            hdr: None,
            release_group: None,
        },
    })
    .await
    .unwrap();

    let server = MockServer::start().await;
    let token = "123456:delete_test_token";
    let calls = mount_telegram_api_mocks(&server, token).await;
    let tg_handle = TelegramRuntimeHandle::from_config(&TelegramConfig {
        bot_token: token.to_owned(),
        user_id: 42,
        api_url: Some(format!("{}/", server.uri())),
    })
    .unwrap();
    let bot = tg_handle.bot_for_origin(None).unwrap();

    let gw_a = FakeLibraryGateway::default();
    let gw_b = FakeLibraryGateway::default();
    let registry = FakeDriveRegistry(vec![
        RegisteredDrive {
            drive_id: "pan123-main".to_owned(),
            name: "主 123 盘".to_owned(),
            provider: DriveProviderKind::Pan123,
            priority: 100,
            remote_path: "/MediaA".to_owned(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(gw_a.clone()),
        },
        RegisteredDrive {
            drive_id: "pan115-alt".to_owned(),
            name: "备用 115".to_owned(),
            provider: DriveProviderKind::Pan115,
            priority: 90,
            remote_path: "/MediaB".to_owned(),
            capabilities: DriveProviderKind::Pan115.capabilities(),
            gateway: Arc::new(gw_b.clone()),
        },
    ]);
    let file_store = RecordingFileStore::default();
    let delete_service = DeleteMediaService::new(
        Arc::new(repo),
        Arc::new(registry),
        LibraryLockCoordinator::new(),
        Arc::new(file_store.clone()),
        "/local",
        Arc::new(NoopLibraryUpdateNotifier),
    );

    let event_bus = EventBus::new(db.clone());
    let runtime = BotRuntime::new(BotRuntimeArgs {
        telegram: tg_handle,
        notify_service: EventBusPublisher::new(event_bus.clone()),
        event_bus,
        document_stage: TelegramDocumentStage::new(std::env::temp_dir().join("bb-tg-delete-test")),
        delete_media_factory: Some(Arc::new(move || delete_service.clone())),
    });

    (
        server,
        calls,
        bot,
        runtime,
        db,
        gw_a,
        gw_b,
        file_store,
        ep1.record.media_item.id,
    )
}

fn user_text_message(user_id: i64, text: &str) -> Message {
    serde_json::from_value(json!({
        "message_id": 10,
        "date": 1_700_000_000,
        "chat": { "id": user_id, "type": "private" },
        "from": { "id": user_id, "is_bot": false, "first_name": "Operator" },
        "text": text
    }))
    .unwrap()
}

fn callback_query(user_id: i64, data: &str) -> CallbackQuery {
    serde_json::from_value(json!({
        "id": "cb-1",
        "from": { "id": user_id, "is_bot": false, "first_name": "Operator" },
        "chat_instance": "ci-1",
        "message": {
            "message_id": 500,
            "date": 1_700_000_000,
            "chat": { "id": 42, "type": "private" },
            "text": "candidate list"
        },
        "data": data
    }))
    .unwrap()
}

#[test]
fn parses_delete_command_and_callback_data_strictly() {
    assert_eq!(parse_delete_command("/delete"), Some(""));
    assert_eq!(
        parse_delete_command("  /delete  Inception  "),
        Some("Inception")
    );
    assert_eq!(parse_delete_command("/delete@my_bot bad"), Some("bad"));
    assert_eq!(parse_delete_command("/delete_media foo"), None);
    assert_eq!(parse_delete_command("/help"), None);
    assert_eq!(parse_delete_command("hello"), None);

    assert_eq!(
        parse_delete_callback_data("del:sel:42"),
        Some(DeleteCallbackAction::Select(42))
    );
    assert_eq!(
        parse_delete_callback_data("del:yes:42"),
        Some(DeleteCallbackAction::Confirm(42))
    );
    assert_eq!(
        parse_delete_callback_data("del:cancel"),
        Some(DeleteCallbackAction::Cancel)
    );
    assert_eq!(parse_delete_callback_data("del:sel:0"), None);
    assert_eq!(parse_delete_callback_data("other:1"), None);
}

#[tokio::test]
async fn delete_command_shows_usage_when_empty_and_ignores_unauthorized_user() {
    let (_server, calls, bot, runtime, _db, _gw_a, _gw_b, _fs, _tv_id) =
        setup_runtime_with_seeded_tv().await;

    handle_message(
        bot.clone(),
        runtime.clone(),
        user_text_message(999, "/delete Breaking"),
    )
    .await
    .unwrap();
    assert!(calls.sent_messages.lock().unwrap().is_empty());

    handle_message(bot, runtime, user_text_message(42, "/delete"))
        .await
        .unwrap();
    let sent = calls.sent_messages.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert!(sent[0]["text"].as_str().unwrap().contains("用法: /delete"));
}

#[tokio::test]
async fn delete_command_select_and_confirm_flow_deletes_multi_drive_media() {
    let (_server, calls, bot, runtime, db, gw_a, gw_b, file_store, tv_id) =
        setup_runtime_with_seeded_tv().await;

    // 1. Search with /delete Breaking -> returns candidate inline keyboard from SQLite (zero remote calls)
    handle_message(
        bot.clone(),
        runtime.clone(),
        user_text_message(42, "/delete Breaking"),
    )
    .await
    .unwrap();

    assert_eq!(gw_a.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(gw_b.list_calls.load(Ordering::SeqCst), 0);
    {
        let sent = calls.sent_messages.lock().unwrap();
        assert_eq!(sent.len(), 1);
        let keyboard = &sent[0]["reply_markup"]["inline_keyboard"];
        assert_eq!(keyboard[0][0]["callback_data"], format!("del:sel:{tv_id}"));
        let label = keyboard[0][0]["text"].as_str().unwrap();
        assert!(label.contains("Breaking Bad"));
        assert!(label.contains("备用 115"));
        assert!(label.contains("主 123 盘"));
        assert_eq!(keyboard[1][0]["callback_data"], "del:cancel");
    }

    // 2. Unauthorized callback user is rejected cleanly without touching DB or drives
    handle_delete_callback_query(
        bot.clone(),
        runtime.clone(),
        callback_query(999, &format!("del:yes:{tv_id}")),
    )
    .await
    .unwrap();
    {
        let answers = calls.callback_answers.lock().unwrap();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["text"], "未授权操作");
    }
    assert!(gw_a.trashed.lock().unwrap().is_empty());

    // 3. Authorized user taps candidate -> confirmation keyboard edited into message
    handle_delete_callback_query(
        bot.clone(),
        runtime.clone(),
        callback_query(42, &format!("del:sel:{tv_id}")),
    )
    .await
    .unwrap();
    {
        let edited = calls.edited_messages.lock().unwrap();
        assert_eq!(edited.len(), 1);
        let text = edited[0]["text"].as_str().unwrap();
        assert!(text.contains("Breaking Bad (2008)"));
        assert!(text.contains("关联文件: 2 个"));
        assert_eq!(
            edited[0]["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
            format!("del:yes:{tv_id}")
        );
    }

    // 4. Authorized user confirms -> multi-drive remote trash + SQLite deletion + local cleanup
    handle_delete_callback_query(
        bot,
        runtime,
        callback_query(42, &format!("del:yes:{tv_id}")),
    )
    .await
    .unwrap();

    assert_eq!(
        gw_a.trashed.lock().unwrap().as_slice(),
        &[vec!["r-bb-1".to_owned()]]
    );
    assert_eq!(
        gw_b.trashed.lock().unwrap().as_slice(),
        &[vec!["r-bb-2".to_owned()]]
    );
    assert_eq!(
        file_store.removed_dirs.lock().unwrap().as_slice(),
        &["/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned()]
    );
    let repo = SeaOrmMediaLibraryRepository::new(db);
    assert!(repo.list_media_items().await.unwrap().is_empty());

    let edited = calls.edited_messages.lock().unwrap();
    assert_eq!(edited.len(), 2);
    assert!(edited[1]["text"].as_str().unwrap().contains("已删除媒体"));
}

#[tokio::test]
async fn delete_callback_cancel_leaves_media_intact() {
    let (_server, calls, bot, runtime, db, gw_a, _gw_b, _fs, _tv_id) =
        setup_runtime_with_seeded_tv().await;

    handle_delete_callback_query(bot, runtime, callback_query(42, "del:cancel"))
        .await
        .unwrap();

    assert!(gw_a.trashed.lock().unwrap().is_empty());
    let repo = SeaOrmMediaLibraryRepository::new(db);
    assert_eq!(repo.list_media_items().await.unwrap().len(), 1);
    let edited = calls.edited_messages.lock().unwrap();
    assert_eq!(edited[0]["text"], "已取消删除");
}
