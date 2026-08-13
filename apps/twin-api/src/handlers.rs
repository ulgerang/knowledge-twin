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
use twin_domain_sdk::{
    CandidateClaimEndpoint, CandidateClaimProjectionRequest, CandidateLensCoverageRequest,
    CandidateLensRunRequest, CandidateSemanticProjectionRequest,
    CandidateTypedFactProjectionRequest, PackEventSubmission, PackManifest,
};
use twin_query::{ClaimEndpoint, HybridQueryResponse, LensSelection};
use twin_storage_postgres::{
    ClaimInput, ClaimProjectionBatch, ClaimProjectionSink, EventReceipt, EvidenceSliceInput,
    FactInput, FactProjectionBatch, LensProjectionCoverageSink, LensProjectionRunInput,
    ReferentInput, SemanticMemoryUnitInput, SemanticProjectionBatch, SemanticProjectionSink,
    TypedFactProjectionSink, evidence_slice_id, referent_id,
};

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

/// Public wrapper for a disposable candidate Claim projection.  The manifest
/// is used solely to validate a Pack-owned Lens declaration.
#[derive(Debug, Deserialize)]
pub struct CandidateClaimsRequest {
    pub manifest: PackManifest,
    pub request: CandidateClaimProjectionRequest,
}

#[derive(Debug, Deserialize)]
pub struct CandidateLensRunApiRequest {
    pub manifest: PackManifest,
    pub request: CandidateLensRunRequest,
}

#[derive(Debug, Deserialize)]
pub struct CandidateLensCoverageApiRequest {
    pub manifest: PackManifest,
    pub request: CandidateLensCoverageRequest,
}

/// Public wrapper for a disposable candidate semantic-memory projection.
/// Embeddings are precomputed by the caller; storage only validates and stores.
#[derive(Debug, Deserialize)]
pub struct CandidateSemanticRequest {
    pub manifest: PackManifest,
    pub request: CandidateSemanticProjectionRequest,
}

