pub mod file_parser;
pub mod links;

pub use file_parser::ShareFileParser;
pub use links::{
    QuarkShareParts, is_supported_share_url, parse_pan115_share_parts, parse_pan123_share_parts,
    parse_quark_share_parts, share_provider_kind,
};

#[derive(Debug, Clone)]
pub struct RawFile {
    pub id: Option<String>,
    pub source_file_token: Option<String>,
    pub name: String,
    pub hash: FileHash,
    pub size: u64,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileHash {
    Md5(String),
    Sha1(String),
}

impl FileHash {
    pub fn hash_type(&self) -> &'static str {
        match self {
            Self::Md5(_) => "md5",
            Self::Sha1(_) => "sha1",
        }
    }

    pub fn hash_value(&self) -> &str {
        match self {
            Self::Md5(value) | Self::Sha1(value) => value,
        }
    }

    pub fn has_value(&self) -> bool {
        !self.hash_value().trim().is_empty()
    }

    // Interim ADR-0006 (#215): consumed by media library DB hydration and #218/#219 workflows.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_type_and_value(hash_type: &str, hash_value: &str) -> Option<Self> {
        let normalized_value = hash_value.trim().to_ascii_lowercase();
        if normalized_value.is_empty() {
            return None;
        }
        match hash_type.trim().to_ascii_lowercase().as_str() {
            "md5" => Some(Self::Md5(normalized_value)),
            "sha1" => Some(Self::Sha1(normalized_value)),
            _ => None,
        }
    }
}

impl From<&str> for FileHash {
    fn from(s: &str) -> Self {
        if s.len() == 40 {
            Self::Sha1(s.to_lowercase())
        } else {
            Self::Md5(s.to_lowercase())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FileHash, RawFile};

    #[test]
    fn hash_from_str_detects_sha1_and_lowercases() {
        let sha1 = FileHash::from("ABCDEF0123456789ABCDEF0123456789ABCDEF01");
        let md5 = FileHash::from("ABCDEF0123456789ABCDEF0123456789");

        assert!(
            matches!(sha1, FileHash::Sha1(value) if value == "abcdef0123456789abcdef0123456789abcdef01")
        );
        assert!(matches!(md5, FileHash::Md5(value) if value == "abcdef0123456789abcdef0123456789"));
    }

    #[test]
    fn raw_file_keeps_import_relevant_fields() {
        let file = RawFile {
            id: Some("fid-1".into()),
            source_file_token: Some("tok-1".into()),
            name: "movie.mkv".into(),
            hash: FileHash::from("hash"),
            size: 42,
            path: "/share".into(),
        };

        assert_eq!(file.id.as_deref(), Some("fid-1"));
        assert_eq!(file.source_file_token.as_deref(), Some("tok-1"));
        assert_eq!(file.name, "movie.mkv");
        assert_eq!(file.size, 42);
        assert_eq!(file.path, "/share");
        assert!(file.hash.has_value());
        assert!(!FileHash::Md5(String::new()).has_value());
        assert!(!FileHash::Md5("   ".into()).has_value());
    }
}
