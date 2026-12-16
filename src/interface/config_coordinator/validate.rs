use std::net::IpAddr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum SecretUpdate {
    #[default]
    Keep,
    Set {
        value: String,
    },
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FieldValidationError {
    pub field: String,
    pub message: String,
}

pub(super) fn apply_optional_secret_update(
    target: &mut Option<String>,
    update: SecretUpdate,
    field: &str,
    errors: &mut Vec<FieldValidationError>,
) -> bool {
    let mut current = target.as_deref().map(str::trim).unwrap_or("").to_owned();
    let ok = apply_secret_update(&mut current, update, field, true, errors);
    *target = if current.is_empty() {
        None
    } else {
        Some(current)
    };
    ok
}

pub(super) fn apply_secret_update(
    target: &mut String,
    update: SecretUpdate,
    field: &str,
    trim_value: bool,
    errors: &mut Vec<FieldValidationError>,
) -> bool {
    match update {
        SecretUpdate::Keep => true,
        SecretUpdate::Clear => {
            target.clear();
            true
        }
        SecretUpdate::Set { value } => {
            let next = if trim_value {
                value.trim().to_owned()
            } else {
                value
            };
            if next.is_empty() {
                errors.push(FieldValidationError {
                    field: field.to_owned(),
                    message: "新值不能为空；如需清空请使用清除操作".to_owned(),
                });
                false
            } else {
                *target = next;
                true
            }
        }
    }
}

pub(super) fn validate_http_url(
    raw: &str,
    field: &str,
    allow_empty: bool,
    trim_trailing_slash: bool,
) -> Result<Option<String>, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if allow_empty {
            Ok(None)
        } else {
            Err(FieldValidationError {
                field: field.to_owned(),
                message: format!("{field} 不能为空"),
            })
        };
    }

    let parsed = url::Url::parse(trimmed).map_err(|err| FieldValidationError {
        field: field.to_owned(),
        message: format!("{field} 不是合法 URL: {err}"),
    })?;

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: format!("{field} 仅支持 http 或 https 协议"),
        });
    }

    if parsed.cannot_be_a_base() || parsed.host_str().is_none_or(str::is_empty) {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: format!("{field} 必须包含有效主机名"),
        });
    }

    let normalized = if trim_trailing_slash {
        trimmed.trim_end_matches('/').to_owned()
    } else {
        trimmed.to_owned()
    };
    Ok(Some(normalized))
}

pub(super) fn validate_port(port: i64, field: &str) -> Result<u16, FieldValidationError> {
    if !(1..=65535).contains(&port) {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "端口必须在 1 到 65535 之间".to_owned(),
        });
    }
    Ok(port as u16)
}

pub(super) fn validate_host(raw: &str, field: &str) -> Result<String, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "监听主机地址不能为空".to_owned(),
        });
    }
    if trimmed.parse::<IpAddr>().is_ok() {
        return Ok(trimmed.to_owned());
    }
    let valid_hostname = trimmed.len() <= 253
        && !trimmed.starts_with('.')
        && !trimmed.ends_with('.')
        && !trimmed.starts_with('-')
        && !trimmed.ends_with('-')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !valid_hostname {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "监听主机必须是合法 IP 或主机名（不含协议头与端口）".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

pub(super) fn validate_strm_path_prefix(
    raw: &str,
    field: &str,
) -> Result<String, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀不能为空".to_owned(),
        });
    }
    if !trimmed.starts_with('/') {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀必须以 / 开头（例如 /d）".to_owned(),
        });
    }
    let normalized = trimmed.trim_end_matches('/');
    if normalized.len() < 2 {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀不能仅为 /（例如请使用 /d）".to_owned(),
        });
    }
    if normalized.contains("//")
        || normalized
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#'))
    {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀不能包含空白、连续斜杠、? 或 #".to_owned(),
        });
    }
    Ok(normalized.to_owned())
}

pub(super) fn validate_path_value(raw: &str, field: &str) -> Result<String, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.contains('\0') {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: format!("{field} 不能包含空字符"),
        });
    }
    Ok(trimmed.to_owned())
}