#[derive(Debug, serde::Serialize)]
pub struct CandidateProjectionReceipt {
    pub projected_ledger_seq: i64,
    pub claims: usize,
    pub evidence_slices: usize,
    pub referents: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct CandidateSemanticReceipt {
    pub projected_ledger_seq: i64,
    pub units: usize,
    pub dimension: usize,
}

/// Public wrapper for a disposable typed-fact projection.
#[derive(Debug, Deserialize)]
pub struct CandidateTypedFactRequest {
    pub manifest: PackManifest,
    pub request: CandidateTypedFactProjectionRequest,
}

#[derive(Debug, serde::Serialize)]
pub struct CandidateTypedFactReceipt {
    pub projected_ledger_seq: i64,
    pub facts: usize,
    pub derived: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct CandidateLensRunReceipt {
    pub canonical_boundary_seq: i64,
    pub eligible_source_count: i64,
    pub covered_source_count: i64,
    pub complete: bool,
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

/// `POST /v1/working-memory` — bounded, read-only candidate task view.
pub async fn working_memory(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<twin_query::WorkingMemoryView>, ApiError> {
    let bytes = read_json_body(req, MAX_BODY_BYTES).await?;
    let request: twin_query::WorkingMemoryRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    Ok(Json(state.store.working_memory(&request).await?))
}

fn lens(
    manifest: &PackManifest,
    selection: &twin_domain_sdk::CandidateLensSelection,
) -> LensSelection {
    LensSelection {
        pack_id: manifest.pack_id.clone(),
        pack_version: manifest.pack_version.to_string(),
        lens_id: selection.lens_id.clone(),
        lens_version: selection.lens_version.clone(),
    }
}

fn run(manifest: PackManifest, request: CandidateLensRunRequest) -> LensProjectionRunInput {
    let lens = lens(&manifest, &request.lens);
    LensProjectionRunInput {
        run_id: None,
        manifest,
        space: request.space,
        profile: request.profile,
        lens,
        generator_version: request.generator_version,
        canonical_boundary_seq: request.canonical_boundary_seq,
    }
}

fn endpoint(
    value: &CandidateClaimEndpoint,
    referent_ids: &[[u8; 32]],
) -> Result<ClaimEndpoint, ApiError> {
    Ok(match value {
        CandidateClaimEndpoint::Entity { entity_id } => ClaimEndpoint::Entity {
            entity_id: *entity_id,
        },
        CandidateClaimEndpoint::Referent { referent_index } => ClaimEndpoint::Referent {
            referent_id: referent_ids
                .get(*referent_index)
                .ok_or_else(|| {
                    ApiError::Validation("Claim referent_index is outside this request".into())
                })?
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        },
        CandidateClaimEndpoint::Concept {
            namespace,
            id,
            version,
        } => ClaimEndpoint::Concept {
            namespace: namespace.clone(),
            id: id.clone(),
            version: version.clone(),
        },
        CandidateClaimEndpoint::Literal { value } => ClaimEndpoint::Literal {
            value: value.clone(),
        },
    })
}

/// `POST /v1/candidate-projections/claims` — write only disposable candidate
/// interpretation rows through the restricted projection sink.
pub async fn candidate_claims(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateProjectionReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BATCH_BODY_BYTES).await?;
    let wire: CandidateClaimsRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    let request = wire.request;
    let selected_lens = lens(&wire.manifest, &request.lens);
    let slices: Vec<EvidenceSliceInput> = request
        .evidence_slices
        .iter()
        .map(|s| EvidenceSliceInput {
            source_set_seq: s.source_set_seq,
            source_facet: s.source_facet.clone(),
            segmentation_version: s.segmentation_version.clone(),
            segment_metadata: s.segment_metadata.clone(),
            byte_start: s.byte_start,
            byte_end: s.byte_end,
        })
        .collect();
    let slice_ids: Vec<[u8; 32]> = slices
        .iter()
        .map(|s| evidence_slice_id(request.space, &request.profile, request.entity, s))
        .collect();
    let referents: Vec<ReferentInput> = request
        .referents
        .iter()
        .map(|r| {
            let slice_id = *slice_ids.get(r.slice_index).ok_or_else(|| {
                ApiError::Validation("Referent slice_index is outside this request".into())
            })?;
            Ok(ReferentInput {
                slice_id,
                normalized_mention: r.normalized_mention.clone(),
                candidate_entity_id: r.candidate_entity_id,
            })
        })
        .collect::<Result<_, ApiError>>()?;
    let referent_ids: Vec<[u8; 32]> = referents
        .iter()
        .map(|r| {
            referent_id(
                request.space,
                &request.profile,
                r.slice_id,
                &r.normalized_mention,
            )
        })
        .collect();
    let claims: Vec<ClaimInput> = request
        .claims
        .iter()
        .map(|c| {
            let evidence_slice_ids = c
                .evidence_slice_indices
                .iter()
                .map(|i| {
                    slice_ids.get(*i).copied().ok_or_else(|| {
                        ApiError::Validation(
                            "Claim evidence_slice_index is outside this request".into(),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ClaimInput {
                subject: endpoint(&c.subject, &referent_ids)?,
                predicate: c.predicate.clone(),
                object: endpoint(&c.object, &referent_ids)?,
                state: c.state.clone(),
                confidence: c.confidence,
                valid_time_start: c
                    .valid_time_start
                    .as_deref()
                    .map(|value| {
                        time::OffsetDateTime::parse(
                            value,
                            &time::format_description::well_known::Rfc3339,
                        )
                    })
                    .transpose()
                    .map_err(|_| {
                        ApiError::Validation("Claim valid_time_start must be RFC3339".into())
                    })?,
                valid_time_end: c
                    .valid_time_end
                    .as_deref()
                    .map(|value| {
                        time::OffsetDateTime::parse(
                            value,
                            &time::format_description::well_known::Rfc3339,
                        )
                    })
                    .transpose()
                    .map_err(|_| {
                        ApiError::Validation("Claim valid_time_end must be RFC3339".into())
                    })?,
                derivation_kind: c.derivation_kind.clone(),
                derivation_depth: c.derivation_depth,
                derivation_metadata: c.derivation_metadata.clone(),
                evidence_slice_ids,
            })
        })
        .collect::<Result<_, ApiError>>()?;
    let receipt = state
        .store
        .claim_projection_store()
        .project_claim_batch(&ClaimProjectionBatch {
            manifest: wire.manifest,
            space: request.space,
            profile: request.profile,
            entity: request.entity,
            lens: selected_lens,
            execution_kind: request.execution_kind,
            generator_version: request.generator_version,
            projected_ledger_seq: request.projected_ledger_seq,
            slices,
            referents,
            claims,
        })
        .await?;
    Ok(Json(CandidateProjectionReceipt {
        projected_ledger_seq: receipt.projected_ledger_seq,
        claims: receipt.claim_ids.len(),
        evidence_slices: receipt.slice_ids.len(),
        referents: receipt.referent_ids.len(),
    }))
}

pub async fn candidate_lens_run(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateLensRunReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BODY_BYTES).await?;
    let wire: CandidateLensRunApiRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    let receipt = state
        .store
        .lens_projection_store()
        .create_or_replay_lens_run(&run(wire.manifest, wire.request))
        .await?;
    Ok(Json(CandidateLensRunReceipt {
        canonical_boundary_seq: receipt.canonical_boundary_seq,
        eligible_source_count: receipt.eligible_source_count,
        covered_source_count: receipt.covered_source_count,
        complete: receipt.complete,
    }))
}

pub async fn candidate_lens_coverage(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateLensRunReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BODY_BYTES).await?;
    let wire: CandidateLensCoverageApiRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    let receipt = state
        .store
        .lens_projection_store()
        .record_lens_run_coverage(
            &run(wire.manifest, wire.request.run),
            &wire.request.source_set_seqs,
        )
        .await?;
    Ok(Json(CandidateLensRunReceipt {
        canonical_boundary_seq: receipt.canonical_boundary_seq,
        eligible_source_count: receipt.eligible_source_count,
        covered_source_count: receipt.covered_source_count,
        complete: receipt.complete,
    }))
}

pub async fn candidate_lens_finalize(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateLensRunReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BODY_BYTES).await?;
    let wire: CandidateLensRunApiRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    let receipt = state
        .store
        .lens_projection_store()
        .finalize_lens_run(&run(wire.manifest, wire.request))
        .await?;
    Ok(Json(CandidateLensRunReceipt {
        canonical_boundary_seq: receipt.canonical_boundary_seq,
        eligible_source_count: receipt.eligible_source_count,
        covered_source_count: receipt.covered_source_count,
        complete: receipt.complete,
    }))
}

/// `POST /v1/candidate-projections/semantic` — write disposable semantic
/// memory units plus their precomputed normalized embeddings through the
/// restricted projection sink, then finalize the projection watermark so the
/// semantic lane can observe the freshly stored vectors.
pub async fn candidate_semantic(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateSemanticReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BATCH_BODY_BYTES).await?;
    let wire: CandidateSemanticRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    // Semantic projections are pinned by projector_version and
    // memory_unit_policy, not a Lens declaration, but we still verify the
    // manifest so a pack with the wrong protocol/kernel cannot write vectors.
    let report = twin_domain_sdk::check_manifest_compatibility(&wire.manifest);
    if !report.compatible {
        return Err(ApiError::Validation(format!(
            "incompatible semantic projection manifest: {report:?}"
        )));
    }
    if !wire
        .manifest
        .profiles
        .iter()
        .any(|profile| profile == wire.request.profile.as_str())
    {
        return Err(ApiError::Validation(format!(
            "semantic projection profile {} is not declared by the manifest",
            wire.request.profile
        )));
    }
    if !wire
        .manifest
        .state_facets
        .iter()
        .any(|facet| facet == &wire.request.source_facet)
    {
        return Err(ApiError::Validation(format!(
            "semantic projection source facet {} is not declared by the manifest",
            wire.request.source_facet
        )));
    }
    let request = wire.request;
    let units = request
        .units
        .into_iter()
        .map(|u| SemanticMemoryUnitInput {
            unit_kind: u.unit_kind,
            unit_ordinal: u.unit_ordinal,
            body: u.body,
            embedding: u.embedding,
        })
        .collect::<Vec<_>>();
    let store = state.store.semantic_projection_store();
    let batch = SemanticProjectionBatch {
        pack_id: wire.manifest.pack_id,
        pack_version: wire.manifest.pack_version.to_string(),
        space: request.space,
        profile: request.profile,
        entity: request.entity,
        source_facet: request.source_facet,
        source_set_seq: request.source_set_seq,
        projected_ledger_seq: request.projected_ledger_seq,
        projector_version: request.projector_version,
        memory_unit_policy: request.memory_unit_policy,
        model_provider: request.model_provider,
        model_name: request.model_name,
        model_revision: request.model_revision,
        units,
    };
    let unit_count = batch.units.len();
    let receipt = store.project_semantic_batch(&batch).await?;
    store.finalize_semantic_watermark(&batch).await?;
    Ok(Json(CandidateSemanticReceipt {
        projected_ledger_seq: receipt.projected_ledger_seq,
        units: unit_count,
        dimension: receipt.dimension,
    }))
}

fn parse_optional_rfc3339(
    value: Option<String>,
    field: &str,
) -> Result<Option<OffsetDateTime>, ApiError> {
    value
        .map(|v| {
            OffsetDateTime::parse(&v, &time::format_description::well_known::Rfc3339)
                .map_err(|_| ApiError::Validation(format!("{field} must be RFC3339 when present")))
        })
        .transpose()
}

/// `POST /v1/candidate-projections/typed-facts` — extract and store structured
/// typed facts from a transcript facet, then finalize the projection watermark
/// so the fact query lane can observe them.
pub async fn candidate_typed_facts(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateTypedFactReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BATCH_BODY_BYTES).await?;
    let wire: CandidateTypedFactRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    let report = twin_domain_sdk::check_manifest_compatibility(&wire.manifest);
    if !report.compatible {
        return Err(ApiError::Validation(format!(
            "incompatible typed-fact projection manifest: {report:?}"
        )));
    }
    if wire.manifest.fact_inference_policy.as_ref() != Some(&wire.request.fact_inference_policy) {
        return Err(ApiError::Validation(
            "typed-fact request inference policy must exactly match the manifest policy".into(),
        ));
    }
    let request = wire.request;
    let facts = request
        .facts
        .into_iter()
        .map(|f| {
            let event_time_start = parse_optional_rfc3339(f.event_time_start, "event_time_start")?;
            let event_time_end = parse_optional_rfc3339(f.event_time_end, "event_time_end")?;
            Ok::<FactInput, ApiError>(FactInput {
                subject: f.subject,
                predicate: f.predicate,
                object: f.object,
                role: f.role,
                state: f.state,
                event_time_start,
                event_time_end,
                turn_ordinal: f.turn_ordinal,
                turn_role: f.turn_role,
                byte_start: f.byte_start,
                byte_end: f.byte_end,
                confidence: f.confidence,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let store = state.store.typed_fact_projection_store();
    let batch = FactProjectionBatch {
        manifest: wire.manifest,
        space: request.space,
        profile: request.profile,
        entity: request.entity,
        source_facet: request.source_facet,
        source_set_seq: request.source_set_seq,
        projected_ledger_seq: request.projected_ledger_seq,
        projector_version: request.projector_version,
        extraction_version: request.extraction_version,
        normalization_version: request.normalization_version,
        facts,
    };
    let fact_count = batch.facts.len();
    let receipt = store.project_fact_batch(&batch).await?;
    let derived = receipt.derived_count;
    // Note: finalize is NOT called here. The typed-fact compatibility Lens
    // requires every eligible source to be projected before finalization can
    // succeed. Callers must project all sources (zero-fact ones included),
    // then POST to the finalize endpoint once. The finalize endpoint replays
    // the same batch and checks that the full source output set is covered.
    Ok(Json(CandidateTypedFactReceipt {
        projected_ledger_seq: receipt.projected_ledger_seq,
        facts: fact_count,
        derived,
    }))
}

/// `POST /v1/candidate-projections/typed-facts/finalize` — freeze the typed-fact
/// run after every eligible source has been projected.
///
/// The request body is the same as a project request. The caller must have
/// already projected every eligible source for the run to become complete.
/// The facts field is replayed by the storage layer to verify the exact output
/// set, so the caller must send the same facts as the original project call.
pub async fn candidate_typed_facts_finalize(
    State(state): State<AppState>,
    req: Request<Body>,
) -> Result<Json<CandidateTypedFactReceipt>, ApiError> {
    let bytes = read_json_body(req, MAX_BATCH_BODY_BYTES).await?;
    let wire: CandidateTypedFactRequest = serde_json::from_slice(&bytes)
        .map_err(|e| ApiError::Validation(format!("invalid request body: {e}")))?;
    let report = twin_domain_sdk::check_manifest_compatibility(&wire.manifest);
    if !report.compatible {
        return Err(ApiError::Validation(format!(
            "incompatible typed-fact projection manifest: {report:?}"
        )));
    }
    if wire.manifest.fact_inference_policy.as_ref() != Some(&wire.request.fact_inference_policy) {
        return Err(ApiError::Validation(
            "typed-fact request inference policy must exactly match the manifest policy".into(),
        ));
    }
    let request = wire.request;
    let facts = request
        .facts
        .into_iter()
        .map(|f| {
            let event_time_start = parse_optional_rfc3339(f.event_time_start, "event_time_start")?;
            let event_time_end = parse_optional_rfc3339(f.event_time_end, "event_time_end")?;
            Ok::<FactInput, ApiError>(FactInput {
                subject: f.subject,
                predicate: f.predicate,
                object: f.object,
                role: f.role,
                state: f.state,
                event_time_start,
                event_time_end,
                turn_ordinal: f.turn_ordinal,
                turn_role: f.turn_role,
                byte_start: f.byte_start,
                byte_end: f.byte_end,
                confidence: f.confidence,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let store = state.store.typed_fact_projection_store();
    let batch = FactProjectionBatch {
        manifest: wire.manifest,
        space: request.space,
        profile: request.profile,
        entity: request.entity,
        source_facet: request.source_facet,
        source_set_seq: request.source_set_seq,
        projected_ledger_seq: request.projected_ledger_seq,
        projector_version: request.projector_version,
        extraction_version: request.extraction_version,
        normalization_version: request.normalization_version,
        facts,
    };
    store.finalize_fact_watermark(&batch).await?;
    Ok(Json(CandidateTypedFactReceipt {
        projected_ledger_seq: batch.projected_ledger_seq,
        facts: batch.facts.len(),
        derived: 0,
    }))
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
