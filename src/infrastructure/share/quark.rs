use crate::{
    domain::share::{FileHash, QuarkShareParts, RawFile},
    error::{AppError, AppResult},
    infrastructure::{
        client::quark::{QuarkShareClient, QuarkShareEntry, encode_share_file_token},
        error_conversions::map_client_request_err,
    },
};

use super::traversal::{DirectoryEntries, ShareTraversal, child_share_path};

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
        self.get_share_stoken(pwd_id, passcode)
            .await
            .map_err(map_client_request_err)
    }

    async fn list_share_files(
        &self,
        pwd_id: &str,
        passcode: &str,
        stoken: &str,
        pdir_fid: &str,
    ) -> AppResult<Vec<QuarkShareEntry>> {
        self.list_share_files(pwd_id, passcode, stoken, pdir_fid)
            .await
            .map_err(map_client_request_err)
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

    use super::{QuarkShareParts, QuarkShareService, QuarkShareSource};
    use crate::{
        domain::share::parse_quark_share_parts as parse_share_parts,
        error::AppResult,
        infrastructure::client::quark::{QuarkShareEntry, decode_share_file_token},
    };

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
