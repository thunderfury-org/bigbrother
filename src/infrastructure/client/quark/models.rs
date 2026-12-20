use reqwest::{StatusCode, header::HeaderMap};
use serde::{Deserialize, Serialize};

use crate::infrastructure::client::{
    MAX_PROBE_ERROR_PAYLOAD_CHARS, RequestError, sanitize_error_message, truncate_error_payload,
};

pub const QUARK_CODE_SHARE_CANCELLED: i32 = 41012;
pub const QUARK_CODE_SHARE_TOKEN_INVALID: i32 = 41020;
pub const QUARK_CODE_ALREADY_EXISTS: i32 = 23008;
pub const QUARK_TV_ERRNO_QR_UNCONFIRMED: i32 = 11003;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuarkShareTokenPayload {
    pub stoken: String,
    pub fid_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdir_fid: Option<String>,
}

pub fn encode_share_file_token(
    stoken: &str,
    fid_token: &str,
    pdir_fid: Option<&str>,
) -> Option<String> {
    let fid_token = fid_token.trim();
    if fid_token.is_empty() {
        return None;
    }
    let stoken = stoken.trim();
    if stoken.is_empty() {
        return Some(fid_token.to_owned());
    }
    let payload = QuarkShareTokenPayload {
        stoken: stoken.to_owned(),
        fid_token: fid_token.to_owned(),
        pdir_fid: pdir_fid
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    };
    serde_json::to_string(&payload).ok()
}

