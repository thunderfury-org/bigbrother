use std::time::Duration;

use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, method, path, query_param},
};

use super::QuarkLibraryGateway;
use crate::{
    application::ports::{
        DownloadUrlRequest, DownloadUrlSource, LibraryGateway, ShareSaveFileRequest,
    },
    domain::share::FileHash,
    error::AppError,
    infrastructure::client::quark::{QuarkBaseUrls, QuarkDriveClient, encode_share_file_token},
};

fn mock_bases(server: &MockServer) -> QuarkBaseUrls {
    QuarkBaseUrls {
        web_api_base: server.uri(),
        tv_api_base: server.uri(),
        tv_auth_server_base: format!("{}/quarkdrive", server.uri()),
    }
}

#[tokio::test]
async fn ensure_dir_walks_and_caches_and_upload_returns_none() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [
                    { "fid": "d_media", "file_name": "Media", "size": 0, "file": false, "dir": true }
                ]
            },
            "metadata": { "_total": 1 }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "d_media"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "list": [] },
            "metadata": { "_total": 0 }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file"))
        .and(body_partial_json(
            json!({ "pdir_fid": "d_media", "file_name": "Movies" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "fid": "d_movies" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let gw = QuarkLibraryGateway::new(QuarkDriveClient::new(
        "uid=1; __puus=ok",
        "",
        "",
        "",
        mock_bases(&server),
    ));

    let dir_id = gw.ensure_dir("/Media/Movies").await.unwrap();
    assert_eq!(dir_id, "d_movies");

    // Second lookup hits cache (no additional HTTP calls)
    assert_eq!(
        gw.get_library_dir_id_by_path("/Media/Movies")
            .await
            .unwrap(),
        Some("d_movies".to_owned())
    );

    // Blind single-hash upload is disabled for Quark
    let uploaded = gw
        .upload("d_movies", "demo.mkv", &FileHash::Md5("a".repeat(32)), 100)
        .await
        .unwrap();
    assert_eq!(uploaded, None);
}

#[tokio::test]
async fn save_from_share_polls_task_renames_and_resolves_302_without_ua_scoping() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .and(body_partial_json(
            json!({ "pwd_id": "qshare1", "passcode": "abcd" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-q1" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_f1"],
            "fid_token_list": ["tok_f1"],
            "to_pdir_fid": "d_movies",
            "pwd_id": "qshare1",
            "stoken": "st-q1"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "t_save_1" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "t_save_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "status": 2,
                "save_as": { "save_as_top_fids": ["saved_f1"] }
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/rename"))
        .and(body_partial_json(json!({
            "fid": "saved_f1",
            "file_name": "Inception (2010).mkv"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {}
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .and(body_partial_json(json!({ "refresh_token": "rt_q1" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "at_q1",
                "refresh_token": "rt_q1",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "saved_f1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "fid": "saved_f1",
                "file_name": "Inception (2010).mkv",
                "size": 5000,
                "download_url": "https://cdn.quark.cn/play/saved_f1.mkv?Expires=1900000000"
            }
        })))
        .mount(&server)
        .await;

    let gw = QuarkLibraryGateway::new(
        QuarkDriveClient::new(
            "uid=1; __puus=ok",
            "rt_q1",
            "dev_q1",
            "",
            mock_bases(&server),
        )
        .with_task_poll_interval(Duration::from_millis(5)),
    );

    assert!(gw.is_share_save_ready());
    assert!(!gw.scopes_download_url_by_user_agent("quark-main"));

    let saved = gw
        .save_from_share_with_meta(&ShareSaveFileRequest {
            share_url: "https://pan.quark.cn/s/qshare1?pwd=abcd".to_owned(),
            source_file_id: Some("src_f1".to_owned()),
            source_file_token: Some("tok_f1".to_owned()),
            source_file_name: Some("raw_name.mkv".to_owned()),
            target_parent_dir_id: "d_movies".to_owned(),
            target_file_name: "Inception (2010).mkv".to_owned(),
            hash: FileHash::Md5(String::new()),
            size: 5000,
        })
        .await
        .unwrap()
        .expect("saved file expected");
    assert_eq!(saved.remote_file_id, "saved_f1");
    assert_eq!(saved.provider_meta_json, None);

    let url = gw
        .get_download_url(&DownloadUrlRequest {
            drive_id: "quark-main".to_owned(),
            remote_file_id: "saved_f1".to_owned(),
            provider_meta_json: None,
            user_agent: Some("Infuse".to_owned()),
        })
        .await
        .unwrap();
    assert_eq!(
        url,
        "https://cdn.quark.cn/play/saved_f1.mkv?Expires=1900000000"
    );
}

#[tokio::test]
async fn same_name_share_save_skips_rename_and_trash_invalidates_dir_cache() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [
                    { "fid": "d_old", "file_name": "OldDir", "size": 0, "file": false, "dir": true }
                ]
            },
            "metadata": { "_total": 1 }
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/delete"))
        .and(body_partial_json(
            json!({ "action_type": 1, "filelist": ["d_old"] }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "finish": true, "task_id": "" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "list": [] },
            "metadata": { "_total": 0 }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-same" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "t_same" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "t_same"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 2, "save_as": { "save_as_top_fids": ["saved_same"] } }
        })))
        .mount(&server)
        .await;

    // Rename MUST NOT be called when source_file_name == target_file_name
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/rename"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let gw = QuarkLibraryGateway::new(
        QuarkDriveClient::new("uid=1; __puus=ok", "", "", "", mock_bases(&server))
            .with_task_poll_interval(Duration::from_millis(5)),
    );

    assert_eq!(
        gw.get_library_dir_id_by_path("/OldDir").await.unwrap(),
        Some("d_old".to_owned())
    );
    gw.trash_library_files(&["d_old".to_owned()]).await.unwrap();
    // Cache was evicted so lookup re-queries root and sees None
    assert_eq!(
        gw.get_library_dir_id_by_path("/OldDir").await.unwrap(),
        None
    );

    let saved = gw
        .save_from_share_with_meta(&ShareSaveFileRequest {
            share_url: "https://pan.quark.cn/s/same1".to_owned(),
            source_file_id: Some("src_1".to_owned()),
            source_file_token: Some("tok_1".to_owned()),
            source_file_name: Some("ExactName.mkv".to_owned()),
            target_parent_dir_id: "0".to_owned(),
            target_file_name: "ExactName.mkv".to_owned(),
            hash: FileHash::Md5(String::new()),
            size: 100,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.remote_file_id, "saved_same");
    server.verify().await;
}

#[tokio::test]
async fn gateway_reuses_paired_stoken_and_maps_403_41020_without_invalidating_session() {
    let server = MockServer::start().await;

    // Must NOT request a fresh /token when source_file_token carries paired stoken
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_paired"],
            "fid_token_list": ["tok_paired"],
            "stoken": "st_paired"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "t_paired" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "t_paired"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 2, "save_as": { "save_as_top_fids": ["saved_paired"] } }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_41020"],
            "fid_token_list": ["tok_bad"],
            "stoken": "st_bad"
        })))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "status": 403,
            "code": 41020,
            "message": "转存文件token校验异常[src_41020 token校验异常]"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let gw = QuarkLibraryGateway::new(
        QuarkDriveClient::new("uid=1; __puus=ok", "", "", "", mock_bases(&server))
            .with_task_poll_interval(Duration::from_millis(5)),
    );

    let saved = gw
        .save_from_share_with_meta(&ShareSaveFileRequest {
            share_url: "https://pan.quark.cn/s/qpaired".to_owned(),
            source_file_id: Some("src_paired".to_owned()),
            source_file_token: encode_share_file_token("st_paired", "tok_paired", None),
            source_file_name: Some("Show.S01E01.mp4".to_owned()),
            target_parent_dir_id: "0".to_owned(),
            target_file_name: "Show.S01E01.mp4".to_owned(),
            hash: FileHash::Md5(String::new()),
            size: 100,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.remote_file_id, "saved_paired");

    let err = gw
        .save_from_share_with_meta(&ShareSaveFileRequest {
            share_url: "https://pan.quark.cn/s/qpaired".to_owned(),
            source_file_id: Some("src_41020".to_owned()),
            source_file_token: encode_share_file_token("st_bad", "tok_bad", None),
            source_file_name: Some("Show.S01E02.mp4".to_owned()),
            target_parent_dir_id: "0".to_owned(),
            target_file_name: "Show.S01E02.mp4".to_owned(),
            hash: FileHash::Md5(String::new()),
            size: 100,
        })
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::ExternalService(_, false)),
        "expected ExternalService(false) instead of Unauthorized: {err:?}"
    );
    assert!(err.to_string().contains("41020"));
    assert!(
        gw.is_share_save_ready(),
        "403/41020 must not mark Quark cookie session unavailable"
    );
    server.verify().await;
}

#[tokio::test]
async fn gateway_get_download_url_prefers_tv_raw_streaming_url() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "at_stream_1",
                "refresh_token": "rt_stream_1",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "streaming"))
        .and(query_param("fid", "fid_stream"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "video_info": [
                    {
                        "resolution": "super",
                        "format": "mov,mp4,m4a,3gp,3g2,mj2",
                        "trans_status": "raw",
                        "accessable": 1,
                        "size": 1_316_928_735,
                        "url": "https://video-play-p-zb.drive.quark.cn/direct.mp4?sp=332"
                    }
                ]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    let gw = QuarkLibraryGateway::new(QuarkDriveClient::new(
        "",
        "rt_stream_1",
        "dev_q1",
        "",
        mock_bases(&server),
    ));

    let url = gw
        .get_download_url(&DownloadUrlRequest {
            drive_id: "quark-main".to_owned(),
            remote_file_id: "fid_stream".to_owned(),
            provider_meta_json: None,
            user_agent: Some("Yamby/2.1.0.11".to_owned()),
        })
        .await
        .unwrap();
    assert_eq!(
        url,
        "https://video-play-p-zb.drive.quark.cn/direct.mp4?sp=332"
    );
    server.verify().await;
}
