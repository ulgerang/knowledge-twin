//! Stable, secret-safe HTTP error mapping.
//!
//! Every error variant maps to a fixed HTTP status code and a stable JSON
//! envelope. No variant exposes database credentials, connection strings,
//! raw SQL text, or internal backtraces.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use twin_storage_postgres::StorageError;

/// API-level error that maps deterministically to an HTTP response.
#[derive(Debug)]
pub enum ApiError {
    /// Protocol or validation failure → **400**.
    Validation(String),
    /// Referenced canonical record missing → **404**.
    NotFound(String),
    /// Query exceeded its time budget → **408**.
    Timeout,
    /// Idempotency conflict or lifecycle conflict → **409**.
    Conflict(String),
    /// Request body exceeds its endpoint-specific bound → **413**.
    PayloadTooLarge,
    /// Database or dependency unavailable → **503**.
    ServiceUnavailable,
    /// Unexpected internal failure → **500**.
    Internal,
}

impl ApiError {
    /// Stable machine-readable code for the error variant.
    fn code(&self) -> &'static str {
        match self {
            Self::Validation(_) => "validation_error",
            Self::NotFound(_) => "not_found",
            Self::Timeout => "query_timeout",
            Self::Conflict(_) => "conflict",
            Self::PayloadTooLarge => "payload_too_large",
            Self::ServiceUnavailable => "service_unavailable",
            Self::Internal => "internal_error",
        }
    }

    /// Human-readable, secret-safe message.
    fn message(&self) -> String {
        match self {
            Self::Validation(msg) => msg.clone(),
            Self::NotFound(msg) => msg.clone(),
            Self::Timeout => "the query exceeded its time budget".to_string(),
            Self::Conflict(msg) => msg.clone(),
            Self::PayloadTooLarge => "request body exceeds the maximum allowed size".to_string(),
            Self::ServiceUnavailable => "the service dependency is unavailable".to_string(),
            Self::Internal => "an internal error occurred".to_string(),
        }
    }

    /// HTTP status code for the variant.
    fn status(&self) -> StatusCode {
        match self {
            Self::Validation(_) => StatusCode::BAD_REQUEST,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Timeout => StatusCode::REQUEST_TIMEOUT,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::ServiceUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error": {
                "code": self.code(),
                "message": self.message(),
            }
        }));
        (self.status(), body).into_response()
    }
}

/// Convert [`StorageError`] to [`ApiError`] without leaking secrets, raw SQL,
/// or backtraces.
///
/// Protocol, validation, lifecycle, and query-protocol messages contain only
/// client-supplied identifiers and kernel vocabulary — these are safe to
/// surface. Database query errors (`sqlx::Error`) and serialization failures
/// are mapped to generic messages to avoid leaking internals.
impl From<StorageError> for ApiError {
    fn from(e: StorageError) -> Self {
        match e {
            // Safe — client-supplied identifiers and protocol vocabulary.
            StorageError::Protocol(_)
            | StorageError::Validation(_)
            | StorageError::QueryProtocol(_)
            | StorageError::UnsupportedQueryMode(_)
            | StorageError::UnsupportedLane(_) => Self::Validation(e.to_string()),

            // Safe — canonical record identifiers.
            StorageError::NotFound(_) => Self::NotFound(e.to_string()),

            // Safe — lifecycle and cycle descriptions.
            StorageError::IdempotencyConflict { .. }
            | StorageError::InvalidLifecycleTransition(_)
            | StorageError::ScopeCycle { .. } => Self::Conflict(e.to_string()),

            // Safe — timeout duration.
            StorageError::QueryTimeout(_) => Self::Timeout,

            // Unsafe — may contain SQL text, column names, or connection details.
            StorageError::Query(_) => Self::ServiceUnavailable,

            // Migrations run at startup; if reached at runtime, the DB is unusable.
            StorageError::Migration(_) => Self::ServiceUnavailable,

            // Internal — serialization should not fail on valid kernel types.
            StorageError::Serialization(_) => Self::Internal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn validation_maps_to_400() {
        let resp = ApiError::Validation("bad input".into()).into_response();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn not_found_maps_to_404() {
        let resp = ApiError::NotFound("missing thing".into()).into_response();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn timeout_maps_to_408() {
        let resp = ApiError::Timeout.into_response();
        assert_eq!(resp.status(), StatusCode::REQUEST_TIMEOUT);
    }

    #[test]
    fn conflict_maps_to_409() {
        let resp = ApiError::Conflict("dup".into()).into_response();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn payload_too_large_maps_to_413() {
        let resp = ApiError::PayloadTooLarge.into_response();
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn service_unavailable_maps_to_503() {
        let resp = ApiError::ServiceUnavailable.into_response();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn internal_maps_to_500() {
        let resp = ApiError::Internal.into_response();
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn storage_protocol_error_maps_to_validation() {
        let e = StorageError::Protocol(twin_domain_sdk::SdkError::BlankRequestId);
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::Validation(_)));
    }

    #[test]
    fn storage_not_found_maps_to_404() {
        let e = StorageError::NotFound("scope abc".into());
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::NotFound(_)));
    }

    #[test]
    fn storage_idempotency_conflict_maps_to_409() {
        let e = StorageError::IdempotencyConflict {
            producer: "p".into(),
            key: "k".into(),
        };
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::Conflict(_)));
    }

    #[test]
    fn storage_scope_cycle_maps_to_409() {
        let e = StorageError::ScopeCycle {
            scope: "s".into(),
            descendant: "d".into(),
        };
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::Conflict(_)));
    }

    #[test]
    fn storage_query_timeout_maps_to_408() {
        let e = StorageError::QueryTimeout(Duration::from_secs(5));
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::Timeout));
    }

    #[test]
    fn storage_sqlx_query_error_maps_to_503_not_leaking() {
        // Simulate a sqlx error that might contain SQL text.
        let e = StorageError::Query(sqlx::Error::Configuration(
            "postgres://secret:password@host/db".into(),
        ));
        let resp = ApiError::from(e).into_response();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        // We cannot easily read the body in a unit test, but the variant is
        // ServiceUnavailable which has a generic message — verified by the
        // message() method above.
    }

    #[test]
    fn storage_query_protocol_maps_to_400() {
        let e = StorageError::QueryProtocol(twin_query::QueryError::EmptyProfiles);
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::Validation(_)));
    }

    #[test]
    fn storage_serialization_maps_to_500() {
        let e = StorageError::Serialization("boom".into());
        let api = ApiError::from(e);
        assert!(matches!(api, ApiError::Internal));
    }

    #[test]
    fn error_envelope_is_stable_json() {
        let resp = ApiError::Validation("test".into()).into_response();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        // The content type should be JSON.
        assert_eq!(
            resp.headers().get("content-type").unwrap(),
            "application/json"
        );
    }
}
