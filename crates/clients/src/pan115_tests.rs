use super::*;
use std::time::Duration;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path, query_param},
};

#[test]
fn test_file_entry_is_file() {
    let entry = FileEntry {
        fid: Some("123".to_string()),
        cid: None,
        name: "test.mp4".to_string(),
        size: 1024,
        sha: Some("abc123".to_string()),
    };

    assert!(entry.is_file());
}

#[test]
fn test_file_entry_is_dir() {
    let entry = FileEntry {
        fid: None,
        cid: Some("456".to_string()),
        name: "folder".to_string(),
        size: 0,
        sha: None,
    };

    assert!(!entry.is_file());
}

#[test]
fn test_file_entry_neither_file_nor_dir() {
    let entry = FileEntry {
        fid: None,
        cid: None,
        name: "unknown".to_string(),
        size: 100,
        sha: None,
    };

    assert!(!entry.is_file());
}

#[test]
fn test_deserialize_file_entry_as_file() {
    let json = r#"{
        "fid": "3351075412498185300",
        "cid": "3351075729570791276",
        "n": "Anaconda.2025.2160p.iT.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265.mkv",
        "s": 18617794907,
        "sha": "09619DF88530E74163823E54A78AD3412E2B82FC",
        "ico": "mkv"
    }"#;

    let entry: FileEntry = serde_json::from_str(json).unwrap();
    assert_eq!(entry.fid, Some("3351075412498185300".to_string()));
    assert_eq!(
        entry.name,
        "Anaconda.2025.2160p.iT.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265.mkv"
    );
    assert_eq!(entry.size, 18617794907);
    assert_eq!(
        entry.sha,
        Some("09619DF88530E74163823E54A78AD3412E2B82FC".to_string())
    );
    assert!(entry.is_file());
}

#[test]
fn test_deserialize_file_entry_as_folder() {
    let json = r#"{
        "cid": "3351075729570791276",
        "pid": "0",
        "n": "新狂蟒之灾 Anaconda (2025)",
        "s": 18617794907,
        "fc": 1,
        "t": "1769495365"
    }"#;

    let entry: FileEntry = serde_json::from_str(json).unwrap();
    assert_eq!(entry.cid, Some("3351075729570791276".to_string()));
    assert_eq!(entry.name, "新狂蟒之灾 Anaconda (2025)");
    assert!(!entry.is_file());
}

#[test]
fn test_deserialize_list_response() {
    let json = r#"{
        "state": true,
        "error": "",
        "errno": 0,
        "data": {
            "userinfo": {
                "user_id": "344385180",
                "user_name": "3***0",
                "face": "http://avatars.115.com/01/3c86md_m.jpg"
            },
            "shareinfo": {
                "snap_id": "312951397",
                "file_size": 18617794907,
                "share_title": "新狂蟒之灾 Anaconda (2025)",
                "share_state": 1,
                "receive_count": 178
            },
            "count": 1,
            "list": [
                {
                    "cid": "3351075729570791276",
                    "pid": "0",
                    "n": "新狂蟒之灾 Anaconda (2025)",
                    "s": 18617794907,
                    "fc": 1
                }
            ]
        }
    }"#;

    let response: ListResponse = serde_json::from_str(json).unwrap();
    assert!(response.state);
    assert_eq!(response.errno, 0);
    let data = decode_list_response_data(response.data.unwrap()).unwrap();
    assert_eq!(data.count, 1);
    assert_eq!(data.list.len(), 1);
    assert_eq!(data.list[0].name, "新狂蟒之灾 Anaconda (2025)");
}

#[test]
fn test_deserialize_list_response_requires_receive_code() {
    let json = r#"{
        "state": false,
        "error": "请输入访问码",
        "errno": 4100012,
        "data": {
            "userinfo": {
                "user_id": "309192325",
                "user_name": "星***视"
            },
            "is_access": 0
        },
        "errtype": ""
    }"#;

    let response: ListResponse = serde_json::from_str(json).unwrap();
    assert!(!response.state);

    match map_list_error(response.errno, &response.error) {
        RequestError::BadRequest(message) => {
            assert!(message.contains("requires receive code"));
            assert!(message.contains("4100012"));
        }
        other => panic!("Expected BadRequest, got: {other:?}"),
    }
}

#[test]
fn map_list_error_classifies_share_cancelled_errno() {
    match map_list_error(4100010, "分享已取消") {
        RequestError::ShareCancelled(message) => {
            assert!(message.contains("分享已取消"));
        }
        other => panic!("Expected ShareCancelled, got: {other:?}"),
    }
}

#[test]
fn test_client_new() {
    let _client = Client::new();
    let _client_default = Client::default();
}

#[test]
fn test_deserialize_cid_as_number() {
    let json = r#"{
        "cid": 3351075729570791276,
        "n": "Test Folder",
        "s": 12345
    }"#;

    let entry: FileEntry = serde_json::from_str(json).unwrap();
    assert_eq!(entry.cid, Some("3351075729570791276".to_string()));
    assert_eq!(entry.name, "Test Folder");
}

