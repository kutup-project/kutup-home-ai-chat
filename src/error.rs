use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use tracing::error;

#[derive(Debug)]
pub enum ApiError {
    BadRequest(String),
    Unauthorized,
    WrongPassword,
    Forbidden(&'static str),
    NotFound,
    Conflict(&'static str),
    TooManyRequests,
    /// A usage limit is reached; `retry_at` is when usage can first drop (unix seconds).
    LimitReached {
        window: &'static str,
        kind: &'static str,
        limit: i64,
        retry_at: i64,
    },
    Upstream(String),
    Internal(anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let ApiError::LimitReached {
            window,
            kind,
            limit,
            retry_at,
        } = self
        {
            let body = json!({
                "error": format!("usage limit reached ({kind} per {window})"),
                "code": "limit",
                "window": window,
                "kind": kind,
                "limit": limit,
                "retry_at": retry_at,
            });
            return (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
        }
        let (status, msg) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "not logged in".into()),
            ApiError::WrongPassword => (StatusCode::UNAUTHORIZED, "wrong passphrase".into()),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m.into()),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not found".into()),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m.into()),
            ApiError::TooManyRequests => (
                StatusCode::TOO_MANY_REQUESTS,
                "too many attempts, wait a few minutes".into(),
            ),
            ApiError::Upstream(m) => (StatusCode::BAD_GATEWAY, m),
            ApiError::LimitReached { .. } => unreachable!("handled above"),
            ApiError::Internal(e) => {
                error!("internal error: {e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
            }
        };
        (status, Json(json!({ "error": msg }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError::Internal(e.into())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError::Internal(e)
    }
}
