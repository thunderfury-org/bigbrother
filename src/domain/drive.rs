use serde::{Deserialize, Serialize};

use crate::domain::share::FileHash;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveProviderKind {
    Pan123,
    Pan115,
    Quark,
}

impl DriveProviderKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Pan123 => "pan123",
            Self::Pan115 => "pan115",
            Self::Quark => "quark",
        }
    }

    pub const fn capabilities(&self) -> DriveCapabilities {
        match self {
            Self::Pan123 => DriveCapabilities {
                supports_same_provider_share_save: true,
                supported_hash_algorithms: &[DriveHashAlgorithm::Md5, DriveHashAlgorithm::Sha1],
                download_url_requires_user_agent: false,
            },
            Self::Pan115 => DriveCapabilities {
                supports_same_provider_share_save: true,
                // Per ADR-0007: Pan115 OpenAPI cannot perform blind hash-only rapid uploads;
                // hash-only rapid upload / cross-provider fallback is restricted to Pan123.
                supported_hash_algorithms: &[],
                download_url_requires_user_agent: true,
            },
            Self::Quark => DriveCapabilities {
                supports_same_provider_share_save: true,
                // Per ADR-0007 & ADR-0009: Quark hash rapid upload requires dual MD5+SHA1;
                // blind single-hash Upload routing remains restricted to Pan123.
                supported_hash_algorithms: &[],
                download_url_requires_user_agent: false,
            },
        }
    }
}

impl std::fmt::Display for DriveProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveHashAlgorithm {
    Md5,
    Sha1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriveCapabilities {
    pub supports_same_provider_share_save: bool,
    pub supported_hash_algorithms: &'static [DriveHashAlgorithm],
    pub download_url_requires_user_agent: bool,
}

impl DriveCapabilities {
    pub fn supports_hash(&self, hash: &FileHash) -> bool {
        if !hash.has_value() {
            return false;
        }
        let alg = match hash {
            FileHash::Md5(_) => DriveHashAlgorithm::Md5,
            FileHash::Sha1(_) => DriveHashAlgorithm::Sha1,
        };
        self.supported_hash_algorithms.contains(&alg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_capabilities_match_supported_hash_algorithms() {
        let md5 = FileHash::Md5("a".repeat(32));
        let sha1 = FileHash::Sha1("b".repeat(40));

        let pan123 = DriveProviderKind::Pan123.capabilities();
        assert!(pan123.supports_same_provider_share_save);
        assert!(pan123.supports_hash(&md5));
        assert!(pan123.supports_hash(&sha1));
        assert!(!pan123.download_url_requires_user_agent);

        let pan115 = DriveProviderKind::Pan115.capabilities();
        assert!(pan115.supports_same_provider_share_save);
        assert!(!pan115.supports_hash(&md5));
        assert!(!pan115.supports_hash(&sha1));
        assert!(pan115.download_url_requires_user_agent);

        let empty_md5 = FileHash::Md5(String::new());
        assert!(!pan123.supports_hash(&empty_md5));

        let quark = DriveProviderKind::Quark.capabilities();
        assert!(quark.supports_same_provider_share_save);
        assert!(!quark.supports_hash(&md5));
        assert!(!quark.supports_hash(&sha1));
        assert!(!quark.download_url_requires_user_agent);
    }
}
