use std::fmt;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NtfyAuthConfigError {
    Conflict,
    MissingUsername,
    MissingPassword,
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

pub fn validate_ntfy_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("ntfy server_url must not be empty".to_owned());
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|err| format!("ntfy server_url is not a valid URL: {err}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("ntfy server_url must use http or https scheme".to_owned());
    }
    if parsed.cannot_be_a_base() || parsed.host_str().is_none_or(str::is_empty) {
        return Err("ntfy server_url must include a valid host".to_owned());
    }
    Ok(trimmed.trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_auth_redacts_secrets() {
        let bearer = format!("{:?}", NtfyAuth::Bearer("super-secret-tok".to_owned()));
        assert!(!bearer.contains("super-secret-tok"));
        assert!(bearer.contains("[REDACTED]"));

        let basic = format!(
            "{:?}",
            NtfyAuth::Basic {
                username: "alice".to_owned(),
                password: "super-secret-password".to_owned(),
            }
        );
        assert!(basic.contains("alice"));
        assert!(!basic.contains("super-secret-password"));
        assert!(basic.contains("[REDACTED]"));
    }

    #[test]
    fn topic_tags_and_url_helpers_validate_and_normalize() {
        assert!(is_valid_ntfy_topic("bigbrother_alerts-1"));
        assert!(!is_valid_ntfy_topic(""));
        assert!(!is_valid_ntfy_topic("bad topic"));
        assert!(!is_valid_ntfy_topic("bad/topic"));
        assert!(!is_valid_ntfy_topic("bad?topic"));
        assert!(!is_valid_ntfy_topic("bad#topic"));

        assert_eq!(
            normalize_ntfy_tags(vec![
                "  film ".to_owned(),
                "".to_owned(),
                "   ".to_owned(),
                "warning".to_owned()
            ]),
            vec!["film".to_owned(), "warning".to_owned()]
        );

        assert_eq!(
            validate_ntfy_server_url(" https://example.com/ntfy/ ").unwrap(),
            "https://example.com/ntfy"
        );
        assert!(validate_ntfy_server_url("").is_err());
        assert!(validate_ntfy_server_url("///").is_err());
        assert!(validate_ntfy_server_url("ftp://example.com").is_err());
        assert!(validate_ntfy_server_url("not-a-url").is_err());
    }
}