pub fn decode_share_file_token(raw: &str) -> QuarkShareTokenPayload {
    let trimmed = raw.trim();
    if let Ok(payload) = serde_json::from_str::<QuarkShareTokenPayload>(trimmed)
        && !payload.fid_token.trim().is_empty()
    {
        return QuarkShareTokenPayload {
            stoken: payload.stoken.trim().to_owned(),
            fid_token: payload.fid_token.trim().to_owned(),
            pdir_fid: payload
                .pdir_fid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        };
    }
    QuarkShareTokenPayload {
        stoken: String::new(),
        fid_token: trimmed.to_owned(),
        pdir_fid: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkShareEntry {
    pub fid: String,
    pub file_name: String,
    pub size: u64,
    pub share_fid_token: String,
    pub is_dir: bool,
    pub md5: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkFile {
    pub fid: String,
    pub file_name: String,
    pub size: u64,
    pub is_dir: bool,
    pub md5: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkUserInfo {
    pub nickname: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct WebEnvelope<T> {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub code: i32,
    #[serde(default)]
    pub message: String,
    pub data: Option<T>,
    pub metadata: Option<WebMetadata>,
}

#[derive(Debug, Deserialize, Default)]
pub(super) struct WebMetadata {
    #[serde(default, rename = "_total")]
    pub total: usize,
}

#[derive(Debug, Deserialize)]
pub(super) struct ShareTokenData {
    pub stoken: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ShareDetailData {
    #[serde(default)]
    pub list: Vec<RawWebFileItem>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SortListData {
    #[serde(default)]
    pub list: Vec<RawWebFileItem>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RawWebFileItem {
    pub fid: String,
    pub file_name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub share_fid_token: String,
    #[serde(default)]
    pub dir: bool,
    #[serde(default)]
    pub file: Option<bool>,
    #[serde(default)]
    pub md5: Option<String>,
}

impl RawWebFileItem {
    pub(super) fn is_directory(&self) -> bool {
        self.dir || self.file == Some(false)
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct MkdirData {
    #[serde(default)]
    pub fid: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TaskStartData {
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub finish: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct TaskStatusData {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub save_as: Option<TaskSaveAsData>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TaskSaveAsData {
    #[serde(default)]
    pub save_as_top_fids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct WebDownloadItem {
    #[serde(default)]
    pub fid: String,
    #[serde(default)]
    pub download_url: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvEnvelope<T> {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub errno: i32,
    #[serde(default)]
    pub error_info: String,
    pub data: Option<T>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvAuthorizeResp {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub errno: i32,
    #[serde(default)]
    pub error_info: String,
    #[serde(default)]
    pub qr_data: String,
    #[serde(default)]
    pub query_token: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvCodeResp {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub errno: i32,
    #[serde(default)]
    pub error_info: String,
    #[serde(default)]
    pub code: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvTokenServerResp {
    #[serde(default)]
    pub code: i32,
    #[serde(default)]
    pub message: String,
    pub data: Option<TvTokenData>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvTokenData {
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub errno: i32,
    #[serde(default)]
    pub error_info: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_in: i64,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvFilesData {
    #[serde(default)]
    pub total_count: usize,
    #[serde(default)]
    pub files: Vec<RawTvFileItem>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RawTvFileItem {
    pub fid: String,
    pub filename: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub isdir: i32,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvDownloadData {
    #[serde(default)]
    pub download_url: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvStreamingData {
    #[serde(default)]
    pub video_info: Vec<TvStreamingVideoItem>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvStreamingVideoItem {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub trans_status: String,
    #[serde(default)]
    pub accessable: Option<i32>,
    #[serde(default)]
    pub size: u64,
}

pub(super) fn select_raw_streaming_url(items: &[TvStreamingVideoItem]) -> Option<String> {
    let mut best: Option<(&str, u64)> = None;
    for item in items {
        let url = item.url.trim();
        if url.is_empty() {
            continue;
        }
        if !item.trans_status.trim().eq_ignore_ascii_case("raw") {
            continue;
        }
        if item.accessable.unwrap_or(1) != 1 {
            continue;
        }
        if item.format.trim().eq_ignore_ascii_case("m3u8") || is_m3u8_url(url) {
            continue;
        }
        if best.is_none_or(|(_, best_size)| item.size > best_size) {
            best = Some((url, item.size));
        }
    }
    best.map(|(url, _)| url.to_owned())
}

fn is_m3u8_url(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.to_ascii_lowercase().ends_with(".m3u8")
}

#[derive(Debug, Deserialize)]
pub(super) struct TvUserInfoData {
    #[serde(default)]
    pub nickname: String,
}

pub(super) fn is_tv_qr_expired(error_info: &str) -> bool {
    let lower = error_info.trim().to_ascii_lowercase();
    lower.contains("expire") || error_info.contains("过期") || error_info.contains("失效")
}

pub(super) fn is_tv_qr_waiting(errno: i32, error_info: &str) -> bool {
    if errno == QUARK_TV_ERRNO_QR_UNCONFIRMED {
        return true;
    }
    let lower = error_info.trim().to_ascii_lowercase();
    error_info.contains("未确认")
        || error_info.contains("未扫码")
        || error_info.contains("已扫码")
        || error_info.contains("等待")
        || lower.contains("waiting")
        || lower.contains("unconfirmed")
}

pub(super) fn is_tv_token_invalid(status: i32, errno: i32, error_info: &str) -> bool {
    if status == -1 && matches!(errno, 10001 | 11001) {
        return true;
    }
    let lower = error_info.trim().to_ascii_lowercase();
    !lower.is_empty()
        && (lower.contains("access token")
            || lower.contains("access_token")
            || lower.contains("token无效")
            || lower.contains("token 无效")
            || lower.contains("invalid token")
            || lower.contains("token expired"))
}

fn is_web_auth_error_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("login")
        || lower.contains("cookie")
        || message.contains("未登录")
        || message.contains("登录失效")
        || message.contains("登录过期")
}

pub(super) fn map_web_api_error(status: i32, code: i32, message: &str, api: &str) -> RequestError {
    if status == 401 || matches!(code, 31001..=31004) {
        return RequestError::Unauthorized;
    }
    if code == QUARK_CODE_SHARE_CANCELLED {
        return RequestError::ShareCancelled(message.to_owned());
    }
    if code == QUARK_CODE_ALREADY_EXISTS || message.contains("同名冲突") {
        return RequestError::AlreadyExists;
    }
    if status == 404 || matches!(code, 31006 | 41008 | 41010) {
        return RequestError::NotFound(format!("quark {api} not found (code {code}): {message}"));
    }
    if status == 429 {
        return RequestError::TooManyRequests;
    }
    if is_web_auth_error_message(message) {
        return RequestError::Unauthorized;
    }
    if status >= 500 {
        return RequestError::ServerError(format!("quark {api} failed (code {code}): {message}"));
    }
    RequestError::Other(format!(
        "quark {api} failed (status {status}, code {code}): {message}"
    ))
}

pub(super) fn map_tv_api_error(
    status: i32,
    errno: i32,
    error_info: &str,
    api: &str,
) -> RequestError {
    if status == 401 || status == 403 || is_tv_token_invalid(status, errno, error_info) {
        return RequestError::Unauthorized;
    }
    if status == 404 {
        return RequestError::NotFound(format!(
            "quark tv {api} not found (errno {errno}): {error_info}"
        ));
    }
    if status == 429 {
        return RequestError::TooManyRequests;
    }
    if status >= 500 {
        return RequestError::ServerError(format!(
            "quark tv {api} failed (errno {errno}): {error_info}"
        ));
    }
    RequestError::Other(format!(
        "quark tv {api} failed (status {status}, errno {errno}): {error_info}"
    ))
}

pub(super) fn map_http_status_error(
    status: StatusCode,
    url: &str,
    body: &str,
    secrets: &[&str],
) -> RequestError {
    map_http_status_error_inner(status, url, body, secrets, true)
}

pub(super) fn map_web_http_status_error(
    status: StatusCode,
    url: &str,
    body: &str,
    secrets: &[&str],
) -> RequestError {
    map_http_status_error_inner(status, url, body, secrets, false)
}

fn map_http_status_error_inner(
    status: StatusCode,
    url: &str,
    body: &str,
    secrets: &[&str],
    treat_all_403_as_unauthorized: bool,
) -> RequestError {
    if status == StatusCode::UNAUTHORIZED
        || (status == StatusCode::FORBIDDEN
            && (treat_all_403_as_unauthorized || is_web_auth_error_message(body)))
    {
        return RequestError::Unauthorized;
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return RequestError::TooManyRequests;
    }
    let sanitized_url = sanitize_error_message(url, secrets);
    let sanitized_body = truncate_error_payload(
        &sanitize_error_message(body, secrets),
        MAX_PROBE_ERROR_PAYLOAD_CHARS,
    );
    if status == StatusCode::NOT_FOUND {
        return RequestError::NotFound(format!(
            "quark http 404 for {sanitized_url}: {sanitized_body}"
        ));
    }
    if status == StatusCode::FORBIDDEN {
        return RequestError::Other(format!(
            "quark http 403 for {sanitized_url}: {sanitized_body}"
        ));
    }
    if status.is_server_error() {
        return RequestError::ServerError(format!(
            "quark http {status} for {sanitized_url}: {sanitized_body}"
        ));
    }
    RequestError::BadRequest(format!(
        "quark http {status} for {sanitized_url}: {sanitized_body}"
    ))
}

pub(super) fn map_reqwest_error(err: reqwest::Error, secrets: &[&str]) -> RequestError {
    let is_timeout = err.is_timeout();
    let is_connect = err.is_connect();
    let sanitized = sanitize_error_message(&err.without_url().to_string(), secrets);
    if is_timeout {
        RequestError::Timeout(sanitized)
    } else if is_connect {
        RequestError::ConnectError(sanitized)
    } else {
        RequestError::Other(sanitized)
    }
}

/// Decodes a Quark MD5 field only if it represents a valid 32-hex MD5 (plain hex or 16-byte base64).
pub fn decode_valid_md5(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_valid_hex_md5(trimmed) {
        return Some(trimmed.to_ascii_lowercase());
    }
    use base64::Engine;
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(trimmed)
        && bytes.len() == 16
    {
        return Some(hex::encode(bytes));
    }
    None
}

pub fn is_valid_hex_md5(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn unescape_basic_html_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_owned();
    }
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
}

pub(super) fn extract_set_cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    for raw in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(text) = raw.to_str() else {
            continue;
        };
        let first_pair = text.split(';').next().unwrap_or("").trim();
        if let Some(val) = first_pair.strip_prefix(&prefix) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

pub(super) fn merge_cookie_value(cookie_header: &str, name: &str, new_value: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut replaced = false;
    for segment in cookie_header.split(';') {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == name
        {
            if !replaced {
                parts.push(format!("{name}={new_value}"));
                replaced = true;
            }
        } else {
            parts.push(trimmed.to_owned());
        }
    }
    if !replaced {
        parts.push(format!("{name}={new_value}"));
    }
    parts.join("; ")
}

/// Pure-Rust RFC 1321 MD5 returning lowercase 32-char hex.
/// Used for Quark TV OpenAPI `req_id` and auto-generated `device_id`.
pub(super) fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let offset = i * 4;
            *word = u32::from_le_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    digest[0..4].copy_from_slice(&a0.to_le_bytes());
    digest[4..8].copy_from_slice(&b0.to_le_bytes());
    digest[8..12].copy_from_slice(&c0.to_le_bytes());
    digest[12..16].copy_from_slice(&d0.to_le_bytes());
    hex::encode(digest)
}
