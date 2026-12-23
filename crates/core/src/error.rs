//! Errors of our own API, in PostHog's format. The SDK endpoints have formats of
//! their own, see `docs/compat/sdk`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// Kind of error, such as `validation_error`.
    pub r#type: String,
    /// Stable code for programs.
    pub code: String,
    /// Text for people.
    pub detail: String,
    /// The input field that caused the error.
    pub attr: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{detail}")]
    Invalid {
        code: &'static str,
        detail: String,
        attr: Option<String>,
    },
    #[error("Authentication credentials were not provided or are invalid.")]
    NotAuthenticated,
    #[error("You do not have permission to do this.")]
    Forbidden,
    /// As `Forbidden`, with the reason: a setting of the organisation.
    #[error("{0}")]
    Refused(&'static str),
    /// Also for things that exist but belong to someone else.
    #[error("Not found.")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("Too many requests.")]
    TooManyRequests,
    #[error("{0}")]
    Unavailable(String),
    /// Logged, and never shown to the client.
    #[error("A server error occurred.")]
    Internal(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl ApiError {
    pub fn invalid(attr: &str, detail: impl Into<String>) -> Self {
        Self::Invalid {
            code: "invalid_input",
            detail: detail.into(),
            attr: Some(attr.to_owned()),
        }
    }

    pub fn internal(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Internal(error.into())
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::RowNotFound => Self::NotFound,
            sqlx::Error::PoolTimedOut => Self::Unavailable("The database is busy.".into()),
            // Waited too long for a lock, or for each other.
            sqlx::Error::Database(cause)
                if matches!(cause.code().as_deref(), Some("55P03" | "40P01")) =>
            {
                Self::Unavailable("The database is busy.".into())
            }
            // Postgres stores every character but this one, and nothing here has it, so it
            // is from the request.
            sqlx::Error::Database(cause)
                if matches!(cause.code().as_deref(), Some("22021" | "22P05")) =>
            {
                Self::Invalid {
                    code: "invalid_input",
                    detail: "A text has the character U+0000, which cannot be stored.".into(),
                    attr: None,
                }
            }
            other => Self::internal(other),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, kind, code) = match &self {
            Self::Invalid { code, .. } => (StatusCode::BAD_REQUEST, "validation_error", *code),
            Self::NotAuthenticated => (
                StatusCode::UNAUTHORIZED,
                "authentication_error",
                "not_authenticated",
            ),
            Self::Forbidden | Self::Refused(_) => (
                StatusCode::FORBIDDEN,
                "authentication_error",
                "permission_denied",
            ),
            Self::NotFound => (StatusCode::NOT_FOUND, "invalid_request", "not_found"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "validation_error", "conflict"),
            Self::TooManyRequests => (
                StatusCode::TOO_MANY_REQUESTS,
                "throttled_error",
                "throttled",
            ),
            Self::Unavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "server_error",
                "unavailable",
            ),
            Self::Internal(source) => {
                tracing::error!(error = %source, "request failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "server_error", "error")
            }
        };
        let detail = self.to_string();
        let attr = match self {
            Self::Invalid { attr, .. } => attr,
            _ => None,
        };
        let body = ErrorBody {
            r#type: kind.into(),
            code: code.into(),
            detail,
            attr,
        };
        (status, Json(body)).into_response()
    }
}