#[test]
fn test_deserialize_fid_as_number() {
    let json = r#"{
        "fid": 9876543210123456789,
        "n": "Test File",
        "s": 54321
    }"#;

    let entry: FileEntry = serde_json::from_str(json).unwrap();
    assert_eq!(entry.fid, Some("9876543210123456789".to_string()));
    assert_eq!(entry.name, "Test File");
}

#[test]
fn test_deserialize_mixed_types_from_real_api() {
    // Real API response with cid as number in file entry
    let json = r#"{
        "fid": "3351075412498185300",
        "cid": 3351075729570791276,
        "n": "Anaconda.2025.mkv",
        "s": 18617794907,
        "sha": "09619DF88530E74163823E54A78AD3412E2B82FC"
    }"#;

    let entry: FileEntry = serde_json::from_str(json).unwrap();
    assert_eq!(entry.fid, Some("3351075412498185300".to_string()));
    assert_eq!(entry.cid, Some("3351075729570791276".to_string()));
    assert_eq!(entry.name, "Anaconda.2025.mkv");
    assert!(entry.is_file());
}

#[tokio::test]
async fn list_share_files_treats_pan115_risk_control_as_too_many_requests() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .and(query_param("share_code", "share115"))
        .and(query_param("receive_code", "recv"))
        .and(query_param("cid", "0"))
        .respond_with(ResponseTemplate::new(405).set_body_string(
            r#"<!doctypehtml><html lang="zh-cn"><body>
                很抱歉，由于您访问的URL有可能对网站造成安全威胁，您的访问被阻断。
                </body></html>"#,
        ))
        .mount(&server)
        .await;

    let client = Client::new_for_test(format!("{}/webapi/share/snap", server.uri()));
    let result = client.list_share_files("share115", "recv", "0").await;

    let err = result.unwrap_err();
    assert!(
        matches!(err, RequestError::TooManyRequests),
        "expected TooManyRequests, got {err:?}"
    );
}

#[tokio::test]
async fn list_share_files_rate_limits_across_cloned_clients() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{
                "state": true,
                "error": "",
                "errno": 0,
                "data": {
                    "count": 0,
                    "list": []
                }
            }"#,
        ))
        .expect(4)
        .mount(&server)
        .await;

    let client = Client::new_for_test_with_interval(
        format!("{}/webapi/share/snap", server.uri()),
        Duration::from_millis(0),
    );
    let cloned = client.clone();

    // Warm TCP/HTTP connection before measuring rate-limited calls.
    client
        .list_share_files("share115", "recv", "0")
        .await
        .unwrap();
    client.set_request_interval(Duration::from_millis(120));

    let start = tokio::time::Instant::now();
    client
        .list_share_files("share115", "recv", "0")
        .await
        .unwrap();
    cloned
        .list_share_files("share115", "recv", "0")
        .await
        .unwrap();
    client
        .list_share_files("share115", "recv", "0")
        .await
        .unwrap();

    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(220),
        "expected shared limiter to delay calls across cloned clients, elapsed={elapsed:?}"
    );
    server.verify().await;
}

#[tokio::test]
async fn set_request_interval_updates_cloned_clients_dynamically() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{
                "state": true,
                "error": "",
                "errno": 0,
                "data": {
                    "count": 0,
                    "list": []
                }
            }"#,
        ))
        .mount(&server)
        .await;

    let client = Client::new_for_test_with_interval(
        format!("{}/webapi/share/snap", server.uri()),
        Duration::from_millis(0),
    );
    let cloned = client.clone();

    // Initially 0ms: two sequential requests finish rapidly
    client.list_share_files("s1", "", "0").await.unwrap();
    let t0 = tokio::time::Instant::now();
    cloned.list_share_files("s1", "", "0").await.unwrap();
    assert!(t0.elapsed() < Duration::from_millis(120));

    // Increase interval dynamically via original handle; cloned handle enforces new delay
    client.set_request_interval(Duration::from_millis(220));
    assert_eq!(
        cloned.min_request_interval().await,
        Duration::from_millis(220)
    );
    client.list_share_files("s1", "", "0").await.unwrap();
    let t1 = tokio::time::Instant::now();
    cloned.list_share_files("s1", "", "0").await.unwrap();
    assert!(
        t1.elapsed() >= Duration::from_millis(180),
        "expected delayed request after interval increase, elapsed={:?}",
        t1.elapsed()
    );

    // Decrease interval back to 0ms dynamically
    client.set_request_interval(Duration::from_millis(0));
    assert_eq!(
        cloned.min_request_interval().await,
        Duration::from_millis(0)
    );
    client.list_share_files("s1", "", "0").await.unwrap();
    let t2 = tokio::time::Instant::now();
    cloned.list_share_files("s1", "", "0").await.unwrap();
    assert!(
        t2.elapsed() < Duration::from_millis(120),
        "expected fast request after interval reset to 0, elapsed={:?}",
        t2.elapsed()
    );
}
