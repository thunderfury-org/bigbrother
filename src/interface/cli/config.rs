use serde::Deserialize;

use crate::error::AppError;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "snake_case")]
struct AppConfig {
    pub media_server: MediaServerConfig,
    pub emby: EmbyConfig,
    pub emby_proxy: EmbyProxyConfig,
    pub console: ConsoleConfig,
    pub pan115: Pan115Config,
    pub pan123: Pan123Config,
    pub pan1: Pan1Config,
    pub tmdb: TmdbConfig,
    pub openai: OpenaiConfig,
    pub telegram: TelegramConfig,
    pub library: LibraryConfig,
}

#[derive(Debug, Default, Deserialize)]
pub struct MediaServerConfig {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub advertise_base_url: Option<String>,
    pub strm_path_prefix: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbyConfig {
    pub enable: bool,
    pub server_url: Option<String>,
    pub api_key: Option<String>,
    pub path_mapping: EmbyPathMappingConfig,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbyPathMappingConfig {
    pub local_prefix: String,
    pub emby_prefix: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmbyProxyConfig {
    pub enable: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub upstream_base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ConsoleConfig {
    pub enable: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Pan115Config {
    pub request_interval_ms: u64,
}

impl Default for Pan115Config {
    fn default() -> Self {
        Self {
            request_interval_ms: 1500,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Pan123Config {
    pub username: String,
    pub password: String,
    pub auth_server_base_url: String,
}

impl Default for Pan123Config {
    fn default() -> Self {
        Self {
            username: String::new(),
            password: String::new(),
            auth_server_base_url: "https://api.oplist.org".to_string(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Pan1Config {
    pub base_url: String,
    pub cookie: String,
    pub reply_message: String,
}

impl Default for Pan1Config {
    fn default() -> Self {
        Self {
            base_url: "https://123panfx.com".to_string(),
            cookie: String::new(),
            reply_message: "感谢分享,太棒了！".to_string(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct LibraryConfig {
    pub remote_path: String,
    pub local_path: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct TelegramConfig {
    pub bot_token: String,
    pub user_id: i64,
    pub api_url: Option<String>,
}

impl TelegramConfig {
    pub fn get_api_url(&self) -> Option<&str> {
        self.api_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct TmdbConfig {
    pub api_key: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct OpenaiConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

impl OpenaiConfig {
    pub fn is_configured(&self) -> bool {
        !self.api_key.is_empty() && !self.base_url.is_empty() && !self.model.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct Manager {
    data_dir: String,
    app_config: Box<AppConfig>,
}

impl Manager {
    pub fn get_log_dir(&self) -> String {
        format!("{}/log", self.data_dir.as_str())
    }

    pub fn get_cache_dir(&self) -> String {
        format!("{}/cache", self.data_dir.as_str())
    }

    pub fn get_db_dir(&self) -> String {
        format!("{}/db", self.data_dir.as_str())
    }

    pub fn get_media_server_config(&self) -> &MediaServerConfig {
        &self.app_config.media_server
    }

    pub fn get_emby_config(&self) -> &EmbyConfig {
        &self.app_config.emby
    }

    pub fn get_emby_proxy_config(&self) -> &EmbyProxyConfig {
        &self.app_config.emby_proxy
    }

    pub fn get_console_config(&self) -> &ConsoleConfig {
        &self.app_config.console
    }

    pub fn get_pan123_config(&self) -> &Pan123Config {
        &self.app_config.pan123
    }

    pub fn get_pan1_config(&self) -> &Pan1Config {
        &self.app_config.pan1
    }

    pub fn get_pan115_config(&self) -> &Pan115Config {
        &self.app_config.pan115
    }

    pub fn get_tmdb_config(&self) -> &TmdbConfig {
        &self.app_config.tmdb
    }

    pub fn get_openai_config(&self) -> &OpenaiConfig {
        &self.app_config.openai
    }

    pub fn get_telegram_config(&self) -> &TelegramConfig {
        &self.app_config.telegram
    }

    pub fn get_library_config(&self) -> &LibraryConfig {
        &self.app_config.library
    }
}

impl TryFrom<&str> for Manager {
    type Error = AppError;

    fn try_from(data_dir: &str) -> Result<Self, Self::Error> {
        if data_dir.is_empty() {
            return Err(AppError::InvalidParameter(
                "config dir is empty".to_string(),
            ));
        }

        let config_file = format!("{data_dir}/config/config.yaml");
        if !std::fs::exists(config_file.as_str())? {
            return Ok(Self {
                data_dir: data_dir.to_owned(),
                app_config: Box::new(AppConfig::default()),
            });
        }

        match serde_yaml::from_str(std::fs::read_to_string(config_file.as_str())?.as_str()) {
            Ok(config) => Ok(Self {
                data_dir: data_dir.to_owned(),
                app_config: Box::new(config),
            }),
            Err(e) => Err(AppError::InvalidParameter(format!(
                "parse config file error, {}",
                e
            ))),
        }
    }
}

impl MediaServerConfig {
    #[inline]
    fn get_host(&self) -> &str {
        self.host.as_deref().unwrap_or("0.0.0.0")
    }

    #[inline]
    fn get_port(&self) -> u16 {
        self.port.unwrap_or(3100)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }

    pub fn get_advertise_base_url(&self) -> String {
        self.advertise_base_url.as_ref().map_or_else(
            || format!("http://{}", self.get_addr()),
            |u| u.trim_end_matches('/').to_owned(),
        )
    }

    pub fn get_strm_path_prefix(&self) -> &str {
        self.strm_path_prefix.as_deref().unwrap_or("/d")
    }

    pub fn get_strm_download_url(&self) -> String {
        format!(
            "{}{}",
            self.get_advertise_base_url(),
            self.get_strm_path_prefix()
        )
    }
}

impl EmbyConfig {
    pub fn is_enabled(&self) -> bool {
        self.enable
    }

    pub fn get_server_url(&self) -> Option<String> {
        self.server_url
            .as_ref()
            .map(|url| url.trim_end_matches('/').to_owned())
            .filter(|url| !url.is_empty())
    }

    pub fn get_api_key(&self) -> Option<&str> {
        self.api_key.as_deref().filter(|value| !value.is_empty())
    }

    pub fn get_local_prefix(&self) -> &str {
        self.path_mapping.local_prefix.as_str()
    }

    pub fn get_emby_prefix(&self) -> &str {
        self.path_mapping.emby_prefix.as_str()
    }
}

impl EmbyProxyConfig {
    pub fn is_enabled(&self) -> bool {
        self.enable
    }

    fn get_host(&self) -> &str {
        self.host.as_deref().unwrap_or("0.0.0.0")
    }

    fn get_port(&self) -> u16 {
        self.port.unwrap_or(8097)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }

    pub fn get_upstream_base_url(&self) -> Option<String> {
        self.upstream_base_url
            .as_ref()
            .map(|url| url.trim_end_matches('/').to_owned())
            .filter(|url| !url.is_empty())
    }

    pub fn get_api_key(&self) -> Option<&str> {
        self.api_key.as_deref().filter(|value| !value.is_empty())
    }
}

impl ConsoleConfig {
    pub fn is_enabled(&self) -> bool {
        self.enable
    }

    fn get_host(&self) -> &str {
        self.host.as_deref().unwrap_or("0.0.0.0")
    }

    fn get_port(&self) -> u16 {
        self.port.unwrap_or(3200)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }
}

impl Pan115Config {
    pub fn get_request_interval_ms(&self) -> u64 {
        self.request_interval_ms
    }
}

#[cfg(test)]
mod tests {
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
    fn console_defaults_to_disabled_on_port_3200() {
        let data_dir = TempConfigDir::new();
        data_dir.write_config("");
        let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
        let console = config.get_console_config();
        assert!(!console.is_enabled());
        assert_eq!(console.get_addr(), "0.0.0.0:3200");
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
    fn pan123_defaults_to_auth_server_url() {
        let data_dir = TempConfigDir::new();
        data_dir.write_config("");

        let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
        let pan123 = config.get_pan123_config();
        assert_eq!(pan123.auth_server_base_url, "https://api.oplist.org");
        assert!(pan123.username.is_empty());
        assert!(pan123.password.is_empty());
    }

    #[test]
    fn pan123_parses_from_config() {
        let data_dir = TempConfigDir::new();
        data_dir.write_config(
            r#"
pan123:
  username: "13800000000"
  password: "mypassword"
  auth_server_base_url: "https://custom-auth.example.com"
"#,
        );

        let config = Manager::try_from(data_dir.path().to_str().unwrap()).unwrap();
        let pan123 = config.get_pan123_config();
        assert_eq!(pan123.username, "13800000000");
        assert_eq!(pan123.password, "mypassword");
        assert_eq!(
            pan123.auth_server_base_url,
            "https://custom-auth.example.com"
        );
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
    fn ignores_legacy_pan189_section_on_load() {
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
        assert_eq!(config.get_pan123_config().username, "13800000000");
        assert_eq!(config.get_pan123_config().password, "secret");
    }
}
