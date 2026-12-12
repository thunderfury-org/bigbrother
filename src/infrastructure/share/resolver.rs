use crate::{
    application::ports::ShareResolver,
    domain::share::RawFile,
    error::{AppError, AppResult},
    infrastructure::share::{
        pan115::{self, Pan115ShareService, Pan115ShareSource},
        pan123::{self, Pan123ShareService, Pan123ShareSource},
    },
};
use tracing::info;

#[derive(Clone)]
pub struct ShareResolverService<P123, P115> {
    pan123: Pan123ShareService<P123>,
    pan115: Pan115ShareService<P115>,
}

impl<P123, P115> ShareResolverService<P123, P115> {
    pub fn new(pan123: Pan123ShareService<P123>, pan115: Pan115ShareService<P115>) -> Self {
        Self { pan123, pan115 }
    }
}

#[async_trait::async_trait]
impl<P123, P115> ShareResolver for ShareResolverService<P123, P115>
where
    P123: Pan123ShareSource + Send + Sync,
    P115: Pan115ShareSource + Send + Sync,
{
    async fn raw_files_from_url(&self, url: &str) -> AppResult<Option<Vec<RawFile>>> {
        let url = url::Url::parse(url).map_err(|err| {
            AppError::InvalidParameter(format!("invalid share url '{url}': {err}"))
        })?;

        if let Some((share_key, password)) = pan123::parse_share_parts(&url) {
            info!("Resolving supported share url with provider pan123");
            self.pan123
                .raw_files_from_share(&share_key, &password)
                .await
                .map(Some)
        } else if let Some((share_code, receive_code)) = pan115::parse_share_parts(&url) {
            info!("Resolving supported share url with provider pan115");
            self.pan115
                .raw_files_from_share(&share_code, &receive_code)
                .await
                .map(Some)
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ShareResolverService;
    use crate::application::ports::ShareResolver;

    use crate::{
        error::AppResult,
        infrastructure::{
            client::{pan115, pan123},
            share::{
                pan115::{Pan115ShareService, Pan115ShareSource},
                pan123::{Pan123ShareService, Pan123ShareSource},
            },
        },
    };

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

    #[tokio::test]
    async fn returns_none_for_unsupported_url() {
        let resolver = ShareResolverService::new(
            Pan123ShareService::new(FakePan123ShareSource::default()),
            Pan115ShareService::new(FakePan115ShareSource),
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
    async fn routes_pan123_urls_to_pan123_service() {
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
        );

        let result = resolver
            .raw_files_from_url("https://www.123684.com/s/share-key")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].name, "Movie.mkv");
        assert_eq!(result[0].size, 99);
    }

    #[tokio::test]
    async fn rejects_invalid_url() {
        let resolver = ShareResolverService::new(
            Pan123ShareService::new(FakePan123ShareSource::default()),
            Pan115ShareService::new(FakePan115ShareSource),
        );

        let err = resolver.raw_files_from_url("not a url").await.unwrap_err();

        assert!(matches!(err, crate::error::AppError::InvalidParameter(_)));
        assert!(err.to_string().contains("invalid share url"));
    }
}
