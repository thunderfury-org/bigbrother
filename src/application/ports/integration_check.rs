use std::sync::Arc;

use serde::Serialize;

use crate::error::AppResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationTarget {
    Pan1,
    Tmdb,
    Openai,
    Emby,
    Telegram,
}

impl IntegrationTarget {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "pan1" => Ok(Self::Pan1),
            "tmdb" => Ok(Self::Tmdb),
            "openai" => Ok(Self::Openai),
            "emby" => Ok(Self::Emby),
            "telegram" => Ok(Self::Telegram),
            other => Err(format!("unknown integration target: {other}")),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pan1 => "pan1",
            Self::Tmdb => "tmdb",
            Self::Openai => "openai",
            Self::Emby => "emby",
            Self::Telegram => "telegram",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IntegrationProbeDetails {
    Pan1 {
        uid: i64,
    },
    Openai {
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
