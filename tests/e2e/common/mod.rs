#![allow(dead_code)]

use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bigbrother_domain::error::AppResult;

static TEMP_DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

pub struct TempServerDataDir {
    path: PathBuf,
}

impl TempServerDataDir {
    pub fn new() -> Self {
        let dir = Self::new_empty();
        fs::create_dir_all(dir.path.join("config")).unwrap();
        dir
    }

    pub fn new_empty() -> Self {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-server-test-{}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_config(&self, config: &str) {
        fs::write(self.path.join("config/config.yaml"), config).unwrap();
    }
}

impl Drop for TempServerDataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

pub async fn start_server_and_wait_ready(
    data_dir: &TempServerDataDir,
    endpoints: bigbrother::EndpointOverrides,
    console_port: u16,
) -> (
    reqwest::Client,
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<AppResult<()>>,
) {
    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_string();
    let server_task = tokio::spawn(async move {
        bigbrother::run_with_shutdown_with_options(
            &data_dir_path,
            bigbrother::ServerRuntimeOptions { endpoints },
            async move {
                let _ = trigger_rx.await;
            },
        )
        .await
    });

    bigbrother_clients::install_rustls_ring_provider();
    let client = reqwest::Client::new();
    let console_base = format!("http://127.0.0.1:{console_port}");
    let mut ready = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Ok(resp) = client
            .get(format!("{console_base}/api/config"))
            .send()
            .await
            && resp.status() == reqwest::StatusCode::OK
        {
            ready = true;
            break;
        }
    }
    assert!(
        ready,
        "Console HTTP server should become ready on {console_base}"
    );
    (client, console_base, trigger_tx, server_task)
}

pub async fn shutdown_test_server(
    trigger_tx: tokio::sync::oneshot::Sender<()>,
    server_task: tokio::task::JoinHandle<AppResult<()>>,
) {
    let _ = trigger_tx.send(());
    let join_res = tokio::time::timeout(Duration::from_secs(3), server_task)
        .await
        .expect("Server task should shut down cleanly");
    assert!(join_res.unwrap().is_ok());
}

pub fn seed_valid_pan123_token(data_dir: &TempServerDataDir, drive_id: &str, token: &str) {
    let cache_dir = data_dir.path().join("cache/drives").join(drive_id);
    fs::create_dir_all(&cache_dir).unwrap();
    let expires = (time::OffsetDateTime::now_utc() + time::Duration::hours(2))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    fs::write(
        cache_dir.join("open_api_token.json"),
        serde_json::json!({
            "token": token,
            "refresh_token": "rt-seeded",
            "expire": expires
        })
        .to_string(),
    )
    .unwrap();
}

pub async fn wait_for_sync_idle(client: &reqwest::Client, console_base: &str) -> serde_json::Value {
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let state: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if state["status"] != "running" {
            return state;
        }
    }
    panic!("library sync timed out");
}

pub async fn mount_dynamic_pan123_library_mocks(
    pan123_mock: &wiremock::MockServer,
    root_entries: Vec<(i64, String)>,
) {
    use std::sync::atomic::AtomicI64;
    use wiremock::{
        Mock, Request, Respond, ResponseTemplate,
        matchers::{method, path, query_param_is_missing},
    };

    struct ListResponder {
        roots: Vec<(i64, String)>,
    }

    impl Respond for ListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                self.roots
                    .iter()
                    .map(|(id, name)| {
                        serde_json::json!({
                            "fileId": id,
                            "filename": name,
                            "type": 1,
                            "size": 0,
                            "etag": format!("e{id}"),
                            "parentFileId": 0,
                            "trashed": 0
                        })
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    let next_dir_id = Arc::new(AtomicI64::new(5000));
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(ListResponder {
            roots: root_entries,
        })
        .mount(pan123_mock)
        .await;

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
        .mount(pan123_mock)
        .await;

    let next_file_id = Arc::new(AtomicI64::new(9001));
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .respond_with(move |_req: &Request| {
            let id = next_file_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "Reuse": true, "fileID": id }
            }))
        })
        .mount(pan123_mock)
        .await;
}

