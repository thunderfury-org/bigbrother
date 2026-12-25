use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::common::*;

#[tokio::test]
async fn full_server_http_delete_uses_media_db_trashes_multi_drive_and_notifies_emby() {
    use std::sync::{Arc, Mutex};
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{body_json, header, method, path, query_param_is_missing},
    };

    use bigbrother_application::ports::{
        CommitLibraryFileInput, DriveDirInput, DriveFileUpsert, LibraryFileMetadataInput,
        MediaItemUpsert, MediaLibraryRepository,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType, share::FileHash};
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

    let data_dir = TempServerDataDir::new();
    let local_dir = data_dir.path().join("local");
    fs::create_dir_all(&local_dir).unwrap();
    let auth_a = MockServer::start().await;
    let auth_b = MockServer::start().await;
    let open_api = MockServer::start().await;
    let emby_mock = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "主盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/MediaA"
    username: "alice"
    password: "pw"
    auth_server_base_url: "{}"
  - id: "pan123-b"
    name: "副盘 B"
    provider: pan123
    enabled: true
    priority: 90
    remote_path: "/MediaB"
    username: "bob"
    password: "pw"
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
  emby:
    server_url: "{}"
    api_key: "emby-key"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby-media"
"#,
        auth_a.uri(),
        auth_b.uri(),
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    mount_pan123_oauth_flow(
        &auth_a,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-a",
            expected_username: "alice",
            access_token: "token-a",
            refresh_token: "rt-a",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;
    mount_pan123_oauth_flow(
        &auth_b,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-b",
            expected_username: "bob",
            access_token: "token-b",
            refresh_token: "rt-b",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;

    let trashed_a: Arc<Mutex<Vec<Vec<i64>>>> = Arc::new(Mutex::new(Vec::new()));
    let trashed_b: Arc<Mutex<Vec<Vec<i64>>>> = Arc::new(Mutex::new(Vec::new()));
    let list_calls_during_browse = Arc::new(AtomicUsize::new(0));

    struct TrashRecorder {
        log: Arc<Mutex<Vec<Vec<i64>>>>,
    }
    impl Respond for TrashRecorder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let ids = body["fileIDs"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect())
                .unwrap_or_default();
            self.log.lock().unwrap().push(ids);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": null
            }))
        }
    }

    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(TrashRecorder {
            log: trashed_a.clone(),
        })
        .mount(&open_api)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(TrashRecorder {
            log: trashed_b.clone(),
        })
        .mount(&open_api)
        .await;

    struct ListCounter(Arc<AtomicUsize>);
    impl Respond for ListCounter {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": [] }
            }))
        }
    }

    // Never permit remote search (`searchData`), and record any non-search list calls.
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(ListCounter(list_calls_during_browse.clone()))
        .mount(&open_api)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(header("X-Emby-Token", "emby-key"))
        .and(body_json(serde_json::json!({
            "Updates": [{
                "Path": "/emby-media/电影/欧美/Inception (2010) {tmdb-27205}",
                "UpdateType": "Deleted"
            }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // Seed Media Library SQLite DB and local .strm/subtitle files after server migrations ran.
    let db = bigbrother::connect_db(data_dir.path().join("db").to_str().unwrap())
        .await
        .unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db.clone());
    let movie_vid = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: Some("Inception".to_owned()),
                year: Some("2010".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-a".to_owned(),
                remote_file_id: "101".to_owned(),
                parent_remote_file_id: Some("100".to_owned()),
                file_name: "Inception (2010) {tmdb-27205}.mkv".to_owned(),
                remote_path:
                    "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv"
                        .to_owned(),
                is_dir: false,
                size: 1024,
                hash: Some(FileHash::from_type_and_value("md5", "aa").unwrap()),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path:
                    "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv"
                        .to_owned(),
                file_name: "Inception (2010) {tmdb-27205}.mkv".to_owned(),
                extension: "mkv".to_owned(),
                resolution: Some("1080p".to_owned()),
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
            media_type: MediaType::Movie,
            tmdb_id: 27205,
            title: "Inception".to_owned(),
            original_title: Some("Inception".to_owned()),
            year: Some("2010".to_owned()),
            category: Some("电影".to_owned()),
            subcategory: Some("欧美".to_owned()),
            library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
        },
        episode: None,
        drive_file: DriveFileUpsert {
            drive_id: "pan123-b".to_owned(),
            remote_file_id: "202".to_owned(),
            parent_remote_file_id: Some("200".to_owned()),
            file_name: "Inception (2010) {tmdb-27205}.zh.ass".to_owned(),
            remote_path:
                "/MediaB/电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.zh.ass"
                    .to_owned(),
            is_dir: false,
            size: 128,
            hash: Some(FileHash::from_type_and_value("md5", "bb").unwrap()),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Subtitle,
            subtitle_lang: Some("zh".to_owned()),
            logical_rel_path:
                "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.zh.ass"
                    .to_owned(),
            file_name: "Inception (2010) {tmdb-27205}.zh.ass".to_owned(),
            extension: "ass".to_owned(),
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
    repo.upsert_drive_dirs(
        "pan123-a",
        &[DriveDirInput {
            remote_file_id: "100".to_owned(),
            parent_remote_file_id: Some("10".to_owned()),
            file_name: "Inception (2010) {tmdb-27205}".to_owned(),
            remote_path: "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
        }],
    )
    .await
    .unwrap();

    let media_local_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&media_local_dir).unwrap();
    let local_strm = media_local_dir.join("Inception (2010) {tmdb-27205}.strm");
    let local_sub = media_local_dir.join("Inception (2010) {tmdb-27205}.zh.ass");
    fs::write(&local_strm, "http://127.0.0.1/strm/101").unwrap();
    fs::write(&local_sub, "[Script Info]").unwrap();

    // 1. Browse & Search read purely from SQLite DB with drive badges (zero Pan123 requests)
    let browse_root: serde_json::Value = client
        .get(format!("{console_base}/api/media-dirs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(browse_root["items"][0]["dir_id"], "电影");
    assert_eq!(browse_root["items"][0]["deletable"], false);
    assert_eq!(
        browse_root["items"][0]["drive_ids"],
        serde_json::json!(["pan123-a", "pan123-b"])
    );

    let search_resp: serde_json::Value = client
        .get(format!("{console_base}/api/media-dirs?q=Inception"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let item = &search_resp["items"][0];
    let media_item_id = movie_vid.record.media_item.id;
    assert_eq!(item["dir_id"], media_item_id.to_string());
    assert_eq!(item["media_item_id"], media_item_id);
    assert_eq!(item["media_type"], "movie");
    assert_eq!(item["tmdb_id"], 27205);
    assert_eq!(item["library_file_count"], 2);
    assert_eq!(
        item["drive_ids"],
        serde_json::json!(["pan123-a", "pan123-b"])
    );
    assert_eq!(item["drives"][0]["drive_name"], "主盘 A");
    assert_eq!(item["drives"][1]["drive_name"], "副盘 B");
    assert_eq!(list_calls_during_browse.load(Ordering::SeqCst), 0);

    // 2. Delete executes multi-drive remote trash, DB deletion, local cleanup, and Emby notification
    let del_resp = client
        .post(format!("{console_base}/api/media-dirs/delete"))
        .json(&serde_json::json!({
            "items": [{
                "dir_id": media_item_id.to_string(),
                "relative_path": "电影/欧美/Inception (2010) {tmdb-27205}"
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), reqwest::StatusCode::NO_CONTENT);

    assert_eq!(
        trashed_a.lock().unwrap().as_slice(),
        &[vec![101], vec![100]]
    );
    assert_eq!(trashed_b.lock().unwrap().as_slice(), &[vec![202]]);
    assert!(!local_strm.exists());
    assert!(!local_sub.exists());
    assert!(!media_local_dir.exists());
    assert!(repo.list_media_items().await.unwrap().is_empty());

    let after_del: serde_json::Value = client
        .get(format!("{console_base}/api/media-dirs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_del["items"].as_array().unwrap().len(), 0);

    auth_a.verify().await;
    auth_b.verify().await;
    emby_mock.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_media_server_db_first_playback_routes_to_bound_drive_and_returns_404_when_missing() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

    let open_api = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "Pan123 A"
    provider: pan123
    enabled: true
    priority: 20
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "Pan123 B"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
"#,
        data_dir.path().join("local").display()
    ));

    let media_file_id = seed_pan123_library_file(
        &data_dir.path().join("db"),
        "pan123-b",
        "777",
        "Dune",
        438631,
    )
    .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "777"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.b.example/777.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let (_client, _console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let hit = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Movies/Dune/Dune.mkv?media_file_id={media_file_id}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(hit.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        hit.headers().get("location").unwrap().to_str().unwrap(),
        "https://cdn.b.example/777.mkv"
    );

    let missing = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Movies/Missing/Missing.mkv?media_file_id=999999"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);

    let invalid = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Movies/Invalid.mkv?media_file_id=0"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), reqwest::StatusCode::BAD_REQUEST);

    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_media_server_legacy_file_id_grace_fallback_then_404_when_inventory_populated() {
    use bigbrother_application::ports::{DriveFileUpsert, MediaLibraryRepo};
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

    let open_api = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "Pan123 A"
    provider: pan123
    enabled: true
    priority: 20
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "Pan123 B"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
"#,
        data_dir.path().join("local").display()
    ));

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "555"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.legacy.example/555.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "888"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.populated.example/888.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let (_client, _console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1. Before any Pan123 drive_file rows exist in SQLite: grace fallback resolves on primary Pan123 drive.
    let pre_sync = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Legacy/OldMovie.mkv?file_id=555"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(pre_sync.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        pre_sync
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.legacy.example/555.mkv"
    );

    // 2. Populate Pan123 inventory in SQLite for pan123-a (`remote_file_id = "888"` only).
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    repo.reconcile_drive_inventory(
        "pan123-a",
        &[DriveFileUpsert {
            drive_id: "pan123-a".to_owned(),
            remote_file_id: "888".to_owned(),
            parent_remote_file_id: Some("0".to_owned()),
            file_name: "Synced.mkv".to_owned(),
            remote_path: "/lib-a/Synced.mkv".to_owned(),
            is_dir: false,
            size: 2_048,
            hash: None,
            provider_meta_json: None,
        }],
        1,
    )
    .await
    .unwrap();

    let present = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Synced.mkv?file_id=888"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(present.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        present.headers().get("location").unwrap().to_str().unwrap(),
        "https://cdn.populated.example/888.mkv"
    );

    // 3. Unknown legacy file_id returns 404 immediately once inventory is populated.
    let absent = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Missing.mkv?file_id=556"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(absent.status(), reqwest::StatusCode::NOT_FOUND);

    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_emby_proxy_rewrites_and_shares_singleflight_with_media_server() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");

    let open_api = MockServer::start().await;
    let emby_upstream = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let emby_proxy_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "Pan123 A"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    advertise_base_url: "http://bb.example:3100"
    strm_path_prefix: "/d"
  emby:
    server_url: "{}"
    api_key: "emby-secret"
    proxy:
      enable: true
      host: "127.0.0.1"
      port: {emby_proxy_port}
"#,
        data_dir.path().join("local").display(),
        emby_upstream.uri()
    ));

    let media_file_id =
        seed_pan123_library_file(&data_dir.path().join("db"), "pan123-a", "909", "Hero", 550).await;

    let local_strm =
        format!("http://bb.example:3100/d/Movies/Hero/Hero.mkv?media_file_id={media_file_id}");
    let legacy_strm = "http://bb.example:3100/d/Legacy/Old.mkv?file_id=910";

    Mock::given(method("POST"))
        .and(path("/emby/Items/42/PlaybackInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaSources": [
                {
                    "Id": "ms-local",
                    "Path": local_strm,
                    "SupportsDirectPlay": false,
                    "SupportsDirectStream": false,
                    "SupportsTranscoding": true,
                    "TranscodingUrl": "http://emby.example/transcode",
                    "TranscodeReasons": ["ContainerNotSupported"]
                },
                {
                    "Id": "ms-legacy",
                    "Path": legacy_strm,
                    "SupportsDirectPlay": false,
                    "SupportsDirectStream": false,
                    "SupportsTranscoding": true
                }
            ]
        })))
        .expect(1)
        .mount(&emby_upstream)
        .await;

    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "42"))
        .and(query_param("api_key", "emby-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "Id": "42",
                "Path": local_strm,
                "MediaSources": [{
                    "Id": "ms-local",
                    "Path": local_strm
                }]
            }]
        })))
        .expect(1)
        .mount(&emby_upstream)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "909"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(150))
                .set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": { "downloadUrl": "https://cdn.shared.example/909.mkv" }
                })),
        )
        .expect(1)
        .mount(&open_api)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;
    wait_for_tcp_ready(&format!("127.0.0.1:{emby_proxy_port}")).await;

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1. PlaybackInfo rewrite handles both `?media_file_id=` and legacy `?file_id=`
    let pb_resp = no_redirect
        .post(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Items/42/PlaybackInfo"
        ))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(pb_resp.status(), reqwest::StatusCode::OK);
    let pb_json: serde_json::Value = pb_resp.json().await.unwrap();
    assert_eq!(pb_json["MediaSources"][0]["SupportsDirectPlay"], true);
    assert_eq!(pb_json["MediaSources"][0]["SupportsDirectStream"], true);
    assert_eq!(pb_json["MediaSources"][0]["SupportsTranscoding"], false);
    assert!(pb_json["MediaSources"][0].get("TranscodingUrl").is_none());
    assert!(pb_json["MediaSources"][0].get("TranscodeReasons").is_none());
    assert_eq!(
        pb_json["MediaSources"][0]["DirectStreamUrl"],
        "/Videos/42/stream?MediaSourceId=ms-local&Static=true"
    );
    assert_eq!(pb_json["MediaSources"][1]["SupportsDirectPlay"], true);
    assert_eq!(
        pb_json["MediaSources"][1]["DirectStreamUrl"],
        "/Videos/42/stream?MediaSourceId=ms-legacy&Static=true"
    );

    // 2. Concurrent stream hits on emby_proxy and media_server coalesce via shared singleflight
    let emby_stream_fut = no_redirect
        .get(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Videos/42/stream?MediaSourceId=ms-local"
        ))
        .send();
    let media_stream_fut = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/d/Movies/Hero/Hero.mkv?media_file_id={media_file_id}"
        ))
        .send();

    let (emby_res, media_res) = tokio::join!(emby_stream_fut, media_stream_fut);
    let emby_res = emby_res.unwrap();
    let media_res = media_res.unwrap();

    assert_eq!(emby_res.status(), reqwest::StatusCode::FOUND);
    assert_eq!(media_res.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        emby_res
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.shared.example/909.mkv"
    );
    assert_eq!(
        media_res
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.shared.example/909.mkv"
    );

    emby_upstream.verify().await;
    open_api.verify().await;

    // 3. Hot-reloading media.emby.{server_url, api_key} updates running emby_proxy upstream with no restart pending
    let emby_upstream_v2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/emby/Items/42/PlaybackInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaSources": [
                {
                    "Id": "ms-local",
                    "Path": local_strm,
                    "SupportsDirectPlay": false,
                    "SupportsDirectStream": false,
                    "SupportsTranscoding": true
                }
            ]
        })))
        .expect(1)
        .mount(&emby_upstream_v2)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "42"))
        .and(query_param("api_key", "emby-secret-v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "Id": "42",
                "Path": local_strm,
                "MediaSources": [{
                    "Id": "ms-local",
                    "Path": local_strm
                }]
            }]
        })))
        .expect(1)
        .mount(&emby_upstream_v2)
        .await;

    let reload_resp = client
        .put(format!("{console_base}/api/config/media.emby"))
        .json(&serde_json::json!({
            "server_url": emby_upstream_v2.uri(),
            "api_key": { "action": "set", "value": "emby-secret-v2" },
            "notify": {
                "enable": false,
                "path_mapping": { "local_prefix": "", "emby_prefix": "" }
            },
            "proxy": {
                "enable": true,
                "host": "127.0.0.1",
                "port": emby_proxy_port
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reload_resp.status(), reqwest::StatusCode::OK);
    let reload_json: serde_json::Value = reload_resp.json().await.unwrap();
    assert_eq!(
        reload_json["pending_restart_sections"],
        serde_json::json!([])
    );

    let pb_v2 = no_redirect
        .post(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Items/42/PlaybackInfo"
        ))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(pb_v2.status(), reqwest::StatusCode::OK);
    let stream_v2 = no_redirect
        .get(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Videos/42/stream?MediaSourceId=ms-local"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(stream_v2.status(), reqwest::StatusCode::FOUND);
    emby_upstream_v2.verify().await;

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_multi_drive_library_sync_reconciles_conflicts_legacy_strm_and_remote_deletes() {
    use std::sync::atomic::AtomicBool;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path, query_param, query_param_is_missing},
    };

    use bigbrother_application::ports::MediaLibraryRepository;
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

    let open_api = MockServer::start().await;
    let subtitle_cdn = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "主盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "备份盘 B"
    provider: pan123
    enabled: true
    priority: 50
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Seed legacy ?file_id= .strm before initial multi-drive sync
    let inception_dir = local_dir.join("电影/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&inception_dir).unwrap();
    let inception_strm = inception_dir.join("Inception.2010.strm");
    fs::write(
        &inception_strm,
        format!(
            "http://127.0.0.1:{media_port}/strm/lib-a/电影/Inception (2010) {{tmdb-27205}}/Inception.2010.mkv?file_id=1001"
        ),
    )
    .unwrap();

    // Never call remote trash during library sync
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&open_api)
        .await;

    let include_interstellar = Arc::new(AtomicBool::new(true));

    struct DriveAResponder;
    impl Respond for DriveAResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = match parent.as_str() {
                "0" => vec![serde_json::json!({
                    "fileId": 10, "filename": "lib-a", "type": 1, "size": 0, "etag": "ea0", "parentFileId": 0, "trashed": 0
                })],
                "10" => vec![serde_json::json!({
                    "fileId": 11, "filename": "电影", "type": 1, "size": 0, "etag": "ea1", "parentFileId": 10, "trashed": 0
                })],
                "11" => vec![serde_json::json!({
                    "fileId": 12, "filename": "Inception (2010) {tmdb-27205}", "type": 1, "size": 0, "etag": "ea2", "parentFileId": 11, "trashed": 0
                })],
                "12" => vec![
                    serde_json::json!({
                        "fileId": 1001, "filename": "Inception.2010.mkv", "type": 0, "size": 1000, "etag": "ea1001", "parentFileId": 12, "trashed": 0
                    }),
                    serde_json::json!({
                        "fileId": 1002, "filename": "Inception.2010.zh.srt", "type": 0, "size": 11, "etag": "ea1002", "parentFileId": 12, "trashed": 0
                    }),
                ],
                _ => Vec::new(),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    struct DriveBResponder {
        include_interstellar: Arc<AtomicBool>,
    }
    impl Respond for DriveBResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = match parent.as_str() {
                "0" => vec![serde_json::json!({
                    "fileId": 20, "filename": "lib-b", "type": 1, "size": 0, "etag": "eb0", "parentFileId": 0, "trashed": 0
                })],
                "20" => vec![serde_json::json!({
                    "fileId": 21, "filename": "电影", "type": 1, "size": 0, "etag": "eb1", "parentFileId": 20, "trashed": 0
                })],
                "21" => {
                    let mut dirs = vec![serde_json::json!({
                        "fileId": 22, "filename": "Inception (2010) {tmdb-27205}", "type": 1, "size": 0, "etag": "eb2", "parentFileId": 21, "trashed": 0
                    })];
                    if self.include_interstellar.load(Ordering::SeqCst) {
                        dirs.push(serde_json::json!({
                            "fileId": 23, "filename": "Interstellar (2014) {tmdb-157336}", "type": 1, "size": 0, "etag": "eb3", "parentFileId": 21, "trashed": 0
                        }));
                    }
                    dirs
                }
                "22" => vec![serde_json::json!({
                    "fileId": 2001, "filename": "Inception.2010.mkv", "type": 0, "size": 5000, "etag": "eb2001", "parentFileId": 22, "trashed": 0
                })],
                "23" if self.include_interstellar.load(Ordering::SeqCst) => {
                    vec![serde_json::json!({
                        "fileId": 2002, "filename": "Interstellar.2014.mkv", "type": 0, "size": 2000, "etag": "eb2002", "parentFileId": 23, "trashed": 0
                    })]
                }
                _ => Vec::new(),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(DriveAResponder)
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(DriveBResponder {
            include_interstellar: include_interstellar.clone(),
        })
        .mount(&open_api)
        .await;

    // Subtitle download flow from pan123-a (fileId 1002)
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "1002"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": format!("{}/subtitles/1002.srt", subtitle_cdn.uri()) }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/subtitles/1002.srt"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1\n00:00:01\n"))
        .expect(1)
        .mount(&subtitle_cdn)
        .await;

    // Playback download_info routes to pan123-b (fileId 2001, larger file winner)
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "2001"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.b.example/2001.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let emby_batches: Arc<std::sync::Mutex<Vec<Vec<serde_json::Value>>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(header("X-Emby-Token", "emby-k"))
        .respond_with({
            let emby_batches = emby_batches.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let updates = body["Updates"].as_array().cloned().unwrap_or_default();
                emby_batches.lock().unwrap().push(updates);
                ResponseTemplate::new(204)
            }
        })
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    // 1. Full multi-drive sync reconciles all enabled drives and resolves cross-drive conflicts
    let start_all = client
        .post(format!("{console_base}/api/library/sync"))
        .send()
        .await
        .unwrap();
    assert_eq!(start_all.status(), reqwest::StatusCode::ACCEPTED);

    let full_report = loop {
        let json: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if json["status"] == "succeeded" {
            break json;
        }
        assert_ne!(json["status"], "failed", "sync failed: {json}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    assert!(full_report["target_drive_id"].is_null());
    assert_eq!(full_report["conflict_count"], 1);
    assert_eq!(full_report["conflicts"][0]["tmdb_id"], 27205);
    assert_eq!(full_report["conflicts"][0]["winner_drive_id"], "pan123-b");
    assert_eq!(full_report["conflicts"][0]["winner_size"], 5000);
    assert_eq!(full_report["drives"].as_array().unwrap().len(), 2);
    assert_eq!(full_report["drives"][0]["status"], "succeeded");
    assert_eq!(full_report["drives"][1]["status"], "succeeded");

    // Legacy ?file_id= .strm rewritten to ?media_file_id=<id> and plays via winner drive pan123-b
    let rewritten_url = fs::read_to_string(&inception_strm).unwrap();
    assert!(
        rewritten_url.contains("?media_file_id="),
        "expected ?media_file_id= rewrite, got: {rewritten_url}"
    );
    assert!(!rewritten_url.contains("file_id=1001"));

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let play_resp = no_redirect.get(&rewritten_url).send().await.unwrap();
    assert_eq!(play_resp.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        play_resp
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.b.example/2001.mkv"
    );

    // Subtitle downloaded from pan123-a and Interstellar .strm created from pan123-b
    assert_eq!(
        fs::read_to_string(inception_dir.join("Inception.2010.zh.srt")).unwrap(),
        "1\n00:00:01\n"
    );
    let interstellar_strm =
        local_dir.join("电影/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm");
    assert!(interstellar_strm.exists());

    // 2. Targeted drive sync on pan123-b removes deleted Interstellar without touching pan123-a
    include_interstellar.store(false, Ordering::SeqCst);
    let start_b = client
        .post(format!("{console_base}/api/library/sync"))
        .json(&serde_json::json!({ "drive_id": "pan123-b" }))
        .send()
        .await
        .unwrap();
    assert_eq!(start_b.status(), reqwest::StatusCode::ACCEPTED);

    let b_report = loop {
        let json: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if json["status"] == "succeeded" && json["target_drive_id"] == "pan123-b" {
            break json;
        }
        assert_ne!(json["status"], "failed", "targeted sync failed: {json}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    let drives = b_report["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 2);
    assert!(
        drives
            .iter()
            .any(|d| d["drive_id"] == "pan123-a" && d["status"] == "succeeded")
    );
    let drive_b = drives
        .iter()
        .find(|d| d["drive_id"] == "pan123-b")
        .expect("pan123-b should be included in persistent drive sync status");
    assert_eq!(drive_b["status"], "succeeded");
    assert!(!interstellar_strm.exists());
    assert!(inception_dir.join("Inception.2010.zh.srt").exists());

    // DB retains pan123-a's 2 media drive_files (video + sub) plus pan123-b's Inception (Interstellar pruned)
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);
    assert_eq!(
        repo.list_drive_files_by_drive("pan123-a")
            .await
            .unwrap()
            .iter()
            .filter(|f| !f.is_dir)
            .count(),
        2
    );
    assert_eq!(
        repo.list_drive_files_by_drive("pan123-b")
            .await
            .unwrap()
            .iter()
            .filter(|f| !f.is_dir)
            .count(),
        1
    );

    {
        let batches = emby_batches.lock().unwrap();
        assert_eq!(batches.len(), 2);
        assert!(batches[1].iter().any(|u| {
            u["UpdateType"] == "Deleted"
                && u["Path"]
                    == "/emby/电影/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm"
        }));
    }

    subtitle_cdn.verify().await;
    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_multi_drive_import_routing_priority_db_dedup_and_local_id_playback() {
    use std::sync::atomic::AtomicI64;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{header, method, path, query_param, query_param_is_missing},
    };

    use bigbrother_application::ports::{
        FileIndexRecordInput, FileIndexRepository, MediaLibraryRepository,
    };
    use bigbrother_domain::media::MediaType;
    use bigbrother_infra::repo::{
        file_index::SeaOrmFileIndexRepository, media_library::SeaOrmMediaLibraryRepository,
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-high", "token-high");
    seed_valid_pan123_token(&data_dir, "pan123-low", "token-low");

    let open_api = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
metadata:
  tmdb:
    api_key: "tmdb-k"
drives:
  - id: "pan123-disabled"
    name: "禁用盘"
    provider: pan123
    enabled: false
    priority: 999
    remote_path: "/lib-disabled"
    username: "off"
    password: "pw"
  - id: "pan123-high"
    name: "高优先级盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-high"
    username: "alice"
    password: "pw"
  - id: "pan123-low"
    name: "低优先级盘"
    provider: pan123
    enabled: true
    priority: 50
    remote_path: "/lib-low"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Share responses: m1 (2000), equal (2000), smaller (1500)
    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(|req: &Request| {
            let key = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "ShareKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let (size, etag) = match key.as_str() {
                "m1" => (2000u64, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
                "equal" => (2000u64, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
                "smaller" => (1500u64, "cccccccccccccccccccccccccccccccc"),
                _ => (1000u64, "dddddddddddddddddddddddddddddddd"),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": {
                    "Next": "-1",
                    "InfoList": [{
                        "fileId": 100,
                        "filename": "Inception.2010.mkv",
                        "type": 0,
                        "size": size,
                        "etag": etag,
                        "parentFileId": 0,
                        "trashed": 0
                    }]
                }
            }))
        })
        .mount(&open_api)
        .await;

    // TMDB mocks for Inception (27205) and Interstellar (157336)
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Inception"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 27205, "title": "Inception", "original_title": "Inception", "release_date": "2010-07-16"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/27205"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 27205,
            "title": "Inception",
            "origin_country": ["US"],
            "release_date": "2010-07-16"
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Interstellar"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 157336, "title": "Interstellar", "original_title": "Interstellar", "release_date": "2014-11-05"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/157336"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 157336,
            "title": "Interstellar",
            "origin_country": ["US"],
            "release_date": "2014-11-05"
        })))
        .mount(&tmdb_mock)
        .await;

    let high_list_calls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with({
            let high_list_calls = high_list_calls.clone();
            move |_req: &Request| {
                high_list_calls.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": { "lastFileId": -1, "fileList": [] }
                }))
            }
        })
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .mount(&open_api)
        .await;

    let next_dir_id = Arc::new(AtomicI64::new(5000));
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(move |_req: &Request| {
            let id = next_dir_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "dirID": id }
            }))
        })
        .mount(&open_api)
        .await;

    // Share-link MD5 upload routes ONLY to pan123-high
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": true, "fileID": 9101 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&open_api)
        .await;

    // Hash-only SHA1 import tries pan123-high first, misses rapid upload (Reuse: false), and falls back to pan123-low
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/sha1_reuse"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": false }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/sha1_reuse"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": true, "fileID": 9201 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "9101"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.high.example/9101.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "9201"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.low.example/9201.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let emby_updates = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .respond_with({
            let emby_updates = emby_updates.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if let Some(arr) = body["Updates"].as_array() {
                    emby_updates.lock().unwrap().extend(arr.clone());
                }
                ResponseTemplate::new(204)
            }
        })
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    // 1. Share import routes to highest-priority enabled drive pan123-high
    let r1 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/m1?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::OK);
    let list_calls_after_m1 = high_list_calls.load(Ordering::SeqCst);
    assert!(list_calls_after_m1 > 0);

    // 2. DB-first dedup: equal & smaller sizes skip with ZERO remote directory-listing calls
    for key in ["equal", "smaller"] {
        let r = client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({
                "url": format!("https://www.123684.com/s/{key}?pwd=123")
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
    }
    assert_eq!(
        high_list_calls.load(Ordering::SeqCst),
        list_calls_after_m1,
        "DB-first dedup must make zero remote directory-listing calls"
    );

    // 3. Hash-only (File Index) SHA1 import routes pan123-high -> falls back to pan123-low
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let file_index_repo = SeaOrmFileIndexRepository::new(db.clone());
    file_index_repo
        .record_files(&[FileIndexRecordInput {
            size: 3000,
            hash_type: "sha1".to_owned(),
            hash_value: "1111111111111111111111111111111111111111".to_owned(),
            file_name: "Interstellar.2014.mkv".to_owned(),
            file_path: "/Movies".to_owned(),
            description: Some("Interstellar 2014".to_owned()),
        }])
        .await
        .unwrap();
    let search_json: serde_json::Value = client
        .get(format!("{console_base}/api/files?q=Interstellar"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let indexed_id = search_json["items"][0]["id"].as_i64().unwrap();
    let file_import_resp = client
        .post(format!("{console_base}/api/files/import"))
        .json(&serde_json::json!({ "ids": [indexed_id] }))
        .send()
        .await
        .unwrap();
    assert_eq!(file_import_resp.status(), reqwest::StatusCode::OK);

    // Verify DB bindings, .strm ?media_file_id= URLs, Emby Created updates, and HTTP playback
    let lib_repo = SeaOrmMediaLibraryRepository::new(db);
    let inc_records = lib_repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(inc_records.len(), 1);
    assert_eq!(inc_records[0].drive_file.drive_id, "pan123-high");
    assert_eq!(inc_records[0].drive_file.remote_file_id, "9101");

    let int_records = lib_repo
        .find_media_library_files(MediaType::Movie, 157336, None, None)
        .await
        .unwrap();
    assert_eq!(int_records.len(), 1);
    assert_eq!(int_records[0].drive_file.drive_id, "pan123-low");
    assert_eq!(int_records[0].drive_file.remote_file_id, "9201");

    let inc_strm = fs::read_to_string(
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm"),
    )
    .unwrap();
    let int_strm = fs::read_to_string(
        local_dir.join("电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm"),
    )
    .unwrap();
    assert!(
        inc_strm.contains(&format!(
            "?media_file_id={}",
            inc_records[0].library_file.id
        )),
        "expected ?media_file_id in Inception .strm: {inc_strm}"
    );
    assert!(
        int_strm.contains(&format!(
            "?media_file_id={}",
            int_records[0].library_file.id
        )),
        "expected ?media_file_id in Interstellar .strm: {int_strm}"
    );

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let play_inc = no_redirect.get(&inc_strm).send().await.unwrap();
    assert_eq!(play_inc.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        play_inc
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.high.example/9101.mkv"
    );
    let play_int = no_redirect.get(&int_strm).send().await.unwrap();
    assert_eq!(play_int.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        play_int
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.low.example/9201.mkv"
    );

    {
        let updates = emby_updates.lock().unwrap();
        assert!(updates.iter().any(|u| {
            u["UpdateType"] == "Created"
                && u["Path"] == "/emby/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm"
        }));
        assert!(updates.iter().any(|u| {
            u["UpdateType"] == "Created"
                && u["Path"]
                    == "/emby/电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm"
        }));
    }

    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_import_stale_parent_dir_heals_cache_and_retries_once() {
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{body_partial_json, header, method, path, query_param},
    };

    use bigbrother_application::ports::{DriveDirInput, MediaLibraryRepository};
    use bigbrother_domain::media::MediaType;
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");

    let open_api = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
metadata:
  tmdb:
    api_key: "tmdb-k"
drives:
  - id: "pan123-a"
    name: "主盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Pre-seed stale cached dir id 999 in SQLite before starting server
    let stale_remote_dir = "/lib-a/电影/欧美/Interstellar (2014) {tmdb-157336}";
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let seed_db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let seed_repo = SeaOrmMediaLibraryRepository::new(seed_db.clone());
    seed_repo
        .upsert_drive_dirs(
            "pan123-a",
            &[DriveDirInput {
                remote_file_id: "999".to_owned(),
                parent_remote_file_id: None,
                file_name: "Interstellar (2014) {tmdb-157336}".to_owned(),
                remote_path: stale_remote_dir.to_owned(),
            }],
        )
        .await
        .unwrap();
    drop(seed_repo);
    let _ = seed_db.close().await;

    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "Next": "-1",
                "InfoList": [{
                    "fileId": 55,
                    "filename": "Interstellar.2014.mkv",
                    "type": 0,
                    "size": 4096,
                    "etag": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                    "parentFileId": 0,
                    "trashed": 0
                }]
            }
        })))
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Interstellar"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 157336, "title": "Interstellar", "original_title": "Interstellar", "release_date": "2014-11-05"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/157336"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 157336,
            "title": "Interstellar",
            "origin_country": ["US"],
            "release_date": "2014-11-05"
        })))
        .mount(&tmdb_mock)
        .await;

    // 1. Upload to stale dir 999 returns pan123 code 5066 (AppError::NotFound)
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(
            serde_json::json!({ "parentFileID": 999 }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 5066,
            "message": "parent dir deleted",
            "data": null
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    // 2. Healing ensures directory chain -> returns fresh dirID 7001
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    {"fileId": 10, "filename": "lib-a", "type": 1, "size": 0, "etag": "e10", "parentFileId": 0, "trashed": 0}
                ]
            }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    {"fileId": 11, "filename": "电影", "type": 1, "size": 0, "etag": "e11", "parentFileId": 10, "trashed": 0}
                ]
            }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "11"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    {"fileId": 12, "filename": "欧美", "type": 1, "size": 0, "etag": "e12", "parentFileId": 11, "trashed": 0}
                ]
            }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "12"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(|req: &Request| {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["parentID"], 12);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "dirID": 7001 }
            }))
        })
        .expect(1)
        .mount(&open_api)
        .await;

    // 3. Single retry against fresh dirID 7001 succeeds with fileID 8002
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(
            serde_json::json!({ "parentFileID": 7001 }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": true, "fileID": 8002 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    let resp = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/stale1?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);

    let db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);
    assert_eq!(
        repo.resolve_drive_dir_id("pan123-a", stale_remote_dir)
            .await
            .unwrap()
            .as_deref(),
        Some("7001")
    );
    let records = repo
        .find_media_library_files(MediaType::Movie, 157336, None, None)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].drive_file.remote_file_id, "8002");

    let strm_path =
        local_dir.join("电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm");
    assert!(
        fs::read_to_string(&strm_path)
            .unwrap()
            .contains(&format!("?media_file_id={}", records[0].library_file.id))
    );

    emby_mock.verify().await;
    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_cross_drive_upgrade_trashes_old_marks_orphaned_on_failure_and_serializes_concurrent_tmdb()
 {
    use std::sync::atomic::AtomicI64;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{body_partial_json, header, method, path, query_param, query_param_is_missing},
    };

    use bigbrother_application::ports::MediaLibraryRepository;
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType};
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

    let open_api = MockServer::start().await;
    let subtitle_cdn = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
