//! Errors of the SDK endpoints, with PostHog's exact bodies.

use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SdkError {
    #[error("{0}")]
    BadRequest(String),
    #[error("Failed to decode request: {0}. Please check your request format and try again.")]
    Undecodable(String),
    #[error(
        "Decompressed request body exceeded {limit} bytes (got {size}). \
         If this is a legitimate workload, contact PostHog support."
    )]
    TooLarge { size: usize, limit: usize },
    #[error(
        "The distinct_id field is missing from the request. Please include a valid identifier."
    )]
    NoDistinctId,
    #[error("No API token provided. Please include a valid API token in your request.")]
    NoToken,
    #[error(
        "The provided API key is invalid or has expired. \
         Please check your API key and try again."
    )]
    UnknownToken,
    #[error("Authentication credentials were not provided.")]
    NoCredentials,
    #[error("Secret API token is invalid.")]
    UnknownSecretKey,
    #[error("Personal API key is invalid.")]
    UnknownPersonalKey,
    #[error("Personal API key lacks required scopes (feature_flag:read or feature_flag:write).")]
    NoScope,
    #[error(
        "Our database service is currently unavailable. \
         This is likely a temporary issue. Please try again later."
    )]
    DatabaseUnavailable,
    #[error(
        "A service dependency is temporarily unavailable. \
         This is likely a temporary issue. Please try again later."
    )]
    NotReady,
}

impl SdkError {
    pub fn unavailable(error: ApiError) -> Self {
        tracing::warn!(%error, "flags cannot be read");
        Self::DatabaseUnavailable
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) | Self::Undecodable(_) | Self::NoDistinctId => {
                StatusCode::BAD_REQUEST
            }
            Self::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            Self::NoToken
            | Self::UnknownToken
            | Self::NoCredentials
            | Self::UnknownSecretKey
            | Self::UnknownPersonalKey => StatusCode::UNAUTHORIZED,
            Self::NoScope => StatusCode::FORBIDDEN,
            Self::DatabaseUnavailable | Self::NotReady => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// Seconds. PostHog sends none, but proxies and SDKs that know it should not hurry.
const RETRY_AFTER: HeaderValue = HeaderValue::from_static("5");

impl IntoResponse for SdkError {
    fn into_response(self) -> Response {
        let status = self.status();
        let code = match status {
            StatusCode::UNAUTHORIZED => match self {
                Self::NoToken | Self::NoCredentials => "not_authenticated",
                _ => "authentication_failed",
            },
            StatusCode::FORBIDDEN => "permission_denied",
            StatusCode::SERVICE_UNAVAILABLE => {
                let wait = [(header::RETRY_AFTER, RETRY_AFTER)];
                return (status, wait, self.to_string()).into_response();
            }
            _ => return (status, self.to_string()).into_response(),
        };
        let body = ErrorBody {
            r#type: "authentication_error".into(),
            code: code.into(),
            detail: self.to_string(),
            attr: None,
        };
        (status, Json(body)).into_response()
    }
}
