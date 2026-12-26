use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempConfigDir {
    path: PathBuf,
}

impl TempConfigDir {
    fn new() -> Self {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-config-{}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(path.join("config")).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_config(&self, config: &str) {
        fs::write(self.path.join("config/config.yaml"), config).unwrap();
    }
}

impl Drop for TempConfigDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn emby_defaults_to_disabled() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    let emby = config.get_emby_config();

    assert!(!emby.is_notify_enabled());
    assert!(!emby.is_proxy_enabled());
    assert_eq!(emby.get_server_url(), None);
    assert_eq!(emby.get_api_key(), None);
    assert_eq!(emby.get_local_prefix(), "");
    assert_eq!(emby.get_emby_prefix(), "");
    assert_eq!(emby.proxy.get_addr(), "0.0.0.0:8097");
    assert!(!emby.is_webhook_enabled());
    assert_eq!(emby.get_webhook_token(), None);
}

#[test]
fn emby_webhook_parses_trims_token_and_redacts_debug() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
media:
  emby:
    webhook:
      enable: true
      token: "  wh_secret_token_123456  "
"#,
    );

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    let emby = config.get_emby_config();
    assert!(emby.is_webhook_enabled());
    assert_eq!(emby.get_webhook_token(), Some("wh_secret_token_123456"));
    let debug = format!("{:?}", emby.webhook);
    assert!(debug.contains("[REDACTED]"), "{debug}");
    assert!(!debug.contains("wh_secret_token_123456"), "{debug}");

    data_dir.write_config(
        r#"
media:
  emby:
    webhook:
      enable: true
      token: "   "
"#,
    );
    let config_empty = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert!(config_empty.get_emby_config().is_webhook_enabled());
    assert_eq!(config_empty.get_emby_config().get_webhook_token(), None);
}

#[test]
fn media_emby_parses_shared_credentials_notify_and_proxy() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
media:
  local_path: /data/strm
  server:
    host: 127.0.0.1
    port: 3105
    advertise_base_url: ""
    strm_path_prefix: ""
  emby:
    server_url: http://emby.example:8096/
    api_key: secret
    notify:
      enable: true
      path_mapping:
        local_prefix: /data/media
        emby_prefix: /media
    proxy:
      enable: true
      host: 127.0.0.1
      port: 18097
"#,
    );

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(config.get_media_config().local_path, "/data/strm");

    let ms = config.get_media_server_config();
    assert_eq!(ms.get_custom_advertise_base_url(), None);
    assert_eq!(ms.get_advertise_base_url(), "http://127.0.0.1:3105");
    assert_eq!(ms.get_strm_path_prefix(), "/d");

    let emby = config.get_emby_config();
    assert!(emby.is_notify_enabled());
    assert!(emby.is_proxy_enabled());
    assert_eq!(
        emby.get_server_url().as_deref(),
        Some("http://emby.example:8096")
    );
    assert_eq!(emby.get_api_key(), Some("secret"));
    assert_eq!(emby.get_local_prefix(), "/data/media");
    assert_eq!(emby.get_emby_prefix(), "/media");
    assert_eq!(emby.proxy.get_addr(), "127.0.0.1:18097");
}

#[test]
fn console_defaults_to_enabled_on_port_3200() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");
    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    let console = config.get_console_config();
    assert!(console.is_enabled());
    assert_eq!(console.get_addr(), "0.0.0.0:3200");
}

#[test]
fn missing_config_file_defaults_to_console_enabled() {
    let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "bigbrother-missing-config-{}-{counter}",
        std::process::id()
    ));
    fs::create_dir_all(&root).unwrap();

    let config = Manager::from_str(root.to_str().unwrap()).unwrap();
    assert!(config.get_console_config().is_enabled());
    assert_eq!(config.get_console_config().get_addr(), "0.0.0.0:3200");
    assert_eq!(config.config_file_path(), root.join("config/config.yaml"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn console_can_be_explicitly_disabled_in_yaml() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
console:
  enable: false
"#,
    );
    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert!(!config.get_console_config().is_enabled());
    assert_eq!(config.get_console_config().get_addr(), "0.0.0.0:3200");
}

#[test]
fn partial_console_config_preserves_default_enable_true() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
console:
  port: 3300
"#,
    );
    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    let console = config.get_console_config();
    assert!(console.is_enabled());
    assert_eq!(console.get_addr(), "0.0.0.0:3300");
}

#[test]
fn console_parses_enabled_config_with_custom_host_and_port() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
console:
  enable: true
  host: 127.0.0.1
  port: 18200
