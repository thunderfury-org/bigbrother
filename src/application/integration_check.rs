use chrono::{DateTime, Utc};

use crate::application::ports::{
    IntegrationProbeDetails, IntegrationProbeHandle, IntegrationTarget,
};
use bigbrother_domain::error::AppError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationCheckOutcome {
    pub target: IntegrationTarget,
    pub ok: bool,
    pub checked_at: DateTime<Utc>,
    pub message: String,
    pub details: Option<IntegrationProbeDetails>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct IntegrationCheckFailure {
    pub error: AppError,
    pub outcome: IntegrationCheckOutcome,
}

#[derive(Clone)]
pub struct IntegrationCheckService {
    probe: IntegrationProbeHandle,
}

impl IntegrationCheckService {
    pub fn new(probe: IntegrationProbeHandle) -> Self {
        Self { probe }
    }

    pub async fn test_connection(
        &self,
        target: IntegrationTarget,
    ) -> Result<IntegrationCheckOutcome, Box<IntegrationCheckFailure>> {
        let checked_at = Utc::now();
        match self.probe.probe(target.clone()).await {
            Ok(success) => Ok(IntegrationCheckOutcome {
                target,
                ok: true,
                checked_at,
                message: success.message,
                details: success.details,
                error: None,
            }),
            Err(error) => {
                let message = match &error {
                    AppError::InvalidParameter(_) => "配置未完成".to_owned(),
                    AppError::NotFound(_) => "未找到对应配置".to_owned(),
                    AppError::Unauthorized(_) => "鉴权失败".to_owned(),
                    _ => "连接测试失败".to_owned(),
                };
                let outcome = IntegrationCheckOutcome {
                    target,
                    ok: false,
                    checked_at,
                    message,
                    details: None,
                    error: Some(error.to_string()),
                };
                Err(Box::new(IntegrationCheckFailure { error, outcome }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::application::ports::{IntegrationProbe, IntegrationProbeSuccess};
    use bigbrother_domain::error::AppResult;

    #[derive(Default)]
    struct StubProbe {
        last_target: Mutex<Option<IntegrationTarget>>,
        next_result: Mutex<Option<AppResult<IntegrationProbeSuccess>>>,
    }

    impl StubProbe {
        fn new(result: AppResult<IntegrationProbeSuccess>) -> Arc<Self> {
            Arc::new(Self {
                last_target: Mutex::new(None),
                next_result: Mutex::new(Some(result)),
            })
        }
    }

    #[async_trait::async_trait]
    impl IntegrationProbe for StubProbe {
        async fn probe(&self, target: IntegrationTarget) -> AppResult<IntegrationProbeSuccess> {
            *self.last_target.lock().unwrap() = Some(target);
            self.next_result
                .lock()
                .unwrap()
                .take()
                .expect("stub result configured")
        }
    }

    #[test]
    fn target_parse_handles_supported_and_unknown_values() {
        assert_eq!(
            IntegrationTarget::parse("sources.telegram").unwrap(),
            IntegrationTarget::SourceTelegram
        );
        assert_eq!(
            IntegrationTarget::parse("tmdb").unwrap(),
            IntegrationTarget::Tmdb
        );
        assert_eq!(
            IntegrationTarget::parse("llm").unwrap(),
            IntegrationTarget::Llm
        );
        assert_eq!(
            IntegrationTarget::parse("emby").unwrap(),
            IntegrationTarget::Emby
        );
        assert!(IntegrationTarget::parse("openai").is_err());
        assert!(IntegrationTarget::parse("pan1").is_err());
        assert!(IntegrationTarget::parse("pan123").is_err());
        assert!(IntegrationTarget::parse("unknown").is_err());
    }

    #[tokio::test]
    async fn test_connection_maps_success_with_details() {
        let probe = StubProbe::new(Ok(IntegrationProbeSuccess {
            message: "Telegram 机器人连接正常（@demo_bot）".to_owned(),
            details: Some(IntegrationProbeDetails::Telegram {
                bot_id: 42,
                username: Some("demo_bot".to_owned()),
                first_name: "Demo".to_owned(),
            }),
        }));
        let service = IntegrationCheckService::new(probe.clone());

        let outcome = service
            .test_connection(IntegrationTarget::SourceTelegram)
            .await
            .unwrap();

        assert_eq!(
            *probe.last_target.lock().unwrap(),
            Some(IntegrationTarget::SourceTelegram)
        );
        assert!(outcome.ok);
        assert_eq!(outcome.target, IntegrationTarget::SourceTelegram);
        assert!(outcome.error.is_none());
        assert!(matches!(
            outcome.details,
            Some(IntegrationProbeDetails::Telegram { bot_id: 42, .. })
        ));
    }

    #[tokio::test]
    async fn test_connection_classifies_unconfigured_auth_and_upstream_failures() {
        for (error, expected_msg) in [
            (
                AppError::InvalidParameter("missing key".to_owned()),
                "配置未完成",
            ),
            (
                AppError::NotFound("missing site".to_owned()),
                "未找到对应配置",
            ),
            (AppError::Unauthorized("bad token".to_owned()), "鉴权失败"),
            (
                AppError::ExternalService("timeout".to_owned(), true),
                "连接测试失败",
            ),
        ] {
            let probe = StubProbe::new(Err(error));
            let service = IntegrationCheckService::new(probe);
            let failure = service
                .test_connection(IntegrationTarget::Llm)
                .await
                .unwrap_err();
            assert!(!failure.outcome.ok);
            assert_eq!(failure.outcome.message, expected_msg);
            assert!(failure.outcome.error.is_some());
            assert!(failure.outcome.details.is_none());
        }
    }
}
