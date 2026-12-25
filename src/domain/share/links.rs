use url::Url;

use crate::domain::import_record::ImportSourceKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkShareParts {
    pub pwd_id: String,
    pub passcode: String,
    pub start_pdir_fid: String,
    pub start_pdir_path: String,
}

pub fn share_provider_kind(url: &Url) -> Option<ImportSourceKind> {
    if parse_pan123_share_parts(url).is_some() {
        Some(ImportSourceKind::Pan123)
    } else if parse_pan115_share_parts(url).is_some() {
        Some(ImportSourceKind::Pan115)
    } else if parse_quark_share_parts(url).is_some() {
        Some(ImportSourceKind::Quark)
    } else {
        None
    }
}

pub fn is_supported_share_url(url: &Url) -> bool {
    share_provider_kind(url).is_some()
}

pub fn parse_pan123_share_parts(url: &Url) -> Option<(String, String)> {
    if !(url.host_str().is_some_and(|host| {
        (host.starts_with("www.123") || host.contains(".share.123") || host.contains(".mshare.123"))
            && (host.ends_with(".com") || host.ends_with(".cn"))
    }) && (url.path().starts_with("/s/") || url.path().starts_with("/123")))
    {
        return None;
    }

    let share_key = url
        .path_segments()
        .map(|mut segments| segments.next_back().unwrap_or_default())
        .unwrap_or_default()
        .to_owned();
    if share_key.is_empty() {
        return None;
    }

    let share_password = url
        .query_pairs()
        .find(|(key, _)| key == "pwd")
        .map(|(_, value)| value.to_string())
        .unwrap_or_default();
    Some((share_key, share_password))
}

pub fn parse_pan115_share_parts(url: &Url) -> Option<(String, String)> {
    if !(url
        .host_str()
        .is_some_and(|host| host == "115.com" || host == "115cdn.com")
        && url.path().starts_with("/s/"))
    {
        return None;
    }

    let share_code = path_segment_after_prefix(url, 1);
    if share_code.is_empty() {
        return None;
    }

    let receive_code = url
        .query_pairs()
        .find(|(key, _)| key == "password" || key == "rc")
        .map(|(_, value)| value.to_string())
        .unwrap_or_default();
    Some((share_code, receive_code))
}

pub fn parse_quark_share_parts(url: &Url) -> Option<QuarkShareParts> {
    if !(url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("pan.quark.cn"))
        && url.path().starts_with("/s/"))
    {
        return None;
    }

    let pwd_id = url
        .path()
        .strip_prefix('/')
        .and_then(|path| path.split('/').nth(1))
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    if pwd_id.is_empty() {
        return None;
    }

    let passcode = url
        .query_pairs()
        .find(|(key, _)| key == "pwd")
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default();

    let (start_pdir_fid, start_pdir_path) =
        extract_fragment_pdir(url.fragment()).unwrap_or_else(|| ("0".to_owned(), String::new()));

    Some(QuarkShareParts {
        pwd_id,
        passcode,
        start_pdir_fid,
        start_pdir_path,
    })
}

fn path_segment_after_prefix(url: &Url, index: usize) -> String {
    url.path()
        .strip_prefix('/')
        .and_then(|path| path.split('/').nth(index))
        .unwrap_or_default()
        .to_owned()
}

