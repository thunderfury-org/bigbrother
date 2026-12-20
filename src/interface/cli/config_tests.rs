use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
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
fn emby_notify_defaults_to_disabled() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let emby = config.get_emby_config();

    assert!(!emby.is_enabled());
    assert_eq!(emby.get_server_url(), None);
    assert_eq!(emby.get_api_key(), None);
    assert_eq!(emby.get_local_prefix(), "");
    assert_eq!(emby.get_emby_prefix(), "");
}

#[test]
fn emby_notify_parses_enabled_config() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
emby:
  enable: true
  server_url: http://emby.example:8096/
  api_key: secret
  path_mapping:
    local_prefix: /data/media
    emby_prefix: /media
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let emby = config.get_emby_config();

    assert!(emby.is_enabled());
    assert_eq!(
        emby.get_server_url().as_deref(),
        Some("http://emby.example:8096")
    );
    assert_eq!(emby.get_api_key(), Some("secret"));
    assert_eq!(emby.get_local_prefix(), "/data/media");
    assert_eq!(emby.get_emby_prefix(), "/media");
}

#[test]
fn emby_proxy_defaults_to_disabled() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();

    assert!(!config.get_emby_proxy_config().is_enabled());
    assert_eq!(config.get_emby_proxy_config().get_addr(), "0.0.0.0:8097");
}

#[test]
fn emby_proxy_empty_section_uses_defaults() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
emby_proxy: {}
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let emby_proxy = config.get_emby_proxy_config();

    assert!(!emby_proxy.is_enabled());
    assert_eq!(emby_proxy.get_addr(), "0.0.0.0:8097");
}

#[test]
fn emby_proxy_parses_enabled_config() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
emby_proxy:
  enable: true
  host: 127.0.0.1
  port: 18097
  upstream_base_url: http://emby.example:8096/
  api_key: secret
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let emby_proxy = config.get_emby_proxy_config();

    assert!(emby_proxy.is_enabled());
    assert_eq!(emby_proxy.get_addr(), "127.0.0.1:18097");
    assert_eq!(
        emby_proxy.get_upstream_base_url().unwrap(),
        "http://emby.example:8096"
    );
    assert_eq!(emby_proxy.get_api_key(), Some("secret"));
}

#[test]
fn console_defaults_to_enabled_on_port_3200() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");
    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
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

    let config = Manager::try_from(root.to_str().unwrap()).unwrap();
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
    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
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
    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let console = config.get_console_config();
    assert!(console.is_enabled());
    assert_eq!(console.get_addr(), "0.0.0.0:3300");
}

#[test]
fn media_server_empty_advertise_base_url_falls_back_to_host_port() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
media_server:
  host: 127.0.0.1
  port: 3105
  advertise_base_url: ""
  strm_path_prefix: ""
"#,
    );
    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let ms = config.get_media_server_config();
    assert_eq!(ms.get_custom_advertise_base_url(), None);
    assert_eq!(ms.get_advertise_base_url(), "http://127.0.0.1:3105");
    assert_eq!(ms.get_strm_path_prefix(), "/d");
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
    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let console = config.get_console_config();
    assert!(console.is_enabled());
    assert_eq!(console.get_addr(), "127.0.0.1:18200");
}

#[test]
fn pan115_request_interval_defaults_to_zero() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();

    assert_eq!(config.get_pan115_config().get_request_interval_ms(), 1500);
}

#[test]
fn pan115_request_interval_parses_from_config() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
pan115:
  request_interval_ms: 900
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();

    assert_eq!(config.get_pan115_config().get_request_interval_ms(), 900);
}

#[test]
fn pan1_defaults_to_community_site() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let pan1 = config.get_pan1_config();
    assert_eq!(pan1.base_url, "https://123panfx.com");
    assert!(pan1.cookie.is_empty());
    assert_eq!(pan1.reply_message, "感谢分享,太棒了！");
}

#[test]
fn drives_default_to_empty_list() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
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
library:
  local_path: "/data/strm"
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(config.get_drives().len(), 4);
    assert_eq!(config.get_library_config().local_path, "/data/strm");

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
    let err = Manager::try_from(data_dir.path().to_str().unwrap())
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
    assert!(Manager::try_from(data_dir.path().to_str().unwrap()).is_err());

    data_dir.write_config(
        r#"
drives:
  - id: missing-remote
    provider: pan123
    enabled: true
    remote_path: ""
"#,
    );
    let err = Manager::try_from(data_dir.path().to_str().unwrap())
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
    assert!(Manager::try_from(data_dir.path().to_str().unwrap()).is_err());
}

#[test]
fn sample_config_yaml_in_repo_parses_cleanly() {
    let sample_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/config.yaml");
    let yaml = fs::read_to_string(&sample_path).unwrap();
    let parsed: AppConfig = serde_yaml::from_str(&yaml).unwrap();
    validate_drives_config(&parsed.drives).unwrap();
}

#[test]
fn telegram_config_defaults_api_url_to_none() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config("");

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let telegram = config.get_telegram_config();
    assert_eq!(telegram.get_api_url(), None);
}

#[test]
fn telegram_config_parses_custom_api_url() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
telegram:
  bot_token: "123456:dummy_token"
  user_id: 123
  api_url: "http://127.0.0.1:8081/"
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let telegram = config.get_telegram_config();
    assert_eq!(telegram.get_api_url(), Some("http://127.0.0.1:8081/"));
}

#[test]
fn telegram_config_ignores_empty_or_whitespace_api_url() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
telegram:
  bot_token: "123456:dummy_token"
  user_id: 123
  api_url: "   "
"#,
    );

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    let telegram = config.get_telegram_config();
    assert_eq!(telegram.get_api_url(), None);
}

#[test]
fn ignores_legacy_pan189_and_legacy_pan123_sections_on_load() {
    let data_dir = TempConfigDir::new();
    data_dir.write_config(
        r#"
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

    let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
    assert_eq!(config.get_pan115_config().get_request_interval_ms(), 900);
    assert!(config.get_drives().is_empty());
}
