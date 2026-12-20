use url::Url;

use crate::{
    domain::share::{FileHash, RawFile},
    error::{AppError, AppResult},
    infrastructure::client::quark::{QuarkShareClient, QuarkShareEntry, encode_share_file_token},
};

use super::traversal::{DirectoryEntries, ShareTraversal, child_share_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuarkShareParts {
    pub pwd_id: String,
    pub passcode: String,
    pub start_pdir_fid: String,
    pub start_pdir_path: String,
}

pub(crate) fn parse_share_parts(url: &Url) -> Option<QuarkShareParts> {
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

#[derive(Clone)]
pub struct QuarkShareService<S> {
    share_source: S,
}

pub(crate) trait QuarkShareSource: Clone {
    fn get_share_stoken(
        &self,
        pwd_id: &str,
        passcode: &str,
    ) -> impl std::future::Future<Output = AppResult<String>> + Send;

    fn list_share_files(
        &self,
        pwd_id: &str,
        passcode: &str,
        stoken: &str,
        pdir_fid: &str,
    ) -> impl std::future::Future<Output = AppResult<Vec<QuarkShareEntry>>> + Send;
}

impl QuarkShareSource for QuarkShareClient {
    async fn get_share_stoken(&self, pwd_id: &str, passcode: &str) -> AppResult<String> {
        Ok(self.get_share_stoken(pwd_id, passcode).await?)
    }

    async fn list_share_files(
        &self,
        pwd_id: &str,
        passcode: &str,
        stoken: &str,
        pdir_fid: &str,
    ) -> AppResult<Vec<QuarkShareEntry>> {
        Ok(self
            .list_share_files(pwd_id, passcode, stoken, pdir_fid)
            .await?)
    }
}

impl<S: QuarkShareSource> QuarkShareService<S> {
    pub fn new(share_source: S) -> Self {
        Self { share_source }
    }

    pub async fn raw_files_from_share(&self, parts: &QuarkShareParts) -> AppResult<Vec<RawFile>> {
        if parts.pwd_id.is_empty() {
            return Err(AppError::NotFound(
                "Can not extract quark share id from URL".into(),
            ));
        }

        let stoken = self
            .share_source
            .get_share_stoken(&parts.pwd_id, &parts.passcode)
            .await?;

        let mut traversal =
            ShareTraversal::new((parts.start_pdir_fid.clone(), parts.start_pdir_path.clone()));

        while let Some((pdir_fid, parent_path)) = traversal.next_dir() {
            let entries = self
                .share_source
                .list_share_files(&parts.pwd_id, &parts.passcode, &stoken, &pdir_fid)
                .await?;
            traversal.extend(collect_quark_directory_entries(
                &entries,
                &stoken,
                &pdir_fid,
                &parent_path,
            ));
        }

        Ok(traversal.into_raw_files())
    }
}

pub(crate) fn collect_quark_directory_entries(
    entries: &[QuarkShareEntry],
    stoken: &str,
    pdir_fid: &str,
    parent_path: &str,
) -> DirectoryEntries<String> {
    let mut child_dirs = Vec::new();
    let mut raw_files = Vec::new();

    for entry in entries {
        if entry.is_dir {
            child_dirs.push((
                entry.fid.clone(),
                child_share_path(parent_path, &entry.file_name),
            ));
        } else {
            raw_files.push(RawFile {
                id: Some(entry.fid.clone()),
                source_file_token: encode_share_file_token(
                    stoken,
                    &entry.share_fid_token,
                    Some(pdir_fid),
                ),
                name: entry.file_name.clone(),
                hash: FileHash::Md5(entry.md5.clone().unwrap_or_default()),
                size: entry.size,
                path: parent_path.to_owned(),
            });
        }
    }

    DirectoryEntries::new(child_dirs, raw_files)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use url::Url;

    use super::{QuarkShareParts, QuarkShareService, QuarkShareSource, parse_share_parts};
    use crate::{
        error::AppResult,
        infrastructure::client::quark::{QuarkShareEntry, decode_share_file_token},
    };

    #[test]
    fn parses_basic_password_and_fragment_subdir_quark_urls() {
        let basic = Url::parse("https://pan.quark.cn/s/abc12345").unwrap();
        assert_eq!(
            parse_share_parts(&basic),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: String::new(),
                start_pdir_fid: "0".into(),
                start_pdir_path: String::new(),
            })
        );

        let with_pwd = Url::parse("https://pan.quark.cn/s/abc12345?pwd=9876").unwrap();
        assert_eq!(
            parse_share_parts(&with_pwd),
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
            parse_share_parts(&sub),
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
            parse_share_parts(&fid_only),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: String::new(),
                start_pdir_fid: "0123456789abcdef0123456789abcdef".into(),
                start_pdir_path: String::new(),
            })
        );

        assert_eq!(
            parse_share_parts(&Url::parse("https://pan.quark.cn/s/").unwrap()),
            None
        );
        assert_eq!(
            parse_share_parts(&Url::parse("https://example.com/s/abc12345").unwrap()),
            None
        );
    }

    #[derive(Clone, Default)]
    struct FakeQuarkShareSource {
        by_dir: HashMap<String, Vec<QuarkShareEntry>>,
    }

    impl QuarkShareSource for FakeQuarkShareSource {
        async fn get_share_stoken(&self, _pwd_id: &str, _passcode: &str) -> AppResult<String> {
            Ok("st-1".into())
        }

        async fn list_share_files(
            &self,
            _pwd_id: &str,
            _passcode: &str,
            _stoken: &str,
            pdir_fid: &str,
        ) -> AppResult<Vec<QuarkShareEntry>> {
            Ok(self.by_dir.get(pdir_fid).cloned().unwrap_or_default())
        }
    }

    #[tokio::test]
    async fn traverses_nested_directories_preserving_fid_token_and_optional_md5() {
        let source = FakeQuarkShareSource {
            by_dir: HashMap::from([
                (
                    "0".to_owned(),
                    vec![QuarkShareEntry {
                        fid: "dir1".into(),
                        file_name: "Movies".into(),
                        size: 0,
                        share_fid_token: String::new(),
                        is_dir: true,
                        md5: None,
                    }],
                ),
                (
                    "dir1".to_owned(),
                    vec![
                        QuarkShareEntry {
                            fid: "fid_hashless".into(),
                            file_name: "Inception.2010.mkv".into(),
                            size: 2048,
                            share_fid_token: "tok_a".into(),
                            is_dir: false,
                            md5: None,
                        },
                        QuarkShareEntry {
                            fid: "fid_with_md5".into(),
                            file_name: "Inception.2010.srt".into(),
                            size: 128,
                            share_fid_token: "tok_b".into(),
                            is_dir: false,
                            md5: Some("0123456789abcdef0123456789abcdef".into()),
                        },
                    ],
                ),
            ]),
        };

        let svc = QuarkShareService::new(source);
        let files = svc
            .raw_files_from_share(&QuarkShareParts {
                pwd_id: "pwd1".into(),
                passcode: String::new(),
                start_pdir_fid: "0".into(),
                start_pdir_path: String::new(),
            })
            .await
            .unwrap();

        assert_eq!(files.len(), 2);
        assert_eq!(files[0].id.as_deref(), Some("fid_hashless"));
        let tok0 = decode_share_file_token(files[0].source_file_token.as_deref().unwrap());
        assert_eq!(tok0.stoken, "st-1");
        assert_eq!(tok0.fid_token, "tok_a");
        assert_eq!(tok0.pdir_fid.as_deref(), Some("dir1"));
        assert_eq!(files[0].path, "/Movies");
        assert!(!files[0].hash.has_value());

        assert_eq!(files[1].id.as_deref(), Some("fid_with_md5"));
        let tok1 = decode_share_file_token(files[1].source_file_token.as_deref().unwrap());
        assert_eq!(tok1.stoken, "st-1");
        assert_eq!(tok1.fid_token, "tok_b");
        assert_eq!(tok1.pdir_fid.as_deref(), Some("dir1"));
        assert!(files[1].hash.has_value());
    }

    #[tokio::test]
    async fn deep_linked_fragment_seeds_raw_file_paths_with_folder_hierarchy() {
        let season_fid = "fedcba9876543210fedcba9876543210";
        let source = FakeQuarkShareSource {
            by_dir: HashMap::from([
                (
                    season_fid.to_owned(),
                    vec![
                        QuarkShareEntry {
                            fid: "ep1_fid".into(),
                            file_name: "E01.mkv".into(),
                            size: 4096,
                            share_fid_token: "tok_ep1".into(),
                            is_dir: false,
                            md5: None,
                        },
                        QuarkShareEntry {
                            fid: "extras_fid".into(),
                            file_name: "Extras".into(),
                            size: 0,
                            share_fid_token: String::new(),
                            is_dir: true,
                            md5: None,
                        },
                    ],
                ),
                (
                    "extras_fid".to_owned(),
                    vec![QuarkShareEntry {
                        fid: "sp1_fid".into(),
                        file_name: "BehindTheScenes.mkv".into(),
                        size: 1024,
                        share_fid_token: "tok_sp1".into(),
                        is_dir: false,
                        md5: None,
                    }],
                ),
            ]),
        };

        let url = Url::parse(&format!(
            "https://pan.quark.cn/s/tv123?pwd=8888#/list/share/0123456789abcdef0123456789abcdef-Breaking%20Bad/{season_fid}-Season%2001"
        ))
        .unwrap();
        let parts = parse_share_parts(&url).unwrap();
        let files = QuarkShareService::new(source)
            .raw_files_from_share(&parts)
            .await
            .unwrap();

        assert_eq!(files.len(), 2);
        let ep1 = files.iter().find(|f| f.name == "E01.mkv").unwrap();
        assert_eq!(ep1.path, "/Breaking Bad/Season 01");

        let extra = files
            .iter()
            .find(|f| f.name == "BehindTheScenes.mkv")
            .unwrap();
        assert_eq!(extra.path, "/Breaking Bad/Season 01/Extras");
    }
}