fn is_valid_quark_fid(candidate: &str) -> bool {
    candidate.len() == 32 && candidate.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_fragment_segment(segment: &str) -> Option<(String, Option<String>)> {
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (fid_raw, name_raw) = match trimmed.split_once('-') {
        Some((fid, name)) => (fid.trim(), Some(name)),
        None => (trimmed, None),
    };
    if !is_valid_quark_fid(fid_raw) {
        return None;
    }
    let name = name_raw.and_then(|raw| {
        let decoded = decode_percent(raw);
        let trimmed_name = decoded.trim();
        (!trimmed_name.is_empty()).then(|| trimmed_name.to_owned())
    });
    Some((fid_raw.to_owned(), name))
}

fn decode_percent(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn extract_fragment_pdir(fragment: Option<&str>) -> Option<(String, String)> {
    let frag = fragment?.trim();
    let frag_path = frag.split('?').next().unwrap_or(frag);
    let rest = frag_path
        .strip_prefix("/list/share/")
        .or_else(|| frag_path.strip_prefix("list/share/"))?;
    let segments: Vec<&str> = rest
        .split('/')
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .collect();
    let last = *segments.last()?;
    let (target_fid, _) = parse_fragment_segment(last)?;

    let mut path_parts = Vec::new();
    for segment in segments {
        if let Some((_, Some(name))) = parse_fragment_segment(segment) {
            path_parts.push(name);
        }
    }
    let start_path = if path_parts.is_empty() {
        String::new()
    } else {
        format!("/{}", path_parts.join("/"))
    };
    Some((target_fid, start_path))
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{
        QuarkShareParts, is_supported_share_url, parse_pan115_share_parts,
        parse_pan123_share_parts, parse_quark_share_parts, share_provider_kind,
    };
    use crate::domain::import_record::ImportSourceKind;

    #[test]
    fn identifies_supported_share_urls() {
        assert!(is_supported_share_url(
            &Url::parse("https://115.com/s/share115?rc=recv").unwrap()
        ));
        assert!(is_supported_share_url(
            &Url::parse("https://www.123684.com/s/share-key?pwd=pass").unwrap()
        ));
        assert!(is_supported_share_url(
            &Url::parse("https://pan.quark.cn/s/abc12345?pwd=1234").unwrap()
        ));
    }

    #[test]
    fn rejects_unsupported_urls() {
        assert!(!is_supported_share_url(
            &Url::parse("https://www.themoviedb.org/tv/314784").unwrap()
        ));
        assert!(!is_supported_share_url(
            &Url::parse("https://cloud.189.cn/t/share189").unwrap()
        ));
        assert!(!is_supported_share_url(
            &Url::parse("https://cloud.189.cn/web/share?code=share189").unwrap()
        ));
    }

    #[test]
    fn share_provider_kind_maps_each_supported_provider() {
        assert_eq!(
            share_provider_kind(&Url::parse("https://115.com/s/share115?rc=recv").unwrap()),
            Some(ImportSourceKind::Pan115)
        );
        assert_eq!(
            share_provider_kind(
                &Url::parse("https://www.123684.com/s/share-key?pwd=pass").unwrap()
            ),
            Some(ImportSourceKind::Pan123)
        );
        assert_eq!(
            share_provider_kind(&Url::parse("https://pan.quark.cn/s/abc12345?pwd=1234").unwrap()),
            Some(ImportSourceKind::Quark)
        );
        assert_eq!(
            share_provider_kind(&Url::parse("https://cloud.189.cn/t/share189").unwrap()),
            None
        );
        assert_eq!(
            share_provider_kind(
                &Url::parse("https://cloud.189.cn/web/share?code=share189").unwrap()
            ),
            None
        );
        assert_eq!(
            share_provider_kind(&Url::parse("https://example.com/share").unwrap()),
            None
        );
    }

    #[test]
    fn matches_supported_pan123_urls_and_parses_share_parts() {
        let url = Url::parse("https://www.123684.com/s/share-key?pwd=pass").unwrap();

        assert_eq!(
            parse_pan123_share_parts(&url),
            Some(("share-key".into(), "pass".into()))
        );
    }

    #[test]
    fn parses_share_123865_subdomain_url() {
        let url = Url::parse("https://1846369609.share.123pan.cn/123pan/key?pwd=pass#").unwrap();

        assert_eq!(
            parse_pan123_share_parts(&url),
            Some(("key".into(), "pass".into()))
        );
    }

    #[test]
    fn matches_supported_pan115_urls_and_parses_share_parts() {
        let url = Url::parse("https://115.com/s/share115?rc=recv").unwrap();

        assert_eq!(
            parse_pan115_share_parts(&url),
            Some(("share115".into(), "recv".into()))
        );
    }

    #[test]
    fn accepts_pan115_url_shape_but_rejects_missing_share_code() {
        let url = Url::parse("https://115.com/s/").unwrap();

        assert_eq!(parse_pan115_share_parts(&url), None);
    }

    #[test]
    fn parses_basic_password_and_fragment_subdir_quark_urls() {
        let basic = Url::parse("https://pan.quark.cn/s/abc12345").unwrap();
        assert_eq!(
            parse_quark_share_parts(&basic),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: String::new(),
                start_pdir_fid: "0".into(),
                start_pdir_path: String::new(),
            })
        );

        let with_pwd = Url::parse("https://pan.quark.cn/s/abc12345?pwd=9876").unwrap();
        assert_eq!(
            parse_quark_share_parts(&with_pwd),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: "9876".into(),
                start_pdir_fid: "0".into(),
                start_pdir_path: String::new(),
            })
        );

        let sub = Url::parse(
            "https://pan.quark.cn/s/abc12345?pwd=1111#/list/share/0123456789abcdef0123456789abcdef-Breaking-Bad%20(2008)/fedcba9876543210fedcba9876543210-Season%2001/",
        )
        .unwrap();
        assert_eq!(
            parse_quark_share_parts(&sub),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: "1111".into(),
                start_pdir_fid: "fedcba9876543210fedcba9876543210".into(),
                start_pdir_path: "/Breaking-Bad (2008)/Season 01".into(),
            })
        );

        let fid_only = Url::parse(
            "https://pan.quark.cn/s/abc12345#/list/share/0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        assert_eq!(
            parse_quark_share_parts(&fid_only),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: String::new(),
                start_pdir_fid: "0123456789abcdef0123456789abcdef".into(),
                start_pdir_path: String::new(),
            })
        );

        assert_eq!(
            parse_quark_share_parts(&Url::parse("https://pan.quark.cn/s/").unwrap()),
            None
        );
        assert_eq!(
            parse_quark_share_parts(&Url::parse("https://example.com/s/abc12345").unwrap()),
            None
        );
    }
}
