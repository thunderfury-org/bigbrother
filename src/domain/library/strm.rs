use std::collections::HashMap;

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrmTarget {
    MediaFile { library_file_id: i64 },
    LegacyFile { file_id: String },
}

pub fn build_media_file_strm_url(
    strm_download_url: &str,
    logical_rel_path: &str,
    library_file_id: i64,
) -> String {
    let base = strm_download_url.trim_end_matches('/');
    let rel = logical_rel_path.trim_start_matches('/');
    if rel.is_empty() {
        format!("{base}?media_file_id={library_file_id}")
    } else {
        let escaped = escape_strm_path_suffix(rel);
        format!("{base}/{escaped}?media_file_id={library_file_id}")
    }
}

pub fn build_legacy_strm_url(
    strm_download_url: &str,
    remote_file_path: &str,
    file_id: &str,
) -> String {
    let base = strm_download_url.trim_end_matches('/');
    let rel = remote_file_path.trim_start_matches('/');
    if rel.is_empty() {
        format!("{base}?file_id={file_id}")
    } else {
        let escaped = escape_strm_path_suffix(rel);
        format!("{base}/{escaped}?file_id={file_id}")
    }
}

// Interim ADR-0006 (#217): consumed by #218/#219 sync and import `.strm` verification.
#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_strm_target(raw: &str) -> Option<StrmTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return None;
    }
    let url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Url::parse(trimmed).ok()?
    } else {
        Url::parse("http://localhost").ok()?.join(trimmed).ok()?
    };
    parse_strm_target_from_url(&url)
}

pub fn parse_strm_target_from_url(url: &Url) -> Option<StrmTarget> {
    if let Some((_, raw_media_id)) = url.query_pairs().find(|(key, _)| key == "media_file_id") {
        return parse_positive_library_file_id(raw_media_id.as_ref())
            .map(|library_file_id| StrmTarget::MediaFile { library_file_id });
    }

    url.query_pairs()
        .find(|(key, _)| key == "file_id")
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(|file_id| StrmTarget::LegacyFile { file_id })
}

pub fn parse_strm_target_from_query_params(
    params: &HashMap<String, String>,
) -> Result<StrmTarget, &'static str> {
    if let Some(raw_media_id) = params.get("media_file_id") {
        let library_file_id =
            parse_positive_library_file_id(raw_media_id).ok_or("media_file_id is invalid")?;
        return Ok(StrmTarget::MediaFile { library_file_id });
    }

    let Some(file_id) = params
        .get("file_id")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        return Err("media_file_id or file_id is required");
    };

    Ok(StrmTarget::LegacyFile {
        file_id: file_id.to_owned(),
    })
}

fn parse_positive_library_file_id(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let id = trimmed.parse::<i64>().ok()?;
    (id > 0).then_some(id)
}

fn escape_strm_path_suffix(rel: &str) -> String {
    if !rel.contains(['#', '?']) {
        return rel.to_owned();
    }
    let mut out = String::with_capacity(rel.len());
    for ch in rel.chars() {
        match ch {
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_and_parse_media_file_strm_url_preserves_logical_path_suffix() {
        let url = build_media_file_strm_url(
            "http://bb.example:3100/d/",
            "/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.mkv",
            42,
        );
        assert_eq!(
            url,
            "http://bb.example:3100/d/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.mkv?media_file_id=42"
        );
        assert_eq!(
            parse_strm_target(&url),
            Some(StrmTarget::MediaFile {
                library_file_id: 42
            })
        );
    }

    #[test]
    fn build_and_parse_media_file_strm_url_escapes_hash_and_question_in_path() {
        let url = build_media_file_strm_url("http://bb.example:3100/d", "电影/Who Am I? #1.mkv", 7);
        assert_eq!(
            url,
            "http://bb.example:3100/d/电影/Who Am I%3F %231.mkv?media_file_id=7"
        );
        assert_eq!(
            parse_strm_target(&url),
            Some(StrmTarget::MediaFile { library_file_id: 7 })
        );
    }

    #[test]
    fn parse_strm_target_supports_legacy_and_rejects_invalid() {
        assert_eq!(
            parse_strm_target("/d/movies/Inception.mkv?file_id=99"),
            Some(StrmTarget::LegacyFile {
                file_id: "99".to_owned()
            })
        );
        assert_eq!(parse_strm_target("/d/movie.mkv?media_file_id=0"), None);
        assert_eq!(parse_strm_target("/d/movie.mkv?media_file_id=-1"), None);
        assert_eq!(parse_strm_target("/d/movie.mkv?media_file_id=abc"), None);
        assert_eq!(
            parse_strm_target("/d/movie.mkv?media_file_id=abc&file_id=42"),
            None
        );
        assert_eq!(parse_strm_target("//evil.example/d/a.mkv?file_id=1"), None);
    }

    #[test]
    fn parse_strm_target_from_query_params_reports_clear_errors() {
        let mut params = HashMap::new();
        assert_eq!(
            parse_strm_target_from_query_params(&params),
            Err("media_file_id or file_id is required")
        );

        params.insert("media_file_id".to_owned(), "not-int".to_owned());
        assert_eq!(
            parse_strm_target_from_query_params(&params),
            Err("media_file_id is invalid")
        );

        params.insert("media_file_id".to_owned(), "15".to_owned());
        assert_eq!(
            parse_strm_target_from_query_params(&params),
            Ok(StrmTarget::MediaFile {
                library_file_id: 15
            })
        );
    }
}