"#,
    );
    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    let console = config.get_console_config();
    assert!(console.is_enabled());
    assert_eq!(console.get_addr(), "127.0.0.1:18200");
}

#[test]
fn sources_parsers_and_sites_parse_with_defaults_and_validation() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        config.get_pan115_parser_config().get_request_interval_ms(),
        1500
    );
    assert!(config.get_sources_config().sites.is_empty());
    assert!(!config.get_telegram_source_config().enabled);
    assert_eq!(config.get_telegram_source_config().get_api_url(), None);

    data_dir.write_config(
        r#"
sources:
  telegram:
    enabled: true
    bot_token: "123456:dummy_token"
    user_id: 123
    api_url: "http://127.0.0.1:8081/"
  sites:
    - id: pan1-main
      name: "123 分享社区"
      provider: pan1
      enabled: true
      base_url: "https://123panfx.com/"
      cookie: "sid=1"
      reply_message: "感谢"
  parsers:
    pan115:
      request_interval_ms: 900
"#,
    );

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        config.get_pan115_parser_config().get_request_interval_ms(),
        900
    );
    assert!(config.get_telegram_source_config().is_polling_active());
    assert_eq!(
        config.get_telegram_source_config().get_api_url(),
        Some("http://127.0.0.1:8081/")
    );
    let pan1 = config.app_config().active_pan1_site().unwrap();
    assert_eq!(pan1.base_url, "https://123panfx.com");
    assert_eq!(pan1.cookie, "sid=1");
    assert_eq!(pan1.reply_message, "感谢");
}

#[test]
fn source_sites_and_notifications_reject_duplicate_or_invalid_ids() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
sources:
  sites:
    - id: dup
      provider: pan1
    - id: dup
      provider: pan1
"#,
    );
    let err = Manager::from_str(data_dir.path().to_str().unwrap())
        .err()
        .unwrap();
    assert!(err.to_string().contains("duplicate site id"));

    data_dir.write_config(
        r#"
notifications:
  - id: tg-group
    provider: telegram
    enabled: true
    use_source_bot: true
    chat_id: -1001234567890
"#,
    );
    let parsed = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        parsed.get_notifications()[0].telegram().unwrap().chat_id,
        -1001234567890
    );

    data_dir.write_config(
        r#"
notifications:
  - id: tg-1
    provider: telegram
  - id: tg-1
    provider: telegram
"#,
    );
    let err = Manager::from_str(data_dir.path().to_str().unwrap())
        .err()
        .unwrap();
    assert!(err.to_string().contains("duplicate channel id"));
}

#[test]
fn drives_default_to_empty_list() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert!(config.get_drives().is_empty());
}

#[test]
fn drives_parse_pan123_pan115_quark_with_defaults_and_priority_order() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
drives:
  - id: pan123-secondary
    name: "123 备用"
    provider: pan123
    priority: 50
    remote_path: "/Media2/"
    username: "13900000000"
    password: "pw2"
  - id: pan115-main
    provider: pan115
    enabled: false
    priority: 200
    remote_path: ""
    client_id: "cid-115"
    refresh_token: "rt-115"
    cookie: "UID=1_A; CID=2_B; SEID=3_C"
  - id: quark-main
    name: "夸克主力"
    provider: quark
    enabled: true
    priority: 80
    remote_path: "/QuarkMedia"
    cookie: "qk_cookie=abc"
  - id: pan123-primary
    name: "123 主力"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/Media"
    username: "13800000000"
    password: "pw1"
    auth_server_base_url: "https://custom-auth.example.com/"
media:
  local_path: "/data/strm"
"#,
    );

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(config.get_drives().len(), 4);
    assert_eq!(config.get_media_config().local_path, "/data/strm");

    let pan123_sec = &config.get_drives()[0];
    assert!(pan123_sec.enabled);
    assert_eq!(pan123_sec.normalized_remote_path(), "/Media2");
    assert_eq!(
        pan123_sec.pan123().unwrap().auth_server_base_url,
        DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL
    );

    let pan115_main = &config.get_drives()[1];
    assert_eq!(pan115_main.name, "pan115-main");
    assert!(!pan115_main.enabled);
    assert_eq!(
        pan115_main.settings,
        DriveProviderSettings::Pan115(Pan115DriveConfig {
            client_id: "cid-115".to_owned(),
            refresh_token: "rt-115".to_owned(),
            cookie: "UID=1_A; CID=2_B; SEID=3_C".to_owned(),
        })
    );

    let quark_main = &config.get_drives()[2];
    assert_eq!(
        quark_main.settings,
        DriveProviderSettings::Quark(QuarkDriveConfig {
            cookie: "qk_cookie=abc".to_owned(),
            ..QuarkDriveConfig::default()
        })
    );

    let pan123_pri = &config.get_drives()[3];
    assert_eq!(
        pan123_pri.pan123().unwrap().auth_server_base_url,
        "https://custom-auth.example.com"
    );

    let ordered_ids: Vec<&str> = config
        .app_config()
        .sorted_enabled_drives()
        .into_iter()
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(
        ordered_ids,
        vec!["pan123-primary", "quark-main", "pan123-secondary"]
    );
}

