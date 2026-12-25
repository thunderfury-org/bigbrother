use sea_orm::error::DbErr;

use bigbrother_clients::RequestError;
use bigbrother_domain::error::AppError;

// Intentionally mirrored in crates/telegram/src/document_stage.rs so bigbrother-telegram has zero dependency on bigbrother-infra.
pub fn map_teloxide_request_err(e: teloxide::RequestError) -> AppError {
    match e {
        teloxide::RequestError::Network(_) => AppError::Network(e.to_string(), true),
        teloxide::RequestError::RetryAfter(_) => AppError::ExternalService(e.to_string(), true),
        teloxide::RequestError::Api(_)
        | teloxide::RequestError::InvalidJson { .. }
        | teloxide::RequestError::Io(_)
        | teloxide::RequestError::MigrateToChatId(_) => {
            AppError::ExternalService(e.to_string(), false)
        }
    }
}

pub(crate) fn map_db_err(e: DbErr) -> AppError {
    let retryable = matches!(
        e,
        DbErr::ConnectionAcquire(_) | DbErr::Conn(_) | DbErr::Exec(_) | DbErr::Query(_)
    );
    AppError::Database(e.to_string(), retryable)
}

pub(crate) fn map_client_request_err(e: RequestError) -> AppError {
    match e {
        RequestError::ShareCancelled(_) => AppError::ExternalService(e.to_string(), false),
        RequestError::NotFound(_) => AppError::NotFound(e.to_string()),
        RequestError::Unauthorized
        | RequestError::TooManyRequests
        | RequestError::ServerError(_) => AppError::ExternalService(e.to_string(), true),
        RequestError::BadRequest(_) => AppError::InvalidParameter(e.to_string()),
        RequestError::ConnectError(_) | RequestError::Timeout(_) => {
            AppError::Network(e.to_string(), true)
        }
        RequestError::AlreadyExists | RequestError::Other(_) => AppError::Internal(e.to_string()),
    }
}

// Unlike `map_client_request_err` (which treats upstream 401/403 as retryable ExternalService),
// ntfy 401/403 indicates invalid credentials or topic ACL denial and is non-retryable Unauthorized.
pub(crate) fn map_ntfy_request_error(err: RequestError) -> AppError {
    match err {
        RequestError::ConnectError(msg) | RequestError::Timeout(msg) => {
            AppError::Network(msg, true)
        }
        RequestError::TooManyRequests => {
            AppError::ExternalService("ntfy 请求频率受限 (429)".to_owned(), true)
        }
        RequestError::ServerError(msg) => AppError::ExternalService(msg, true),
        RequestError::Unauthorized => {
            AppError::Unauthorized("ntfy 鉴权失败或无权发布到目标主题 (401/403)".to_owned())
        }
        RequestError::NotFound(msg) => AppError::NotFound(msg),
        RequestError::BadRequest(msg) => AppError::InvalidParameter(msg),
        RequestError::ShareCancelled(msg) | RequestError::Other(msg) => {
            AppError::ExternalService(msg, false)
        }
        RequestError::AlreadyExists => {
            AppError::Internal("unexpected already exists error".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_cancelled_maps_to_external_service_not_retryable() {
        let error =
            map_client_request_err(RequestError::ShareCancelled("该分享已被取消".to_owned()));

        assert!(matches!(error, AppError::ExternalService(_, false)));
        assert!(!error.is_retryable());
        assert!(error.to_string().contains("该分享已被取消"));
    }

    #[test]
    fn bad_request_maps_to_invalid_parameter() {
        let error = map_client_request_err(RequestError::BadRequest("status: 400".to_owned()));

        assert!(matches!(error, AppError::InvalidParameter(_)));
        assert!(!error.is_retryable());
    }

    #[test]
    fn connect_error_maps_to_network_retryable() {
        let error = map_client_request_err(RequestError::ConnectError("dns failed".to_owned()));

        assert!(matches!(error, AppError::Network(_, true)));
        assert!(error.is_retryable());
    }

    #[test]
    fn timeout_maps_to_network_retryable() {
        let error = map_client_request_err(RequestError::Timeout("request timed out".to_owned()));

        assert!(matches!(error, AppError::Network(_, true)));
        assert!(error.is_retryable());
    }

    #[test]
    fn server_error_maps_to_external_service_retryable() {
        let error = map_client_request_err(RequestError::ServerError("status: 500".to_owned()));

        assert!(matches!(error, AppError::ExternalService(_, true)));
        assert!(error.is_retryable());
    }

    #[test]
    fn too_many_requests_maps_to_external_service_retryable() {
        let error = map_client_request_err(RequestError::TooManyRequests);

        assert!(matches!(error, AppError::ExternalService(_, true)));
        assert!(error.is_retryable());
    }

    #[test]
    fn other_maps_to_internal() {
        let error = map_client_request_err(RequestError::Other("decode failed".to_owned()));

        assert!(matches!(error, AppError::Internal(_)));
        assert!(!error.is_retryable());
    }

    #[test]
    fn not_found_maps_to_app_error_not_found() {
        let error = map_client_request_err(RequestError::NotFound("dir missing".to_owned()));

        assert!(matches!(error, AppError::NotFound(_)));
        assert!(!error.is_retryable());
        assert!(error.to_string().contains("dir missing"));
    }

    #[test]
    fn db_err_preserves_retryable_semantics() {
        let retryable = map_db_err(DbErr::Query(sea_orm::RuntimeErr::Internal(
            "busy".to_owned(),
        )));
        assert!(matches!(retryable, AppError::Database(_, true)));
        assert!(retryable.is_retryable());

        let non_retryable = map_db_err(DbErr::RecordNotFound("missing".to_owned()));
        assert!(matches!(non_retryable, AppError::Database(_, false)));
        assert!(!non_retryable.is_retryable());
    }

    #[test]
    fn teloxide_request_retry_after_maps_to_retryable_external_service() {
        let error = map_teloxide_request_err(teloxide::RequestError::RetryAfter(
            teloxide::types::Seconds::from_seconds(3),
        ));
        assert!(matches!(error, AppError::ExternalService(_, true)));
        assert!(error.is_retryable());

        let io_err = map_teloxide_request_err(teloxide::RequestError::Io(std::sync::Arc::new(
            std::io::Error::other("broken pipe"),
        )));
        assert!(matches!(io_err, AppError::ExternalService(_, false)));
        assert!(!io_err.is_retryable());
    }

    #[test]
    fn maps_retryable_ntfy_errors() {
        for err in [
            RequestError::ConnectError("conn refused".to_owned()),
            RequestError::Timeout("timed out".to_owned()),
            RequestError::TooManyRequests,
            RequestError::ServerError("status: 500".to_owned()),
        ] {
            let mapped = map_ntfy_request_error(err);
            assert!(mapped.is_retryable(), "expected retryable: {mapped}");
        }
    }

    #[test]
    fn maps_non_retryable_ntfy_errors_including_unauthorized() {
        for err in [
            RequestError::Unauthorized,
            RequestError::NotFound("resource not found".to_owned()),
            RequestError::BadRequest("status: 400".to_owned()),
            RequestError::BadRequest("status: 413".to_owned()),
            RequestError::Other("unexpected".to_owned()),
            RequestError::ShareCancelled("cancelled".to_owned()),
            RequestError::AlreadyExists,
        ] {
            let mapped = map_ntfy_request_error(err);
            assert!(!mapped.is_retryable(), "expected non-retryable: {mapped}");
        }
        assert!(matches!(
            map_ntfy_request_error(RequestError::Unauthorized),
            AppError::Unauthorized(_)
        ));
    }
}