pub struct Pan123OauthMock<'a> {
    pub client_id: &'a str,
    pub expected_username: &'a str,
    pub access_token: &'a str,
    pub refresh_token: &'a str,
    pub expected_calls: u64,
    pub sign_in_expected_calls: Option<u64>,
}

pub async fn mount_pan123_oauth_flow(
    auth_mock: &wiremock::MockServer,
    open_api_mock: &wiremock::MockServer,
    spec: Pan123OauthMock<'_>,
) {
    use base64::{Engine, engine::general_purpose};
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{body_json_string, method, path, query_param},
    };

    let Pan123OauthMock {
        client_id,
        expected_username,
        access_token,
        refresh_token,
        expected_calls,
        sign_in_expected_calls,
    } = spec;

    let auth_url = format!(
        "{}/auth?client_id={client_id}&redirect_uri={}/callback&scope=user:base&state=OpenList",
        auth_mock.uri(),
        auth_mock.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .expect(expected_calls)
        .mount(auth_mock)
        .await;

    if let Some(sign_in_calls) = sign_in_expected_calls {
        Mock::given(method("POST"))
            .and(path("/api/user/sign_in"))
            .and(body_json_string(
                serde_json::json!({
                    "passport": expected_username,
                    "password": "pw",
                    "remember": true
                })
                .to_string(),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "token": format!("jwt-{expected_username}") }
            })))
            .expect(sign_in_calls)
            .mount(open_api_mock)
            .await;
    }

    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .and(query_param("client_id", client_id))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!(
                "{}/callback?code=code-{client_id}&state=OpenList",
                auth_mock.uri()
            ),
        ))
        .expect(expected_calls)
        .mount(open_api_mock)
        .await;

    let fragment = general_purpose::STANDARD.encode(
        serde_json::json!({
            "access_token": access_token,
            "refresh_token": refresh_token
        })
        .to_string(),
    );
    Mock::given(method("GET"))
        .and(path("/callback"))
        .and(query_param("code", format!("code-{client_id}")))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", auth_mock.uri(), fragment)),
        )
        .expect(expected_calls)
        .mount(auth_mock)
        .await;
}

pub struct MockTelegramServer {
    pub server: wiremock::MockServer,
    pub queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<serde_json::Value>>>,
    pub next_id: std::sync::Arc<std::sync::atomic::AtomicI64>,
    pub get_me_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub poll_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub graceful_ack_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub get_file_ids: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    pub downloaded_files: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    pub sent_messages: std::sync::Arc<std::sync::Mutex<Vec<(i64, String)>>>,
    pub sent_message_payloads: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    pub edited_messages: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    pub callback_answers: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    pub activity: std::sync::Arc<tokio::sync::Notify>,
}

