#[derive(Debug, Clone, thiserror::Error)]
pub enum AppError {
    #[error("invalid parameter: {0}")]
    InvalidParameter(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("database error: {0}")]
    Database(String, bool),
    #[error("external service error: {0}")]
    ExternalService(String, bool),
    #[error("network error: {0}")]
    Network(String, bool),
    #[error("internal error: {0}")]
    Internal(String),
}

pub type AppResult<T> = std::result::Result<T, AppError>;

impl AppError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::InvalidParameter(_)
            | Self::NotFound(_)
            | Self::Unauthorized(_)
            | Self::Internal(_) => false,
            Self::Database(_, retryable)
            | Self::ExternalService(_, retryable)
            | Self::Network(_, retryable) => *retryable,
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::Internal(e.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::Internal(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_error_maps_to_non_retryable_internal() {
        let error = AppError::from(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "permission denied",
        ));

        assert!(matches!(error, AppError::Internal(_)));
        assert!(!error.is_retryable());
        assert!(error.to_string().contains("permission denied"));
    }

    #[test]
    fn serde_json_error_maps_to_non_retryable_internal() {
        let json_err = serde_json::from_str::<serde_json::Value>("{bad").unwrap_err();
        let error = AppError::from(json_err);

        assert!(matches!(error, AppError::Internal(_)));
        assert!(!error.is_retryable());
    }
}
