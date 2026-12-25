use crate::application::ports::{FileStore, FileStoreHandle};
use bigbrother_domain::{
    error::AppResult,
    library::{build_media_file_strm_url, path_mapping::SyncPathMapper},
};

#[derive(Clone)]
pub struct ImportLocalStore {
    file_store: FileStoreHandle,
    path_mapper: SyncPathMapper,
    strm_download_url: String,
}

impl ImportLocalStore {
    pub fn new(
        file_store: impl FileStore + 'static,
        remote_path: String,
        local_path: String,
        strm_download_url: String,
    ) -> Self {
        Self {
            file_store: std::sync::Arc::new(file_store),
            path_mapper: SyncPathMapper::new(remote_path, local_path),
            strm_download_url,
        }
    }

    pub fn local_path_for_rel(&self, logical_rel_path: &str) -> String {
        self.path_mapper.logical_rel_to_local_path(logical_rel_path)
    }

    pub fn build_media_file_strm_url(
        &self,
        logical_rel_path: &str,
        library_file_id: i64,
    ) -> String {
        build_media_file_strm_url(&self.strm_download_url, logical_rel_path, library_file_id)
    }

    pub fn local_strm_path_for_rel(&self, logical_rel_path: &str, extension: &str) -> String {
        self.path_mapper
            .logical_rel_to_local_strm_path(logical_rel_path, extension)
    }

    pub async fn write_media_file_strm(
        &self,
        logical_rel_path: &str,
        extension: &str,
        library_file_id: i64,
    ) -> AppResult<String> {
        let local_file_path = self.local_strm_path_for_rel(logical_rel_path, extension);
        let strm_file_content = self.build_media_file_strm_url(logical_rel_path, library_file_id);
        self.file_store
            .ensure_parent_dir(local_file_path.as_str())
            .await?;
        self.file_store
            .write(local_file_path.as_str(), strm_file_content.as_bytes())
            .await?;
        Ok(local_file_path)
    }

    pub async fn remove_local_file_if_exists(&self, path: &str) -> AppResult<()> {
        self.file_store.remove_file_if_exists(path).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::ports::{FileStore, LocalEntry};
    use bigbrother_domain::error::AppResult;

    #[derive(Clone, Copy, Default)]
    struct NoopFileStore;

    #[async_trait::async_trait]
    impl FileStore for NoopFileStore {
        async fn read_to_string_if_exists(&self, _path: &str) -> AppResult<Option<String>> {
            Ok(None)
        }
        async fn metadata_len_if_exists(&self, _path: &str) -> AppResult<Option<u64>> {
            Ok(None)
        }
        async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
            Ok(())
        }
        async fn write(&self, _path: &str, _content: &[u8]) -> AppResult<()> {
            Ok(())
        }
        async fn read_dir(&self, _path: &str) -> AppResult<Vec<LocalEntry>> {
            Ok(Vec::new())
        }
        async fn remove_file(&self, _path: &str) -> AppResult<()> {
            Ok(())
        }
        async fn remove_dir_all(&self, _path: &str) -> AppResult<()> {
            Ok(())
        }
        async fn remove_file_if_exists(&self, _path: &str) -> AppResult<()> {
            Ok(())
        }
        async fn remove_dir_all_if_exists(&self, _path: &str) -> AppResult<()> {
            Ok(())
        }
    }

    fn local_store() -> ImportLocalStore {
        ImportLocalStore::new(
            NoopFileStore,
            "/remote".to_string(),
            "/local".to_string(),
            "http://localhost/d".to_string(),
        )
    }

    #[test]
    fn local_path_for_rel_ignores_drive_remote_prefix() {
        let local = local_store().local_path_for_rel("电影/欧美/Inception.2010.zh.srt");

        assert_eq!(local, "/local/电影/欧美/Inception.2010.zh.srt");
    }

    #[tokio::test]
    async fn build_media_file_strm_url_uses_local_library_file_id() {
        let store = local_store();
        let url = store.build_media_file_strm_url("电影/欧美/Inception.2010.mkv", 77);
        assert_eq!(
            url,
            "http://localhost/d/电影/欧美/Inception.2010.mkv?media_file_id=77"
        );
        assert_eq!(
            bigbrother_domain::library::parse_strm_target(&url),
            Some(bigbrother_domain::library::StrmTarget::MediaFile {
                library_file_id: 77
            })
        );
        let written = store
            .write_media_file_strm("电影/欧美/Inception.2010.mkv", ".mkv", 77)
            .await
            .unwrap();
        assert_eq!(written, "/local/电影/欧美/Inception.2010.strm");
    }
}