impl MockTelegramServer {
    pub async fn start(token: &str, file_name: &str, file_id: &str) -> Self {
        use std::collections::VecDeque;
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicI64, AtomicUsize},
        };
        use tokio::sync::Notify;
        use wiremock::{
            Mock, MockServer, Request, Respond, ResponseTemplate,
            matchers::{method, path},
        };

        struct GetMeResponder {
            count: Arc<AtomicUsize>,
            activity: Arc<Notify>,
        }
        impl Respond for GetMeResponder {
            fn respond(&self, _request: &Request) -> ResponseTemplate {
                self.count.fetch_add(1, Ordering::SeqCst);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "id": 777,
                        "is_bot": true,
                        "first_name": "Test Bot",
                        "username": "test_bot",
                        "can_join_groups": true,
                        "can_read_all_group_messages": false,
                        "supports_inline_queries": false,
                        "has_main_web_app": false
                    }
                }))
            }
        }

        struct QueuedUpdatesResponder {
            queue: Arc<Mutex<VecDeque<serde_json::Value>>>,
            poll_count: Arc<AtomicUsize>,
            graceful_ack_count: Arc<AtomicUsize>,
            activity: Arc<Notify>,
        }
        impl Respond for QueuedUpdatesResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let is_graceful_ack = serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .and_then(|v| v.get("timeout").and_then(|t| t.as_u64()))
                    == Some(0);
                if is_graceful_ack {
                    self.graceful_ack_count.fetch_add(1, Ordering::SeqCst);
                    self.activity.notify_waiters();
                    return ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "ok": true,
                        "result": []
                    }));
                }

                let updates: Vec<serde_json::Value> = {
                    let mut guard = self.queue.lock().unwrap();
                    guard.drain(..).collect()
                };
                self.poll_count.fetch_add(1, Ordering::SeqCst);
                self.activity.notify_waiters();
                let mut template = ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": updates
                }));
                if updates.is_empty() {
                    template = template.set_delay(Duration::from_millis(25));
                }
                template
            }
        }

        struct GetFileResponder {
            expected_file_id: String,
            file_path: String,
            get_file_ids: Arc<Mutex<Vec<String>>>,
            activity: Arc<Notify>,
        }
        impl Respond for GetFileResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let requested_id = serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .and_then(|v| {
                        v.get("file_id")
                            .and_then(|id| id.as_str())
                            .map(str::to_owned)
                    })
                    .unwrap_or_default();
                self.get_file_ids.lock().unwrap().push(requested_id.clone());
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "file_id": if requested_id.is_empty() { self.expected_file_id.clone() } else { requested_id },
                        "file_unique_id": "uniq-doc",
                        "file_size": 31,
                        "file_path": self.file_path
                    }
                }))
            }
        }

        struct DownloadFileResponder {
            file_name: String,
            downloaded_files: Arc<Mutex<Vec<String>>>,
            activity: Arc<Notify>,
        }
        impl Respond for DownloadFileResponder {
            fn respond(&self, _request: &Request) -> ResponseTemplate {
                self.downloaded_files
                    .lock()
                    .unwrap()
                    .push(self.file_name.clone());
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#)
            }
        }

        struct SendMessageResponder {
            sent_messages: Arc<Mutex<Vec<(i64, String)>>>,
            sent_message_payloads: Arc<Mutex<Vec<serde_json::Value>>>,
            activity: Arc<Notify>,
        }
        impl Respond for SendMessageResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                let chat_id = body
                    .get("chat_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or_default();
                let text = body
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();
                self.sent_messages
                    .lock()
                    .unwrap()
                    .push((chat_id, text.clone()));
                self.sent_message_payloads.lock().unwrap().push(body);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "message_id": 900,
                        "date": 1_700_000_000,
                        "chat": {
                            "id": chat_id,
                            "type": "private"
                        },
                        "text": text
                    }
                }))
            }
        }

        struct EditMessageResponder {
            edited_messages: Arc<Mutex<Vec<serde_json::Value>>>,
            activity: Arc<Notify>,
        }
        impl Respond for EditMessageResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                let chat_id = body
                    .get("chat_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or_default();
                let text = body
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();
                self.edited_messages.lock().unwrap().push(body);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "message_id": 900,
                        "date": 1_700_000_000,
                        "chat": {
                            "id": chat_id,
                            "type": "private"
                        },
                        "text": text
                    }
                }))
            }
        }

        struct AnswerCallbackResponder {
            callback_answers: Arc<Mutex<Vec<serde_json::Value>>>,
            activity: Arc<Notify>,
        }
        impl Respond for AnswerCallbackResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                self.callback_answers.lock().unwrap().push(body);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": true
                }))
            }
        }

        let server = MockServer::start().await;
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let next_id = Arc::new(AtomicI64::new(1));
        let get_me_count = Arc::new(AtomicUsize::new(0));
        let poll_count = Arc::new(AtomicUsize::new(0));
        let graceful_ack_count = Arc::new(AtomicUsize::new(0));
        let get_file_ids = Arc::new(Mutex::new(Vec::new()));
        let downloaded_files = Arc::new(Mutex::new(Vec::new()));
        let sent_messages = Arc::new(Mutex::new(Vec::new()));
        let sent_message_payloads = Arc::new(Mutex::new(Vec::new()));
        let edited_messages = Arc::new(Mutex::new(Vec::new()));
        let callback_answers = Arc::new(Mutex::new(Vec::new()));
        let activity = Arc::new(Notify::new());

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetWebhookInfo")))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "ok": true,
                "result": {
                    "url": "",
                    "has_custom_certificate": false,
                    "pending_update_count": 0
                }
            })))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetMe")))
            .respond_with(GetMeResponder {
                count: get_me_count.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetUpdates")))
            .respond_with(QueuedUpdatesResponder {
                queue: queue.clone(),
                poll_count: poll_count.clone(),
                graceful_ack_count: graceful_ack_count.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetFile")))
            .respond_with(GetFileResponder {
                expected_file_id: file_id.to_owned(),
                file_path: file_name.to_owned(),
                get_file_ids: get_file_ids.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path(format!("/file/bot{token}/{file_name}")))
            .respond_with(DownloadFileResponder {
                file_name: file_name.to_owned(),
                downloaded_files: downloaded_files.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/SendMessage")))
            .respond_with(SendMessageResponder {
                sent_messages: sent_messages.clone(),
                sent_message_payloads: sent_message_payloads.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/EditMessageText")))
            .respond_with(EditMessageResponder {
                edited_messages: edited_messages.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/AnswerCallbackQuery")))
            .respond_with(AnswerCallbackResponder {
                callback_answers: callback_answers.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Self {
            server,
            queue,
            next_id,
            get_me_count,
            poll_count,
            graceful_ack_count,
            get_file_ids,
            downloaded_files,
            sent_messages,
            sent_message_payloads,
            edited_messages,
            callback_answers,
            activity,
        }
    }

    pub fn uri(&self) -> String {
        self.server.uri()
    }

    pub fn enqueue_private_text(&self, user_id: i64, text: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.queue.lock().unwrap().push_back(serde_json::json!({
            "update_id": id,
            "message": {
                "message_id": id,
                "date": 1_700_000_000,
                "chat": { "id": user_id, "type": "private" },
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Operator"
                },
                "text": text
            }
        }));
    }

    pub fn enqueue_private_document(&self, user_id: i64, file_id: &str, file_name: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.queue.lock().unwrap().push_back(serde_json::json!({
            "update_id": id,
            "message": {
                "message_id": id,
                "date": 1_700_000_000,
                "chat": { "id": user_id, "type": "private" },
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Operator"
                },
                "document": {
                    "file_id": file_id,
                    "file_unique_id": format!("uniq-{file_id}"),
                    "file_name": file_name,
                    "file_size": 31
                }
            }
        }));
    }

    pub fn enqueue_callback_query(&self, user_id: i64, message_id: i64, data: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.queue.lock().unwrap().push_back(serde_json::json!({
            "update_id": id,
            "callback_query": {
                "id": format!("cb-{id}"),
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Operator"
                },
                "chat_instance": "ci-e2e",
                "message": {
                    "message_id": message_id,
                    "date": 1_700_000_000,
                    "chat": { "id": user_id, "type": "private" },
                    "text": "candidate list"
                },
                "data": data
            }
        }));
    }

    pub async fn wait_until(&self, desc: &str, mut cond: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let notified = self.activity.notified();
            if cond() {
                return;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() && !cond() {
                panic!("timed out waiting for {desc}");
            }
        }
    }

    pub async fn request_count(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    pub fn sent_snapshot(&self) -> Vec<(i64, String)> {
        self.sent_messages.lock().unwrap().clone()
    }
}

pub fn staged_document_files(data_dir: &TempServerDataDir) -> Vec<PathBuf> {
    let dir = data_dir.path().join("cache/telegram_documents");
    if !dir.exists() {
        return Vec::new();
    }
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect()
}

pub async fn mount_delayed_pan115_hold(
    server: &wiremock::MockServer,
    delay: Duration,
) -> (Arc<std::sync::atomic::AtomicBool>, Arc<tokio::sync::Notify>) {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use tokio::sync::Notify;
    use wiremock::{
        Mock, Request, Respond, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    struct HoldResponder {
        entered: Arc<AtomicBool>,
        notify: Arc<Notify>,
        delay: Duration,
    }
    impl Respond for HoldResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.entered.store(true, AtomicOrdering::SeqCst);
            self.notify.notify_waiters();
            ResponseTemplate::new(200)
                .set_delay(self.delay)
                .set_body_json(serde_json::json!({
                    "state": true,
                    "error": "",
                    "errno": 0,
                    "data": { "count": 0, "list": [] }
                }))
        }
    }

    let entered = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .and(query_param("share_code", "hold"))
        .respond_with(HoldResponder {
            entered: entered.clone(),
            notify: notify.clone(),
            delay,
        })
        .expect(1)
        .mount(server)
        .await;
    (entered, notify)
}

pub async fn wait_for_atomic_flag(
    desc: &str,
    flag: &std::sync::atomic::AtomicBool,
    notify: &tokio::sync::Notify,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let notified = notify.notified();
        if flag.load(Ordering::SeqCst) {
            return;
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err()
            && !flag.load(Ordering::SeqCst)
        {
            panic!("timed out waiting for {desc}");
        }
    }
}

pub async fn run_library_sync_to_completion(client: &reqwest::Client, console_base: &str) {
    let start_resp = client
        .post(format!("{console_base}/api/library/sync"))
        .send()
        .await
        .unwrap();
    assert!(
        start_resp.status() == reqwest::StatusCode::ACCEPTED
            || start_resp.status() == reqwest::StatusCode::OK,
        "unexpected POST /api/library/sync status: {}",
        start_resp.status()
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let status_json: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        match status_json["status"].as_str() {
            Some("succeeded") => return,
            Some("failed") => panic!("library sync failed unexpectedly: {status_json}"),
            _ => {}
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for /api/library/sync completion: {status_json}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub async fn wait_for_tcp_ready(addr: &str) {
    for _ in 0..80 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("server listener failed to become ready on {addr}");
}

pub async fn seed_pan123_library_file(
    db_dir: &Path,
    drive_id: &str,
    remote_file_id: &str,
    title: &str,
    tmdb_id: u32,
) -> i64 {
    use bigbrother_application::ports::{
        CommitLibraryFileInput, DriveFileUpsert, LibraryFileMetadataInput, MediaItemUpsert,
        MediaLibraryRepo,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType};
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

    let db_dir_str = db_dir.to_str().unwrap().to_owned();
    let db = bigbrother::connect_db(&db_dir_str).await.unwrap();
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id,
                title: title.to_owned(),
                original_title: None,
                year: Some("2024".to_owned()),
                category: Some("Movies".to_owned()),
                subcategory: None,
                library_dir_rel_path: format!("Movies/{title}"),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: drive_id.to_owned(),
                remote_file_id: remote_file_id.to_owned(),
                parent_remote_file_id: Some("0".to_owned()),
                file_name: format!("{title}.mkv"),
                remote_path: format!("/lib/{title}.mkv"),
                is_dir: false,
                size: 1_048_576,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: format!("Movies/{title}/{title}.mkv"),
                file_name: format!("{title}.mkv"),
                extension: ".mkv".to_owned(),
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
    committed.record.library_file.id
}
