use std::{collections::HashSet, fmt};

pub const DEFAULT_NTFY_SERVER_URL: &str = "https://ntfy.sh";
pub const DEFAULT_NTFY_TITLE: &str = "BigBrother";
pub const DEFAULT_NTFY_PRIORITY: u8 = 3;
pub const MIN_NTFY_PRIORITY: u8 = 1;
pub const MAX_NTFY_PRIORITY: u8 = 5;

#[derive(Clone, Default, PartialEq, Eq)]
pub enum NtfyAuth {
    #[default]
    None,
    Bearer(String),
    Basic {
        username: String,
        password: String,
    },
}

impl fmt::Debug for NtfyAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Bearer(_) => f.write_str("Bearer([REDACTED])"),
            Self::Basic { username, .. } => f
                .debug_struct("Basic")
                .field("username", username)
                .field("password", &"[REDACTED]")
                .finish(),
        }
    }
}

pub fn is_valid_ntfy_topic(topic: &str) -> bool {
    !topic.is_empty()
        && !topic
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '?' | '#'))
}

pub fn normalize_ntfy_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    tags.into_iter()
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

pub fn merge_ntfy_tags(default_tags: &[String], message_tags: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for tag in default_tags.iter().chain(message_tags.iter()) {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            merged.push(trimmed.to_owned());
        }
    }
    merged
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NtfyAuthConfigError {
    Conflict,
    MissingUsername,
    MissingPassword,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NtfyServerUrlError {
    Empty,
    Malformed(String),
    UnsupportedScheme,
    MissingHost,
}

impl fmt::Display for NtfyServerUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("ntfy server_url must not be empty"),
            Self::Malformed(err) => write!(f, "ntfy server_url is not a valid URL: {err}"),
            Self::UnsupportedScheme => f.write_str("ntfy server_url must use http or https scheme"),
            Self::MissingHost => f.write_str("ntfy server_url must include a valid host"),
        }
    }
}

impl std::error::Error for NtfyServerUrlError {}

#[derive(Debug, Clone, Copy)]
pub struct NtfyConfigInput<'a> {
    pub server_url: &'a str,
    pub topic: &'a str,
    pub token: &'a str,
    pub username: &'a str,
    pub password: &'a str,
    pub title: Option<&'a str>,
    pub priority: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NtfyValidationOptions {
    pub default_empty_server_url: bool,
    pub require_topic: bool,
    pub validate_auth: bool,
}

impl Default for NtfyValidationOptions {
    fn default() -> Self {
        Self {
            default_empty_server_url: false,
            require_topic: true,
            validate_auth: true,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedNtfyConfig {
    pub server_url: String,
    pub topic: String,
    pub auth: NtfyAuth,
    pub title: String,
    pub priority: Option<u8>,
}

impl fmt::Debug for ValidatedNtfyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedNtfyConfig")
            .field("server_url", &self.server_url)
            .field("topic", &self.topic)
            .field("auth", &self.auth)
            .field("title", &self.title)
            .field("priority", &self.priority)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NtfyConfigError {
    InvalidServerUrl(NtfyServerUrlError),
    EmptyTopic,
    InvalidTopic(String),
    PriorityOutOfRange(i64),
    Auth(NtfyAuthConfigError),
}

pub fn resolve_ntfy_auth(
    token: &str,
    username: &str,
    password: &str,
) -> Result<NtfyAuth, NtfyAuthConfigError> {
    let trimmed_token = token.trim();
    let trimmed_username = username.trim();
    let has_token = !trimmed_token.is_empty();
    let has_username = !trimmed_username.is_empty();
    let has_password = !password.is_empty();

    if has_token && (has_username || has_password) {
        Err(NtfyAuthConfigError::Conflict)
    } else if has_username && !has_password {
        Err(NtfyAuthConfigError::MissingPassword)
    } else if !has_username && has_password {
        Err(NtfyAuthConfigError::MissingUsername)
    } else if has_token {
        Ok(NtfyAuth::Bearer(trimmed_token.to_owned()))
    } else if has_username && has_password {
        Ok(NtfyAuth::Basic {
            username: trimmed_username.to_owned(),
            password: password.to_owned(),
        })
    } else {
        Ok(NtfyAuth::None)
    }
}

pub fn parse_ntfy_server_url(raw: &str) -> Result<String, NtfyServerUrlError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NtfyServerUrlError::Empty);
    }
    let parsed =
        url::Url::parse(trimmed).map_err(|err| NtfyServerUrlError::Malformed(err.to_string()))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(NtfyServerUrlError::UnsupportedScheme);
    }
    if parsed.cannot_be_a_base() || parsed.host_str().is_none_or(str::is_empty) {
        return Err(NtfyServerUrlError::MissingHost);
    }
    Ok(trimmed.trim_end_matches('/').to_owned())
}

pub fn validate_ntfy_server_url(raw: &str) -> Result<String, String> {
    parse_ntfy_server_url(raw).map_err(|err| err.to_string())
}

pub fn validate_ntfy_config(
    input: &NtfyConfigInput<'_>,
    options: NtfyValidationOptions,
) -> Result<ValidatedNtfyConfig, Vec<NtfyConfigError>> {
    let mut errors = Vec::new();

    let server_url = if options.default_empty_server_url && input.server_url.trim().is_empty() {
        Some(DEFAULT_NTFY_SERVER_URL.to_owned())
    } else {
        match parse_ntfy_server_url(input.server_url) {
            Ok(url) => Some(url),
            Err(err) => {
                errors.push(NtfyConfigError::InvalidServerUrl(err));
                None
            }
        }
    };

    let topic = input.topic.trim();
    if topic.is_empty() {
        if options.require_topic {
            errors.push(NtfyConfigError::EmptyTopic);
        }
    } else if !is_valid_ntfy_topic(topic) {
        errors.push(NtfyConfigError::InvalidTopic(topic.to_owned()));
    }

    let auth = if options.validate_auth {
        match resolve_ntfy_auth(input.token, input.username, input.password) {
            Ok(auth) => Some(auth),
            Err(err) => {
                errors.push(NtfyConfigError::Auth(err));
                None
            }
        }
    } else {
        Some(NtfyAuth::None)
    };

    let priority = match input.priority {
        Some(val) => {
            if (i64::from(MIN_NTFY_PRIORITY)..=i64::from(MAX_NTFY_PRIORITY)).contains(&val) {
                Some(Some(val as u8))
            } else {
                errors.push(NtfyConfigError::PriorityOutOfRange(val));
                None
            }
        }
        None => Some(None),
    };

    if !errors.is_empty() {
        return Err(errors);
    }

    let title = input
        .title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(DEFAULT_NTFY_TITLE)
        .to_owned();

    Ok(ValidatedNtfyConfig {
        server_url: server_url.expect("validated server_url"),
        topic: topic.to_owned(),
        auth: auth.expect("validated auth"),
        title,
        priority: priority.expect("validated priority"),
    })
}

#[cfg(test)]
#[path = "ntfy_tests.rs"]
mod tests;
