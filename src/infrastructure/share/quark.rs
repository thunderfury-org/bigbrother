use url::Url;

use crate::{
    domain::share::{FileHash, RawFile},
    error::{AppError, AppResult},
    infrastructure::client::quark::{QuarkShareClient, QuarkShareEntry},
};

use super::traversal::{DirectoryEntries, ShareTraversal, child_share_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuarkShareParts {
    pub pwd_id: String,
    pub passcode: String,
    pub start_pdir_fid: String,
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

    let start_pdir_fid =
        extract_fragment_pdir_fid(url.fragment()).unwrap_or_else(|| "0".to_owned());

    Some(QuarkShareParts {
        pwd_id,
        passcode,
        start_pdir_fid,
    })
}

fn extract_fragment_pdir_fid(fragment: Option<&str>) -> Option<String> {
    let frag = fragment?.trim();
    let rest = frag
        .strip_prefix("/list/share/")
        .or_else(|| frag.strip_prefix("list/share/"))?;
    let last_segment = rest.split('/').rev().find(|seg| !seg.trim().is_empty())?;
    let candidate = last_segment
        .split('-')
        .next()
        .unwrap_or(last_segment)
        .trim();
    if candidate.len() == 32 && candidate.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(candidate.to_owned())
    } else {
        None
    }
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

        let mut traversal = ShareTraversal::new((parts.start_pdir_fid.clone(), String::new()));

        while let Some((pdir_fid, parent_path)) = traversal.next_dir() {
            let entries = self
                .share_source
                .list_share_files(&parts.pwd_id, &parts.passcode, &stoken, &pdir_fid)
                .await?;
            traversal.extend(collect_quark_directory_entries(&entries, &parent_path));
        }

        Ok(traversal.into_raw_files())
    }
}

pub(crate) fn collect_quark_directory_entries(
    entries: &[QuarkShareEntry],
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
            let token = entry.share_fid_token.trim();
            raw_files.push(RawFile {
                id: Some(entry.fid.clone()),
                source_file_token: (!token.is_empty()).then(|| token.to_owned()),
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
    use crate::{error::AppResult, infrastructure::client::quark::QuarkShareEntry};

    #[test]
    fn parses_basic_password_and_fragment_subdir_quark_urls() {
        let basic = Url::parse("https://pan.quark.cn/s/abc12345").unwrap();
        assert_eq!(
            parse_share_parts(&basic),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: String::new(),
                start_pdir_fid: "0".into(),
            })
        );

        let with_pwd = Url::parse("https://pan.quark.cn/s/abc12345?pwd=9876").unwrap();
        assert_eq!(
            parse_share_parts(&with_pwd),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: "9876".into(),
                start_pdir_fid: "0".into(),
            })
        );

        let sub = Url::parse(
            "https://pan.quark.cn/s/abc12345?pwd=1111#/list/share/0123456789abcdef0123456789abcdef-Root/fedcba9876543210fedcba9876543210-Season%2001",
        )
        .unwrap();
        assert_eq!(
            parse_share_parts(&sub),
            Some(QuarkShareParts {
                pwd_id: "abc12345".into(),
                passcode: "1111".into(),
                start_pdir_fid: "fedcba9876543210fedcba9876543210".into(),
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
            })
            .await
            .unwrap();

        assert_eq!(files.len(), 2);
        assert_eq!(files[0].id.as_deref(), Some("fid_hashless"));
        assert_eq!(files[0].source_file_token.as_deref(), Some("tok_a"));
        assert_eq!(files[0].path, "/Movies");
        assert!(!files[0].hash.has_value());

        assert_eq!(files[1].id.as_deref(), Some("fid_with_md5"));
        assert_eq!(files[1].source_file_token.as_deref(), Some("tok_b"));
        assert!(files[1].hash.has_value());
    }
}
