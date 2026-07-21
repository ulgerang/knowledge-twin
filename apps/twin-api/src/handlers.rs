//! HTTP handler functions for health, event ingest, and hybrid query.

use std::time::{Duration, Instant};

use axum::Json;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use time::OffsetDateTime;
use twin_core::EventId;
use twin_domain_sdk::{PackEventSubmission, PackManifest};
use twin_query::HybridQueryResponse;
use twin_storage_postgres::EventReceipt;

use crate::error::ApiError;
use crate::router::AppState;

/// Maximum JSON request body size: 1 MiB.
pub(crate) const MAX_BODY_BYTES: usize = 1_048_576; // 1 MiB

/// Maximum JSON request body size for atomic event batches: 16 MiB.
pub(crate) const MAX_BATCH_BODY_BYTES: usize = 16 * 1_048_576;

/// Bounded readiness probe timeout.
const READINESS_TIMEOUT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// Health
// ---------------------------------------------------------------------------

/// `GET /livez` — process liveness (always 200 when the process is running).
pub async fn livez() -> impl IntoResponse {
    (StatusCode::OK, Json(serde_json::json!({"status": "ok"})))
}

/// `GET /readyz` — bounded PostgreSQL readiness.
///
/// Returns 200 when the database answers `SELECT 1` within the readiness
/// budget, or 503 otherwise. The 503 body never reveals connection details.
pub async fn readyz(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let result = tokio::time::timeout(
        READINESS_TIMEOUT,
        sqlx::query("SELECT 1").fetch_one(&state.pool),
    )
    .await;

    match result {
        Ok(Ok(_)) => Ok((StatusCode::OK, Json(serde_json::json!({"status": "ready"})))),
        Ok(Err(_)) | Err(_) => Err(ApiError::ServiceUnavailable),
    }
}

// ---------------------------------------------------------------------------
// Event ingest
// ---------------------------------------------------------------------------

/// Request body for `POST /v1/events`.
#[derive(Debug, Deserialize)]
pub struct EventRequest {
    pub manifest: PackManifest,
    pub submission: PackEventSubmission,
}

/// Request body for `POST /v1/events/batch`.
#[derive(Debug, Deserialize)]
pub struct EventBatchRequest {
    pub manifest: PackManifest,
    pub submissions: Vec<PackEventSubmission>,
}

/// Receipt returned for `POST /v1/events`.
///
/// `recorded_at` is always serialized as an RFC 3339 string.
#[derive(Debug, serde::Serialize)]
pub struct EventReceiptResponse {
    pub event_id: EventId,
    pub ledger_sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub recorded_at: OffsetDateTime,
    pub duplicate: bool,
}

impl From<EventReceipt> for EventReceiptResponse {
    fn from(r: EventReceipt) -> Self {
        Self {
            event_id: r.event_id,
            ledger_sequence: r.ledger_sequence,
            recorded_at: r.recorded_at,
            duplicate: r.duplicate,
        }
    }
}

/// Ordered receipts returned for `POST /v1/events/batch`.
#[derive(Debug, serde::Serialize)]
pub struct EventBatchReceiptResponse {
    pub receipts: Vec<EventReceiptResponse>,
}

/// `POST /v1/events` — accept a Pack manifest and submission and append through
/// the canonical `append_pack_event` transaction.
pub async fn create_event(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<EventReceiptResponse>, ApiError> {
    let bytes = read_json_body(req, MAX_BODY_BYTES).await?;

    let request: EventRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;

    let receipt = state
        .store
        .append_pack_event(&request.submission, &request.manifest)
        .await?;

    Ok(Json(EventReceiptResponse::from(receipt)))
}

/// `POST /v1/events/batch` — append an ordered batch in one canonical
/// PostgreSQL transaction.
pub async fn create_event_batch(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<EventBatchReceiptResponse>, ApiError> {
    let bytes = read_json_body(req, MAX_BATCH_BODY_BYTES).await?;

    let request: EventBatchRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;

    let receipts = state
        .store
        .append_pack_events(&request.submissions, &request.manifest)
        .await?
        .into_iter()
        .map(EventReceiptResponse::from)
        .collect();

    Ok(Json(EventBatchReceiptResponse { receipts }))
}

// ---------------------------------------------------------------------------
// Hybrid query
// ---------------------------------------------------------------------------

/// `POST /v1/query` — execute a hybrid query through PostgreSQL hard filters
/// and final revalidation.
///
/// The installed service never accepts caller-supplied external projection
/// candidates and never supplies a source reconciler.
pub async fn query(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Response, ApiError> {
    let bytes = read_json_body(req, MAX_BODY_BYTES).await?;

    let request: twin_query::HybridQueryRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;

    let started = Instant::now();
    let response: HybridQueryResponse = state
        .store
        .execute_hybrid_query(&request, &[], None)
        .await?;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;

    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("server-timing"),
        HeaderValue::from_str(&format!("kt_query;dur={elapsed_ms:.3}"))
            .map_err(|_| ApiError::Internal)?,
    );

    Ok((headers, Json(response)).into_response())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Read a request body up to the caller's endpoint-specific limit.
async fn read_json_body(req: Request<Body>, max_bytes: usize) -> Result<Vec<u8>, ApiError> {
    let bytes = axum::body::to_bytes(req.into_body(), max_bytes)
        .await
        .map_err(|_| ApiError::PayloadTooLarge)?;
    Ok(bytes.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_body_is_one_mebibyte() {
        assert_eq!(MAX_BODY_BYTES, 1_048_576);
        assert_eq!(MAX_BODY_BYTES, 1024 * 1024);
    }

    #[test]
    fn batch_body_is_sixteen_mebibytes() {
        assert_eq!(MAX_BATCH_BODY_BYTES, 16 * 1024 * 1024);
    }

    #[test]
    fn event_receipt_response_serializes_rfc3339() {
        let response = EventReceiptResponse {
            event_id: EventId::new(),
            ledger_sequence: 42,
            recorded_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap(),
            duplicate: false,
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains("\"recorded_at\":\"2023-11-14T22:13:20Z\""));
        assert!(json.contains("\"duplicate\":false"));
        assert!(json.contains("\"ledger_sequence\":42"));
        assert!(json.contains("\"event_id\""));
    }
}