metadata:
  tmdb:
    api_key: "tmdb-k"
drives:
  - id: "pan123-a"
    name: "盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "盘 B"
    provider: pan123
    enabled: true
    priority: 50
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Share payloads:
    // - inc1: Inception 1000 + zh.srt
    // - inc2: Inception 5000 (no subtitle)
    // - inc3: Inception 9000 (no subtitle)
    // - mat_small: Matrix 2000
    // - mat_large: Matrix 4000
    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(|req: &Request| {
            let key = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "ShareKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items = match key.as_str() {
                "inc1" => vec![
                    serde_json::json!({
                        "fileId": 10, "filename": "Inception.2010.mkv", "type": 0,
                        "size": 1000, "etag": "11111111111111111111111111111111",
                        "parentFileId": 0, "trashed": 0
                    }),
                    serde_json::json!({
                        "fileId": 11, "filename": "Inception.2010.zh.srt", "type": 0,
                        "size": 25, "etag": "22222222222222222222222222222222",
                        "parentFileId": 0, "trashed": 0
                    }),
                ],
                "inc2" => vec![serde_json::json!({
                    "fileId": 20, "filename": "Inception.2010.mkv", "type": 0,
                    "size": 5000, "etag": "33333333333333333333333333333333",
                    "parentFileId": 0, "trashed": 0
                })],
                "inc3" => vec![serde_json::json!({
                    "fileId": 30, "filename": "Inception.2010.mkv", "type": 0,
                    "size": 9000, "etag": "44444444444444444444444444444444",
                    "parentFileId": 0, "trashed": 0
                })],
                "mat_small" => vec![serde_json::json!({
                    "fileId": 40, "filename": "The.Matrix.1999.mkv", "type": 0,
                    "size": 2000, "etag": "55555555555555555555555555555555",
                    "parentFileId": 0, "trashed": 0
                })],
                _ => vec![serde_json::json!({
                    "fileId": 50, "filename": "The.Matrix.1999.mkv", "type": 0,
                    "size": 4000, "etag": "66666666666666666666666666666666",
                    "parentFileId": 0, "trashed": 0
                })],
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "Next": "-1", "InfoList": items }
            }))
        })
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Inception"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 27205, "title": "Inception", "original_title": "Inception", "release_date": "2010-07-16"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/27205"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 27205,
            "title": "Inception",
            "origin_country": ["US"],
            "release_date": "2010-07-16"
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "The Matrix"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 603, "title": "The Matrix", "original_title": "The Matrix", "release_date": "1999-03-30"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/603"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 603,
            "title": "The Matrix",
            "origin_country": ["US"],
            "release_date": "1999-03-30"
        })))
        .mount(&tmdb_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .mount(&open_api)
        .await;

    let next_dir_id = Arc::new(AtomicI64::new(6000));
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(move |_req: &Request| {
            let id = next_dir_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "dirID": id }
            }))
        })
        .mount(&open_api)
        .await;

    // Upload mocks per drive & size
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(serde_json::json!({ "size": 1000 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9101 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(serde_json::json!({ "size": 25 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9102 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-b"))
        .and(body_partial_json(serde_json::json!({ "size": 5000 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9201 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(serde_json::json!({ "size": 9000 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9103 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    // Matrix concurrent upload mocks (2000 & 4000) with slight delay to expose any missing lock
    let next_mat_id = Arc::new(AtomicI64::new(9300));
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(
            serde_json::json!({ "filename": "The Matrix.1999.mkv" }),
        ))
        .respond_with(move |_req: &Request| {
            let id = next_mat_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(80))
                .set_body_json(serde_json::json!({
                    "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": id }
                }))
        })
        .mount(&open_api)
        .await;

    // Subtitle download for inc1
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "9102"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": format!("{}/sub/9102.srt", subtitle_cdn.uri()) }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/sub/9102.srt"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1\n00:00:01\n"))
        .expect(1)
        .mount(&subtitle_cdn)
        .await;

    // Trash on pan123-a succeeds and receives old video (9101) + subtitle (9102)
    let trashed_a_ids = Arc::new(std::sync::Mutex::new(Vec::<i64>::new()));
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with({
            let trashed_a_ids = trashed_a_ids.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if let Some(arr) = body["fileIDs"].as_array() {
                    trashed_a_ids
                        .lock()
                        .unwrap()
                        .extend(arr.iter().filter_map(|v| v.as_i64()));
                }
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0, "message": "ok", "data": null
                }))
            }
        })
        .mount(&open_api)
        .await;

    // Trash on pan123-b returns an API error to test orphan flagging without rolling back new import
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 40001, "message": "remote trash error", "data": null
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let emby_updates = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .respond_with({
            let emby_updates = emby_updates.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if let Some(arr) = body["Updates"].as_array() {
                    emby_updates.lock().unwrap().extend(arr.clone());
                }
                ResponseTemplate::new(204)
            }
        })
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // Step 1: Import inc1 (size 1000 + .zh.srt) onto pan123-a
    let r1 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/inc1?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::OK);
    let inc_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    let inc_strm = inc_dir.join("Inception.2010.strm");
    let inc_sub = inc_dir.join("Inception.2010.zh.srt");
    assert!(inc_strm.exists());
    assert_eq!(fs::read_to_string(&inc_sub).unwrap(), "1\n00:00:01\n");

    // Step 2: Reorder so pan123-b is primary -> upgrade inc2 (size 5000, no sub)
    let reorder1 = client
        .put(format!("{console_base}/api/drives/reorder"))
        .json(&serde_json::json!({ "drive_ids": ["pan123-b", "pan123-a"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(reorder1.status(), reqwest::StatusCode::OK);

    let r2 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/inc2?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), reqwest::StatusCode::OK);

    // Old .zh.srt deleted locally & trashed remotely on pan123-a (9101 + 9102)
    assert!(
        !inc_sub.exists(),
        "obsolete local subtitle should be removed"
    );
    {
        let mut ids = trashed_a_ids.lock().unwrap().clone();
        ids.sort_unstable();
        assert_eq!(ids, vec![9101, 9102]);
    }
    {
        let updates = emby_updates.lock().unwrap();
        assert!(updates.iter().any(|u| {
            u["UpdateType"] == "Deleted"
                && u["Path"]
                    == "/emby/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.zh.srt"
        }));
    }

    // Step 3: Reorder back so pan123-a is primary -> upgrade inc3 (size 9000); pan123-b trash fails 500
    let reorder2 = client
        .put(format!("{console_base}/api/drives/reorder"))
        .json(&serde_json::json!({ "drive_ids": ["pan123-a", "pan123-b"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(reorder2.status(), reqwest::StatusCode::OK);

    let r3 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/inc3?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), reqwest::StatusCode::OK);

    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);

    let inc_records = repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(inc_records.len(), 1);
    assert_eq!(
        inc_records[0].library_file.file_role,
        LibraryFileRole::Video
    );
    assert_eq!(inc_records[0].library_file.size, 9000);
    assert_eq!(inc_records[0].drive_file.drive_id, "pan123-a");
    assert_eq!(inc_records[0].drive_file.remote_file_id, "9103");
    assert!(fs::read_to_string(&inc_strm).unwrap().contains(&format!(
        "?media_file_id={}",
        inc_records[0].library_file.id
    )));

    // Old pan123-a files (9101, 9102) were deleted from DB; pan123-b (9201) is flagged orphaned
    let drive_a_files = repo.list_drive_files_by_drive("pan123-a").await.unwrap();
    assert!(
        !drive_a_files
            .iter()
            .any(|f| f.remote_file_id == "9101" || f.remote_file_id == "9102")
    );
    let drive_b_files = repo.list_drive_files_by_drive("pan123-b").await.unwrap();
    let orphaned_9201 = drive_b_files
        .iter()
        .find(|f| f.remote_file_id == "9201")
        .expect("replaced drive_file 9201 on pan123-b must be retained as orphaned");
    assert!(orphaned_9201.is_orphaned);
    assert!(orphaned_9201.orphaned_reason.is_some());

    // Step 4: Concurrent same-TMDB imports (The Matrix 2000 & 4000) serialize cleanly -> winner size 4000
    let (mat_a, mat_b) = tokio::join!(
        client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({ "url": "https://www.123684.com/s/mat_small?pwd=123" }))
            .send(),
        client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({ "url": "https://www.123684.com/s/mat_large?pwd=123" }))
            .send()
    );
    assert_eq!(mat_a.unwrap().status(), reqwest::StatusCode::OK);
    assert_eq!(mat_b.unwrap().status(), reqwest::StatusCode::OK);

    let mat_records = repo
        .find_media_library_files(MediaType::Movie, 603, None, None)
        .await
        .unwrap();
    assert_eq!(mat_records.len(), 1);
    assert_eq!(mat_records[0].library_file.size, 4000);
    let mat_strm = fs::read_to_string(
        local_dir.join("电影/欧美/The Matrix (1999) {tmdb-603}/The Matrix.1999.strm"),
    )
    .unwrap();
    assert!(mat_strm.contains(&format!(
        "?media_file_id={}",
        mat_records[0].library_file.id
    )));

    subtitle_cdn.verify().await;
    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}
