use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;

use bigbrother_domain::error::AppError;

pub(crate) fn json_response<T: Serialize>(status: StatusCode, body: &T) -> Response {
    let bytes = match serde_json::to_vec(body) {
        Ok(value) => value,
        Err(err) => {
            return app_error_to_response(AppError::Internal(format!(
                "failed to serialize response: {err}"
            )));
        }
    };
    (status, [(header::CONTENT_TYPE, "application/json")], bytes).into_response()
}

pub(crate) fn bad_request(message: String) -> Response {
    (StatusCode::BAD_REQUEST, message).into_response()
}

pub(crate) fn app_error_status(err: &AppError) -> StatusCode {
    match err {
        AppError::InvalidParameter(_) => StatusCode::BAD_REQUEST,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub(crate) fn upstream_app_error_status(error: &AppError) -> StatusCode {
    match error {
        AppError::Network(_, _) | AppError::ExternalService(_, _) => StatusCode::BAD_GATEWAY,
        other => app_error_status(other),
    }
}

pub(crate) fn app_error_to_response(err: AppError) -> Response {
    (app_error_status(&err), err.to_string()).into_response()
}
