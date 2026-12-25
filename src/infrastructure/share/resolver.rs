use crate::{
    application::ports::ShareResolver,
    infrastructure::share::{
        pan115::{Pan115ShareService, Pan115ShareSource},
        pan123::{Pan123ShareService, Pan123ShareSource},
        quark::{QuarkShareService, QuarkShareSource},
    },
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    share::{RawFile, parse_pan115_share_parts, parse_pan123_share_parts, parse_quark_share_parts},
};
use tracing::info;

#[derive(Clone)]
pub struct ShareResolverService<P123, P115, PQ> {
    pan123: Pan123ShareService<P123>,
    pan115: Pan115ShareService<P115>,
    quark: QuarkShareService<PQ>,
}

impl<P123, P115, PQ> ShareResolverService<P123, P115, PQ> {
    pub fn new(
        pan123: Pan123ShareService<P123>,
        pan115: Pan115ShareService<P115>,
        quark: QuarkShareService<PQ>,
    ) -> Self {
        Self {
            pan123,
            pan115,
            quark,
        }
    }
}

#[async_trait::async_trait]
impl<P123, P115, PQ> ShareResolver for ShareResolverService<P123, P115, PQ>
where
    P123: Pan123ShareSource + Send + Sync,
    P115: Pan115ShareSource + Send + Sync,
    PQ: QuarkShareSource + Send + Sync,
{
    async fn raw_files_from_url(&self, url: &str) -> AppResult<Option<Vec<RawFile>>> {
        let url = url::Url::parse(url).map_err(|err| {
            AppError::InvalidParameter(format!("invalid share url '{url}': {err}"))
        })?;

        if let Some((share_key, password)) = parse_pan123_share_parts(&url) {
            info!("Resolving supported share url with provider pan123");
            self.pan123
                .raw_files_from_share(&share_key, &password)
                .await
                .map(Some)
        } else if let Some((share_code, receive_code)) = parse_pan115_share_parts(&url) {
            info!("Resolving supported share url with provider pan115");
            self.pan115
                .raw_files_from_share(&share_code, &receive_code)
                .await
                .map(Some)
        } else if let Some(parts) = parse_quark_share_parts(&url) {
            info!("Resolving supported share url with provider quark");
            self.quark.raw_files_from_share(&parts).await.map(Some)
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ShareResolverService;
    use crate::application::ports::ShareResolver;

    use crate::infrastructure::share::{
        pan115::{Pan115ShareService, Pan115ShareSource},
        pan123::{Pan123ShareService, Pan123ShareSource},
        quark::{QuarkShareService, QuarkShareSource},
    };
    use bigbrother_clients::{pan115, pan123, quark};
    use bigbrother_domain::error::AppResult;

    #[derive(Clone, Default)]
    struct FakePan123ShareSource {
        files_by_parent: std::collections::HashMap<i64, Vec<pan123::File>>,
    }

    impl Pan123ShareSource for FakePan123ShareSource {
        async fn list_share_files(
            &self,
            _share_key: &str,
            _share_password: &str,
            parent_id: i64,
        ) -> AppResult<Vec<pan123::File>> {
            Ok(self
                .files_by_parent
                .get(&parent_id)
                .cloned()
                .unwrap_or_default())
        }
    }

    #[derive(Clone, Default)]
    struct FakePan115ShareSource;

    impl Pan115ShareSource for FakePan115ShareSource {
        async fn list_share_files(
            &self,
            _share_code: &str,
            _receive_code: &str,
            _cid: &str,
        ) -> AppResult<Vec<pan115::FileEntry>> {
            Ok(Vec::new())
        }
    }

    #[derive(Clone, Default)]
    struct FakeQuarkShareSource {
        entries: Vec<quark::QuarkShareEntry>,
    }

    impl QuarkShareSource for FakeQuarkShareSource {
        async fn get_share_stoken(&self, _pwd_id: &str, _passcode: &str) -> AppResult<String> {
            Ok("stoken".into())
        }

        async fn list_share_files(
            &self,
            _pwd_id: &str,
            _passcode: &str,
            _stoken: &str,
            _pdir_fid: &str,
        ) -> AppResult<Vec<quark::QuarkShareEntry>> {
            Ok(self.entries.clone())
        }
    }

    #[tokio::test]
    async fn returns_none_for_unsupported_url() {
        let resolver = ShareResolverService::new(
            Pan123ShareService::new(FakePan123ShareSource::default()),
            Pan115ShareService::new(FakePan115ShareSource),
            QuarkShareService::new(FakeQuarkShareSource::default()),
        );

        for url in [
            "https://example.com/share",
            "https://cloud.189.cn/t/share189",
            "https://cloud.189.cn/web/share?code=share189",
        ] {
            let result = resolver.raw_files_from_url(url).await.unwrap();
            assert!(result.is_none(), "expected Ok(None) for {url}");
        }
    }

    #[tokio::test]
    async fn routes_pan123_and_quark_urls_to_matching_services() {
        let resolver = ShareResolverService::new(
            Pan123ShareService::new(FakePan123ShareSource {
                files_by_parent: std::collections::HashMap::from([(
                    0,
                    vec![pan123::File {
                        file_id: 7,
                        file_name: "Movie.mkv".into(),
                        file_type: 0,
                        size: 99,
                        etag: "ABCDEF0123456789ABCDEF0123456789".into(),
                        parent_file_id: None,
                        trashed: 0,
                    }],
                )]),
            }),
            Pan115ShareService::new(FakePan115ShareSource),
            QuarkShareService::new(FakeQuarkShareSource {
                entries: vec![quark::QuarkShareEntry {
                    fid: "qfid1".into(),
                    file_name: "QuarkMovie.mkv".into(),
                    size: 4096,
                    share_fid_token: "qtok1".into(),
                    is_dir: false,
                    md5: None,
                }],
            }),
        );

        let result = resolver
            .raw_files_from_url("https://www.123684.com/s/share-key")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].name, "Movie.mkv");
        assert_eq!(result[0].size, 99);

        let quark_result = resolver
            .raw_files_from_url("https://pan.quark.cn/s/abc123?pwd=9999")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(quark_result.len(), 1);
        assert_eq!(quark_result[0].id.as_deref(), Some("qfid1"));
        let decoded =
            quark::decode_share_file_token(quark_result[0].source_file_token.as_deref().unwrap());
        assert_eq!(decoded.stoken, "stoken");
        assert_eq!(decoded.fid_token, "qtok1");
        assert_eq!(decoded.pdir_fid.as_deref(), Some("0"));
        assert_eq!(quark_result[0].name, "QuarkMovie.mkv");
    }

    #[tokio::test]
    async fn rejects_invalid_url() {
        let resolver = ShareResolverService::new(
            Pan123ShareService::new(FakePan123ShareSource::default()),
            Pan115ShareService::new(FakePan115ShareSource),
            QuarkShareService::new(FakeQuarkShareSource::default()),
        );

        let err = resolver.raw_files_from_url("not a url").await.unwrap_err();

        assert!(matches!(
            err,
            bigbrother_domain::error::AppError::InvalidParameter(_)
        ));
        assert!(err.to_string().contains("invalid share url"));
    }
}