#[test]
fn drives_reject_duplicate_ids_invalid_providers_and_empty_enabled_remote_path() {
    let data_dir = TempConfigDir::new();

    data_dir.write_config(
        r#"
drives:
  - id: dup
    provider: pan123
    remote_path: "/a"
  - id: dup
    provider: quark
    remote_path: "/b"
"#,
    );
    let err = Manager::from_str(data_dir.path().to_str().unwrap())
        .err()
        .unwrap();
    assert!(err.to_string().contains("duplicate drive id"));

    data_dir.write_config(
        r#"
drives:
  - id: bad-provider
    provider: pan189
    remote_path: "/a"
"#,
    );
    assert!(Manager::from_str(data_dir.path().to_str().unwrap()).is_err());

    data_dir.write_config(
        r#"
drives:
  - id: missing-remote
    provider: pan123
    enabled: true
    remote_path: ""
"#,
    );
    let err = Manager::from_str(data_dir.path().to_str().unwrap())
        .err()
        .unwrap();
    assert!(err.to_string().contains("remote_path is empty"));

    data_dir.write_config(
        r#"
drives:
  - id: ../escape
    provider: pan123
    remote_path: "/a"
"#,
    );
    assert!(Manager::from_str(data_dir.path().to_str().unwrap()).is_err());
}

#[test]
fn sample_config_yaml_in_repo_parses_cleanly() {
    let sample_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/config.yaml");
    let yaml = fs::read_to_string(&sample_path).unwrap();
    let parsed = parse_app_config_yaml(&yaml).unwrap();
    assert_eq!(parsed.sources.sites.len(), 1);
    assert_eq!(parsed.notifications.len(), 1);
    assert!(!parsed.media.emby.is_webhook_enabled());
    assert_eq!(parsed.media.emby.get_webhook_token(), None);
}

#[test]
fn legacy_flat_top_level_keys_fail_fast_with_migration_guidance() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
pan115:
  request_interval_ms: 900
openai:
  api_key: "sk-test"
library:
  local_path: "/strm"
"#,
    );

    let err = Manager::from_str(data_dir.path().to_str().unwrap())
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("pan115 -> sources.parsers.pan115"), "{err}");
    assert!(err.contains("openai -> metadata.llm"), "{err}");
    assert!(err.contains("library -> media.local_path"), "{err}");
}

#[test]
fn ignores_legacy_pan189_and_legacy_pan123_sections_on_load() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
sources:
  parsers:
    pan115:
      request_interval_ms: 900
pan123:
  username: "13800000000"
  password: "secret"
  auth_server_base_url: "https://api.oplist.org"
pan189:
  username: "legacy@189.cn"
  password: "legacy-password"
"#,
    );

    let config = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        config.get_pan115_parser_config().get_request_interval_ms(),
        900
    );
    assert!(config.get_drives().is_empty());
}

#[test]
fn ntfy_notifications_parse_defaults_roundtrip_and_validate() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
notifications:
  - id: ntfy-default
    provider: ntfy
    enabled: true
    topic: bigbrother-alerts
  - id: ntfy-custom
    name: "自建 ntfy"
    provider: ntfy
    enabled: true
    server_url: "https://example.com/ntfy/"
    topic: media_ops
    username: " ops "
    password: " pw with space "
    title: " 媒体通知 "
    priority: 5
    tags:
      - " film "
      - ""
      - "   "
      - "bell"
  - id: ntfy-disabled
    provider: ntfy
    enabled: false
    topic: ""
