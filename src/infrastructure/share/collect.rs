use crate::{
    domain::share::RawFile,
    infrastructure::client::{pan115, pan123},
};

use super::traversal::{DirectoryEntries, child_share_path};

pub(crate) fn collect_pan123_directory_entries(
    files: &[pan123::File],
    parent_path: &str,
) -> DirectoryEntries<i64> {
    let mut child_dirs = Vec::new();
    let mut raw_files = Vec::new();

    for file in files {
        if file.is_dir() {
            child_dirs.push((file.file_id, child_share_path(parent_path, &file.file_name)));
        } else {
            raw_files.push(RawFile {
                id: Some(file.file_id.to_string()),
                source_file_token: None,
                name: file.file_name.to_owned(),
                hash: file.etag.as_str().into(),
                size: file.size,
                path: parent_path.to_owned(),
            });
        }
    }

    DirectoryEntries::new(child_dirs, raw_files)
}

pub(crate) fn collect_pan115_directory_entries(
    entries: &[pan115::FileEntry],
    parent_path: &str,
) -> DirectoryEntries<String> {
    let mut child_dirs = Vec::new();
    let mut raw_files = Vec::new();

    for entry in entries {
        if entry.is_file() {
            raw_files.push(RawFile {
                id: entry
                    .fid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                source_file_token: None,
                name: entry.name.to_owned(),
                hash: entry.sha.as_deref().unwrap_or_default().into(),
                size: entry.size,
                path: parent_path.to_owned(),
            });
        } else if let Some(cid) = &entry.cid {
            child_dirs.push((cid.to_owned(), child_share_path(parent_path, &entry.name)));
        }
    }

    DirectoryEntries::new(child_dirs, raw_files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_pan123_directory_entries_splits_dirs_and_files() {
        let files = vec![
            pan123::File {
                file_id: 1,
                file_name: "Season 01".into(),
                file_type: 1,
                size: 0,
                etag: String::new(),
                parent_file_id: None,
                trashed: 0,
            },
            pan123::File {
                file_id: 2,
                file_name: "movie.mkv".into(),
                file_type: 0,
                size: 100,
                etag: "hash".into(),
                parent_file_id: None,
                trashed: 0,
            },
        ];

        let entries = collect_pan123_directory_entries(&files, "/root");

        assert_eq!(entries.child_dirs, vec![(1, "/root/Season 01".into())]);
        assert_eq!(entries.raw_files.len(), 1);
        assert_eq!(entries.raw_files[0].name, "movie.mkv");
    }

    #[test]
    fn collect_pan115_directory_entries_tracks_cids_and_files() {
        let entries = vec![
            pan115::FileEntry {
                cid: Some("child".into()),
                fid: None,
                name: "dir".into(),
                size: 0,
                sha: None,
            },
            pan115::FileEntry {
                cid: None,
                fid: Some("file".into()),
                name: "subtitle.srt".into(),
                size: 50,
                sha: Some("sha1".into()),
            },
        ];

        let collected = collect_pan115_directory_entries(&entries, "/root");

        assert_eq!(
            collected.child_dirs,
            vec![("child".into(), "/root/dir".into())]
        );
        assert_eq!(collected.raw_files.len(), 1);
        assert_eq!(collected.raw_files[0].id.as_deref(), Some("file"));
        assert_eq!(collected.raw_files[0].name, "subtitle.srt");

        let numeric = vec![pan115::FileEntry {
            cid: None,
            fid: Some("7001".into()),
            name: "Inception.2010.mkv".into(),
            size: 5000,
            sha: Some("sha1".into()),
        }];
        let collected_num = collect_pan115_directory_entries(&numeric, "/root");
        assert_eq!(collected_num.raw_files[0].id.as_deref(), Some("7001"));
    }
}
