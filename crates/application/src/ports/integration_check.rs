use std::{borrow::Cow, sync::Arc};

use serde::{Serialize, Serializer};

use bigbrother_domain::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IntegrationTarget {
    SourceTelegram,
    SourceSite { site_id: String },
    NotificationChannel { channel_id: String },
    Tmdb,
    Llm,
    Emby,
}

impl IntegrationTarget {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "sources.telegram" => Ok(Self::SourceTelegram),
            "tmdb" => Ok(Self::Tmdb),
            "llm" => Ok(Self::Llm),
            "emby" => Ok(Self::Emby),
            other => Err(format!("unknown integration target: {other}")),
        }
    }

    pub fn as_str(&self) -> Cow<'static, str> {
        match self {
            Self::SourceTelegram => Cow::Borrowed("sources.telegram"),
            Self::SourceSite { site_id } => Cow::Owned(format!("site:{site_id}")),
            Self::NotificationChannel { channel_id } => {
                Cow::Owned(format!("notification:{channel_id}"))
            }
            Self::Tmdb => Cow::Borrowed("tmdb"),
            Self::Llm => Cow::Borrowed("llm"),
            Self::Emby => Cow::Borrowed("emby"),
        }
    }
}

impl Serialize for IntegrationTarget {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IntegrationProbeDetails {
    Pan1 {
        uid: i64,
    },
    Llm {
        model: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        listed_models_count: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        model_listed: Option<bool>,
    },
    Emby {
        #[serde(skip_serializing_if = "Option::is_none")]
        server_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        server_id: Option<String>,
        notify_enabled: bool,
    },
    Telegram {
        bot_id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        first_name: String,
    },
    Ntfy {
        server_url: String,
        topic: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationProbeSuccess {
    pub message: String,
    pub details: Option<IntegrationProbeDetails>,
}

#[async_trait::async_trait]
pub trait IntegrationProbe: Send + Sync {
    async fn probe(&self, target: IntegrationTarget) -> AppResult<IntegrationProbeSuccess>;
}

pub type IntegrationProbeHandle = Arc<dyn IntegrationProbe>;
