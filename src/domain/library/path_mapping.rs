/// Normalize a drive-side remote path into canonical `/a/b` form (with `"/"` for root).
pub fn normalize_remote_path(path: &str) -> String {
    let parts = path
        .trim()
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    if parts.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}", parts.join("/"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPathMapper {
    #[cfg_attr(not(test), allow(dead_code))]
    remote_root: String,
    local_root: String,
}

impl SyncPathMapper {
    pub fn new(remote_root: impl Into<String>, local_root: impl Into<String>) -> Self {
        Self {
            remote_root: remote_root.into(),
            local_root: local_root.into(),
        }
    }

    #[cfg(test)]
    pub fn remote_to_local_path(&self, remote_path: &str) -> String {
        remote_path.replacen(self.remote_root.as_str(), self.local_root.as_str(), 1)
    }

    #[cfg(test)]
    pub fn remote_to_local_strm_path(&self, remote_file_path: &str, extension: &str) -> String {
        self.remote_to_local_path(remote_file_path)
            .trim_end_matches(extension)
            .to_owned()
            + ".strm"
    }

    pub fn logical_rel_to_local_path(&self, logical_rel_path: &str) -> String {
        let local_root = self.local_root.trim().trim_end_matches('/');
        let rel = logical_rel_path.trim().trim_matches('/');
        if rel.is_empty() {
            if local_root.is_empty() {
                "/".to_owned()
            } else {
                local_root.to_owned()
            }
        } else if local_root.is_empty() {
            format!("/{rel}")
        } else {
            format!("{local_root}/{rel}")
        }
    }

    pub fn logical_rel_to_local_strm_path(
        &self,
        logical_rel_path: &str,
        extension: &str,
    ) -> String {
        let joined = self.logical_rel_to_local_path(logical_rel_path);
        let ext = extension.trim();
        let stem = if !ext.is_empty() {
            let dot_ext = if ext.starts_with('.') {
                ext.to_owned()
            } else {
                format!(".{ext}")
            };
            if joined.len() >= dot_ext.len()
                && joined[joined.len() - dot_ext.len()..].eq_ignore_ascii_case(&dot_ext)
            {
                &joined[..joined.len() - dot_ext.len()]
            } else {
                joined.as_str()
            }
        } else {
            joined.rsplit_once('.').map(|(s, _)| s).unwrap_or(&joined)
        };
        format!("{stem}.strm")
    }
}

#[cfg(test)]
mod tests {
    use super::SyncPathMapper;

    #[test]
    fn rewrites_remote_path_prefix() {
        let mapper = SyncPathMapper::new("/remote", "/local");

        assert_eq!(
            mapper.remote_to_local_path("/remote/tv/show.srt"),
            "/local/tv/show.srt"
        );
    }

    #[test]
    fn rewrites_video_extension_to_strm() {
        let mapper = SyncPathMapper::new("/remote", "/local");

        assert_eq!(
            mapper.remote_to_local_strm_path("/remote/tv/ep01.mkv", ".mkv"),
            "/local/tv/ep01.strm"
        );
    }

    #[test]
    fn normalize_remote_path_canonicalizes_slashes_and_root() {
        assert_eq!(super::normalize_remote_path(""), "/");
        assert_eq!(super::normalize_remote_path("/"), "/");
        assert_eq!(super::normalize_remote_path("  ///  "), "/");
        assert_eq!(super::normalize_remote_path("Media/电影/"), "/Media/电影");
        assert_eq!(
            super::normalize_remote_path("  /Media//电影/Show (2020)/ "),
            "/Media/电影/Show (2020)"
        );
    }

    #[test]
    fn logical_rel_to_local_path_maps_under_local_root() {
        let mapper = SyncPathMapper::new("/pan123-other", "/local/lib/");

        assert_eq!(
            mapper.logical_rel_to_local_path("电影/欧美/Inception (2010) {tmdb-27205}/sub.zh.srt"),
            "/local/lib/电影/欧美/Inception (2010) {tmdb-27205}/sub.zh.srt"
        );
        assert_eq!(
            mapper.logical_rel_to_local_path("/电影/欧美/Inception (2010) {tmdb-27205}/sub.zh.srt"),
            "/local/lib/电影/欧美/Inception (2010) {tmdb-27205}/sub.zh.srt"
        );
    }
}