"#,
    );

    let parsed = Manager::from_str(data_dir.path().to_str().unwrap()).unwrap();
    let notifications = parsed.get_notifications();
    assert_eq!(notifications.len(), 3);

    let default_cfg = notifications[0].ntfy().unwrap();
    assert_eq!(default_cfg.server_url, "https://ntfy.sh");
    assert_eq!(default_cfg.topic, "bigbrother-alerts");
    assert_eq!(default_cfg.title, "BigBrother");
    assert_eq!(default_cfg.priority, 3);
    assert!(default_cfg.tags.is_empty());

    let custom_cfg = notifications[1].ntfy().unwrap();
    assert_eq!(custom_cfg.server_url, "https://example.com/ntfy");
    assert_eq!(custom_cfg.username, "ops");
    assert_eq!(custom_cfg.password, " pw with space ");
    assert_eq!(custom_cfg.title, "媒体通知");
    assert_eq!(custom_cfg.priority, 5);
    assert_eq!(custom_cfg.tags, vec!["film".to_owned(), "bell".to_owned()]);

    // Roundtrip serialization preserves ntfy settings cleanly
    let serialized = serde_yaml::to_string(parsed.app_config()).unwrap();
    let roundtripped = parse_app_config_yaml(&serialized).unwrap();
    assert_eq!(
        roundtripped.notifications,
        parsed.app_config().notifications
    );
    assert!(
        !format!("{custom_cfg:?}").contains("pw with space"),
        "debug output leaked password"
    );

    let invalid_cases = [
        (
            "invalid scheme",
            r#"
notifications:
  - id: n1
    provider: ntfy
    server_url: "ftp://example.com"
    topic: ok
"#,
        ),
        (
            "slashes only url",
            r#"
notifications:
  - id: n1
    provider: ntfy
    server_url: "///"
    topic: ok
"#,
        ),
        (
            "enabled missing topic",
            r#"
notifications:
  - id: n1
    provider: ntfy
    enabled: true
    topic: "   "
"#,
        ),
        (
            "topic with slash",
            r#"
notifications:
  - id: n1
    provider: ntfy
    enabled: false
    topic: "a/b"
"#,
        ),
        (
            "topic with whitespace",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: "a b"
"#,
        ),
        (
            "topic with query",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: "a?b"
"#,
        ),
        (
            "topic with hash",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: "a#b"
"#,
        ),
        (
            "priority zero",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: ok
    priority: 0
"#,
        ),
        (
            "priority six",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: ok
    priority: 6
"#,
        ),
        (
            "priority negative",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: ok
    priority: -1
"#,
        ),
        (
            "conflicting token and basic",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: ok
    token: "tk_123"
    username: "alice"
    password: "pw"
"#,
        ),
        (
            "username without password",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: ok
    username: "alice"
"#,
        ),
        (
            "password without username",
            r#"
notifications:
  - id: n1
    provider: ntfy
    topic: ok
    password: "pw"
"#,
        ),
    ];

    for (label, yaml) in invalid_cases {
        assert!(
            parse_app_config_yaml(yaml).is_err(),
            "expected parse/validation failure for {label}"
        );
    }
}

#[test]
fn telegram_notification_resolve_target_handles_source_bot_reuse_and_redacts_debug() {
    let source = TelegramSourceConfig {
        enabled: false,
        bot_token: " 111:source_secret ".to_owned(),
        user_id: 1001,
        api_url: Some(" https://tg.source.example/ ".to_owned()),
    };

    // Reuse source bot with chat_id == 0 falls back to source user_id
    let reuse_fallback = TelegramNotificationConfig {
        use_source_bot: true,
        bot_token: "222:ignored".to_owned(),
        chat_id: 0,
        api_url: Some("https://ignored.example".to_owned()),
    }
    .resolve_target(&source);
    assert_eq!(reuse_fallback.bot_token, "111:source_secret");
    assert_eq!(
        reuse_fallback.api_url.as_deref(),
        Some("https://tg.source.example/")
    );
    assert_eq!(reuse_fallback.chat_id, 1001);
    assert!(!format!("{reuse_fallback:?}").contains("111:source_secret"));
    assert!(format!("{reuse_fallback:?}").contains("[REDACTED]"));

    // Reuse source bot with explicit chat_id preserves override chat_id
    let reuse_explicit_chat = TelegramNotificationConfig {
        use_source_bot: true,
        bot_token: String::new(),
        chat_id: -100999,
        api_url: None,
    }
    .resolve_target(&source);
    assert_eq!(reuse_explicit_chat.bot_token, "111:source_secret");
    assert_eq!(reuse_explicit_chat.chat_id, -100999);

    // Standalone bot never falls back to source user_id and trims empty api_url to None
    let standalone = TelegramNotificationConfig {
        use_source_bot: false,
        bot_token: " 333:standalone ".to_owned(),
        chat_id: 0,
        api_url: Some("   ".to_owned()),
    }
    .resolve_target(&source);
    assert_eq!(standalone.bot_token, "333:standalone");
    assert_eq!(standalone.api_url, None);
    assert_eq!(standalone.chat_id, 0);
}
