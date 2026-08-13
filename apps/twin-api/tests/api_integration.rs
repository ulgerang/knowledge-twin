//! Real PostgreSQL HTTP integration test.
//!
//! Proves readiness, event idempotency, and Fast/AsOf query through the
//! HTTP router against a live PostgreSQL 17 instance (via testcontainers or
//! `TEST_DATABASE_URL`).

use std::str::FromStr;

use axum::body::{self, Body};
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use time::OffsetDateTime;
use tower::ServiceExt;
use twin_api::build_router;
use twin_core::*;
use twin_domain_sdk::{
    CandidateClaim, CandidateClaimEndpoint, CandidateClaimProjectionRequest,
    CandidateEvidenceSlice, CandidateLensCoverageRequest, CandidateLensRunRequest,
    CandidateLensSelection, LensDeclaration, LensExecutionKind, PROTOCOL_VERSION,
    PackEventSubmission, PackManifest, PackReference,
};
use twin_query::{
    ClaimSelector, ExplanationLevel, HardFilters, HybridQueryRequest, LaneKind, LensSelection,
    QueryBoundary, QueryBudget, QueryConsistency, QueryTerms, WorkingMemoryRequest,
};
use twin_storage_postgres::{PostgresStore, migrate};

// ---------------------------------------------------------------------------
// Test-database harness (mirrors twin-storage-postgres test pattern)
// ---------------------------------------------------------------------------

struct TestDb {
    pool: PgPool,
    admin_pool: Option<PgPool>,
    schema: Option<String>,
    _container: Option<testcontainers::ContainerAsync<testcontainers::GenericImage>>,
}

impl TestDb {
    async fn cleanup(self) {
        let Self {
            pool,
            admin_pool,
            schema,
            _container,
        } = self;
        pool.close().await;
        if let (Some(admin), Some(schema)) = (admin_pool, schema) {
            let _ = sqlx::query(&format!("DROP SCHEMA \"{schema}\" CASCADE"))
                .execute(&admin)
                .await;
            admin.close().await;
        }
        drop(_container);
    }
}

async fn setup() -> TestDb {
    if let Ok(url) = std::env::var("TEST_DATABASE_URL") {
        let base = PgConnectOptions::from_str(&url).expect("parse TEST_DATABASE_URL");
        let admin = PgPoolOptions::new()
            .connect_with(base.clone())
            .await
            .expect("admin connect");
        let schema = format!("twin_api_test_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA \"{schema}\""))
            .execute(&admin)
            .await
            .expect("create schema");
        let opts = base.options([("search_path", schema.as_str())]);
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await
            .expect("connect");
        migrate(&pool).await.expect("migrate");
        TestDb {
            pool,
            admin_pool: Some(admin),
            schema: Some(schema),
            _container: None,
        }
    } else {
        use testcontainers::core::{IntoContainerPort, WaitFor};
        use testcontainers::runners::AsyncRunner;
        use testcontainers::{GenericImage, ImageExt};

        let image = GenericImage::new("postgres", "17-alpine")
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_PASSWORD", "postgres");
        let container = image.start().await.expect("start container");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("get port");
        let url = format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(&url)
            .await
            .expect("connect");
        migrate(&pool).await.expect("migrate");
        TestDb {
            pool,
            admin_pool: None,
            schema: None,
            _container: Some(container),
        }
    }
}

// ---------------------------------------------------------------------------
// Router + request helpers
// ---------------------------------------------------------------------------

fn make_app(pool: &PgPool) -> axum::Router {
    let store = PostgresStore::new(pool.clone());
    build_router(store, pool.clone())
}

async fn send_get(pool: &PgPool, uri: &str) -> (StatusCode, serde_json::Value) {
    let resp = make_app(pool)
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    read_response(resp).await
}

async fn send_post(
    pool: &PgPool,
    uri: &str,
    body_bytes: Vec<u8>,
) -> (StatusCode, serde_json::Value) {
    let resp = send_post_response(pool, uri, body_bytes).await;
    read_response(resp).await
}

async fn send_post_response(pool: &PgPool, uri: &str, body_bytes: Vec<u8>) -> Response {
    make_app(pool)
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body_bytes))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn read_response(resp: Response) -> (StatusCode, serde_json::Value) {
    let status = resp.status();
    let bytes = body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("read response body");
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

// ---------------------------------------------------------------------------
// Event / query builders
// ---------------------------------------------------------------------------

fn nb(s: &str) -> NonBlank {
    NonBlank::new(s).expect("valid nonblank")
}

fn test_manifest(profile: &str) -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "test.harness".into(),
        pack_version: "0.1.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec![profile.into()],
        namespace_prefixes: vec!["test:".into()],
        entity_types: vec!["test:component".into()],
        event_types: vec!["test:observed".into()],
        relation_types: vec!["test:depends_on".into()],
        state_facets: vec!["test:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![LensDeclaration {
            lens_id: "test:working-memory".into(),
            lens_version: "test:v1".into(),
            input_contract_version: "test:wm-input-v1".into(),
            output_contract_version: "test:wm-output-v1".into(),
            execution_kind: LensExecutionKind::Deterministic,
            source_facets: vec!["test:status".into()],
            output_predicates: vec!["test:interprets".into()],
            max_claims_per_slice: 1,
            max_claims_per_batch: 1,
        }],
        authority_policy: "test.harness/auth".into(),
        query_policy: "test.harness/query".into(),
        migrations: vec![],
    }
}

fn make_envelope(
    event: KernelEvent,
    space: SpaceId,
    scope: Option<ScopeId>,
    entity: Option<EntityId>,
    profile: &str,
    idem: &str,
) -> EventEnvelope {
    EventEnvelope {
        event_id: EventId::new(),
        producer_id: ProducerId::new("test-producer").expect("valid"),
        idempotency_key: IdempotencyKey::new(idem).expect("valid"),
        space,
        scope,
        entity,
        profile: ProfileNamespace::new(profile).expect("valid"),
        occurred_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("valid"),
        source: SourceIdentity::new("test-src").expect("valid"),
        source_revision: SourceRevision::new("rev-1").expect("valid"),
        provenance: Provenance::new(nb("agent"), nb("deterministic"), Some(0.95)).expect("valid"),
        event,
    }
}

fn to_pack(env: EventEnvelope, manifest: &PackManifest) -> PackEventSubmission {
    PackEventSubmission {
        protocol_version: PROTOCOL_VERSION,
        pack_ref: PackReference {
            pack_id: manifest.pack_id.clone(),
            pack_version: manifest.pack_version.clone(),
        },
        envelope: env,
    }
}

fn event_body(manifest: &PackManifest, env: EventEnvelope) -> Vec<u8> {
    let submission = to_pack(env, manifest);
    let json = serde_json::json!({
        "manifest": serde_json::to_value(manifest).unwrap(),
        "submission": serde_json::to_value(&submission).unwrap(),
    });
    serde_json::to_vec(&json).unwrap()
}

fn event_batch_body(manifest: &PackManifest, envelopes: Vec<EventEnvelope>) -> Vec<u8> {
    let submissions: Vec<_> = envelopes
        .into_iter()
        .map(|envelope| to_pack(envelope, manifest))
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "manifest": manifest,
        "submissions": submissions,
    }))
    .unwrap()
}

fn make_query(
    space: SpaceId,
    profile: &str,
    scope: ScopeId,
    entity: EntityId,
    consistency: QueryConsistency,
) -> HybridQueryRequest {
    HybridQueryRequest {
        filters: HardFilters {
            target_space: space,
            target_profiles: vec![ProfileNamespace::new(profile).unwrap()],
            permitted_scope_roots: vec![scope],
            recursive_scopes: true,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        terms: QueryTerms {
            entity_ids: vec![entity],
            facet_constraints: vec![],
            fts_text: None,
            graph_starts: vec![],
            semantic: None,
            fact: None,
        },
        enabled_lanes: vec![LaneKind::Exact],
        consistency,
        explanation: ExplanationLevel::Minimal,
        budget: QueryBudget::default(),
    }
}

// ---------------------------------------------------------------------------
// Test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn http_api_end_to_end() {
    let db = setup().await;
    let pool = &db.pool;
    let profile = "default";
    let manifest = test_manifest(profile);
    let space = SpaceId::new();
    let scope = ScopeId::new();
    let entity = EntityId::new();

    // ---- 1. Liveness ----
    let (status, json) = send_get(pool, "/livez").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "ok");

    // ---- 2. Readiness ----
    let (status, json) = send_get(pool, "/readyz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "ready");

    // ---- 3. Event idempotency ----
    let env = make_envelope(
        KernelEvent::SpaceRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
        },
        space,
        None,
        None,
        profile,
        "idem-space-1",
    );
    let body = event_body(&manifest, env);

    let (s1, j1) = send_post(pool, "/v1/events", body.clone()).await;
    assert_eq!(s1, StatusCode::OK);
    assert_eq!(j1["duplicate"], false);
    assert!(j1["event_id"].is_string());
    assert!(j1["ledger_sequence"].is_i64());
    assert!(j1["recorded_at"].is_string());

    // Resubmit identical body → duplicate
    let (s2, j2) = send_post(pool, "/v1/events", body).await;
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(j2["duplicate"], true);
    assert_eq!(j1["event_id"], j2["event_id"]);
    assert_eq!(j1["ledger_sequence"], j2["ledger_sequence"]);

    // recorded_at must be RFC 3339
    let recorded = j1["recorded_at"].as_str().unwrap();
    assert!(
        recorded.ends_with('Z') || recorded.contains('+'),
        "recorded_at should be RFC 3339: {recorded}"
    );

    // ---- 4. Scope + Entity events ----
    let env_scope = make_envelope(
        KernelEvent::ScopeCreated {
            payload_version: KERNEL_PAYLOAD_VERSION,
            parent: None,
            label: nb("root"),
        },
        space,
        Some(scope),
        None,
        profile,
        "idem-scope-1",
    );
    let (status, _) = send_post(pool, "/v1/events", event_body(&manifest, env_scope)).await;
    assert_eq!(status, StatusCode::OK);

    let env_entity = make_envelope(
        KernelEvent::EntityRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
            scope,
            label: nb("widget"),
        },
        space,
        Some(scope),
        Some(entity),
        profile,
        "idem-entity-1",
    );
    let (status, j_entity) = send_post(pool, "/v1/events", event_body(&manifest, env_entity)).await;
    assert_eq!(status, StatusCode::OK);
    let entity_ledger = j_entity["ledger_sequence"].as_i64().unwrap();

    let env_status = make_envelope(
        KernelEvent::EntityStateFacetSet {
            payload_version: KERNEL_PAYLOAD_VERSION,
            entity,
            facet: nb("test:status"),
            value: serde_json::json!("ready"),
        },
        space,
        Some(scope),
        Some(entity),
        profile,
        "idem-status-1",
    );
    let (status, j_status) = send_post(pool, "/v1/events", event_body(&manifest, env_status)).await;
    assert_eq!(status, StatusCode::OK);
    let status_ledger = j_status["ledger_sequence"].as_i64().unwrap();

    // ---- 5. Empty bounded Working Memory is read-only and visibly incomplete ----
    let canonical_before: (i64, i64, i64) = (
        sqlx::query_scalar("SELECT COUNT(*) FROM events")
            .fetch_one(pool)
            .await
            .unwrap(),
        sqlx::query_scalar("SELECT COUNT(*) FROM assertion_lifecycle_history")
            .fetch_one(pool)
            .await
            .unwrap(),
        sqlx::query_scalar("SELECT COUNT(*) FROM relation_lifecycle_history")
            .fetch_one(pool)
            .await
            .unwrap(),
    );
    let working_memory = WorkingMemoryRequest {
        task_key: "http-working-memory".into(),
        filters: HardFilters {
            target_space: space,
            target_profiles: vec![ProfileNamespace::new(profile).unwrap()],
            permitted_scope_roots: vec![scope],
            recursive_scopes: false,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        consistency: QueryConsistency::Fast,
        lenses: vec![LensSelection {
            pack_id: manifest.pack_id.clone(),
            pack_version: manifest.pack_version.to_string(),
            lens_id: "test:working-memory".into(),
            lens_version: "test:v1".into(),
        }],
        selector: ClaimSelector {
            predicates: None,
            endpoint: None,
            max_claims: 1,
        },
        budget: QueryBudget::default(),
    };
    let (status, json) = send_post(
        pool,
        "/v1/working-memory",
        serde_json::to_vec(&working_memory).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["task_key"], "http-working-memory");
    assert_eq!(json["claims"], serde_json::json!([]));
    assert_eq!(json["completeness"], "incomplete");
    assert_eq!(json["lens_completeness"][0]["complete"], false);
    assert_eq!(json["lens_completeness"][0]["is_stale"], true);
    let canonical_after: (i64, i64, i64) = (
        sqlx::query_scalar("SELECT COUNT(*) FROM events")
            .fetch_one(pool)
            .await
            .unwrap(),
        sqlx::query_scalar("SELECT COUNT(*) FROM assertion_lifecycle_history")
            .fetch_one(pool)
            .await
            .unwrap(),
        sqlx::query_scalar("SELECT COUNT(*) FROM relation_lifecycle_history")
            .fetch_one(pool)
            .await
            .unwrap(),
    );
    assert_eq!(canonical_after, canonical_before);

    let mut canonical_only = working_memory.clone();
    canonical_only.filters.canonical_assertions_only = true;
    let (status, json) = send_post(
        pool,
        "/v1/working-memory",
        serde_json::to_vec(&canonical_only).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert_eq!(json["error"]["code"], "validation_error");

    // ---- 6. Candidate-projection ingress is structural and non-canonical ----
    let projection_before: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM evidence_slices),(SELECT COUNT(*) FROM referents),(SELECT COUNT(*) FROM claims),(SELECT COUNT(*) FROM claim_evidence_links)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let invalid_projection = CandidateClaimProjectionRequest {
        space,
        profile: ProfileNamespace::new(profile).unwrap(),
        entity,
        lens: CandidateLensSelection {
            lens_id: "test:working-memory".into(),
            lens_version: "test:v1".into(),
        },
        execution_kind: LensExecutionKind::Deterministic,
        generator_version: "http-candidate-v1".into(),
        projected_ledger_seq: status_ledger,
        evidence_slices: vec![CandidateEvidenceSlice {
            source_set_seq: status_ledger,
            source_facet: "test:status".into(),
            segmentation_version: "test:segment-v1".into(),
            segment_metadata: serde_json::json!({"ordinal": 0}),
            byte_start: 0,
            byte_end: "ready".len() as u32,
        }],
        referents: vec![],
        claims: vec![CandidateClaim {
            subject: CandidateClaimEndpoint::Entity { entity_id: entity },
            predicate: "test:interprets".into(),
            object: CandidateClaimEndpoint::Referent { referent_index: 0 },
            state: "affirmed".into(),
            confidence: 0.9,
            valid_time_start: None,
            valid_time_end: None,
            derivation_kind: "extracted".into(),
            derivation_depth: 0,
            derivation_metadata: serde_json::json!({"source": "http-test"}),
            evidence_slice_indices: vec![0],
        }],
    };
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/claims",
        serde_json::to_vec(&serde_json::json!({
            "manifest": &manifest,
            "request": &invalid_projection,
        }))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert_eq!(json["error"]["code"], "validation_error");
    let projection_after_rejection: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM evidence_slices),(SELECT COUNT(*) FROM referents),(SELECT COUNT(*) FROM claims),(SELECT COUNT(*) FROM claim_evidence_links)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(projection_after_rejection, projection_before);
    assert_eq!(
        canonical_before,
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM events),(SELECT COUNT(*) FROM assertion_lifecycle_history),(SELECT COUNT(*) FROM relation_lifecycle_history)")
            .fetch_one(pool)
            .await
            .unwrap(),
        "invalid structural indices must not write canonical history"
    );

    let mut valid_projection = invalid_projection;
    valid_projection.claims[0].object = CandidateClaimEndpoint::Literal {
        value: serde_json::json!("ready"),
    };
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/claims",
        serde_json::to_vec(&serde_json::json!({
            "manifest": &manifest,
            "request": &valid_projection,
        }))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["claims"], 1);
    assert_eq!(json["evidence_slices"], 1);
    assert_eq!(json["referents"], 0);

    let lens_run = CandidateLensRunRequest {
        space,
        profile: ProfileNamespace::new(profile).unwrap(),
        lens: CandidateLensSelection {
            lens_id: "test:working-memory".into(),
            lens_version: "test:v1".into(),
        },
        generator_version: "http-candidate-v1".into(),
        canonical_boundary_seq: status_ledger,
    };
    let run_body = serde_json::to_vec(&serde_json::json!({
        "manifest": &manifest,
        "request": &lens_run,
    }))
    .unwrap();
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/lens-runs",
        run_body.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["eligible_source_count"], 1);
    assert_eq!(json["covered_source_count"], 0);
    assert_eq!(json["complete"], false);

    let coverage = CandidateLensCoverageRequest {
        run: lens_run,
        source_set_seqs: vec![status_ledger],
    };
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/lens-runs/coverage",
        serde_json::to_vec(&serde_json::json!({
            "manifest": &manifest,
            "request": &coverage,
        }))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["covered_source_count"], 1);
    assert_eq!(json["complete"], false);

    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/lens-runs/finalize",
        run_body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["complete"], true);

    let (status, json) = send_post(
        pool,
        "/v1/working-memory",
        serde_json::to_vec(&working_memory).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["completeness"], "complete");
    assert_eq!(json["claims"].as_array().unwrap().len(), 1);
    assert_eq!(
        json["claims"][0]["evidence_authority"],
        "candidate_projection"
    );
    assert_eq!(
        canonical_before,
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM events),(SELECT COUNT(*) FROM assertion_lifecycle_history),(SELECT COUNT(*) FROM relation_lifecycle_history)")
            .fetch_one(pool)
            .await
            .unwrap(),
        "candidate projection and Working Memory must not write canonical history"
    );

    // ---- 7. Fast query (Exact lane) → entity found ----
    let q = make_query(space, profile, scope, entity, QueryConsistency::Fast);
    let response = send_post_response(pool, "/v1/query", serde_json::to_vec(&q).unwrap()).await;
    let server_timing = response
        .headers()
        .get("server-timing")
        .and_then(|value| value.to_str().ok())
        .expect("successful query must expose Server-Timing")
        .to_owned();
    assert!(server_timing.starts_with("kt_query;dur="));
    let duration: f64 = server_timing
        .trim_start_matches("kt_query;dur=")
        .parse()
        .expect("duration must be numeric");
    assert!(duration >= 0.0);
    assert!(!server_timing.contains("postgres"));
    let (status, json) = read_response(response).await;
    assert_eq!(status, StatusCode::OK);
    let results = json["results"].as_array().expect("results array");
    assert!(!results.is_empty(), "Fast query should find entity");
    assert_eq!(json["consistency"]["outcome"], "fast");

    // ---- 6. AsOf before entity → empty ----
    let q_asof_before = make_query(
        space,
        profile,
        scope,
        entity,
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence {
                ledger: entity_ledger - 1,
            },
        },
    );
    let (status, json) = send_post(
        pool,
        "/v1/query",
        serde_json::to_vec(&q_asof_before).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let results = json["results"].as_array().expect("results array");
    assert!(
        results.is_empty(),
        "AsOf before entity registration should be empty"
    );
    assert_eq!(json["consistency"]["outcome"], "as_of_resolved");

    // ---- 7. AsOf at entity → found ----
    let q_asof_at = make_query(
        space,
        profile,
        scope,
        entity,
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence {
                ledger: entity_ledger,
            },
        },
    );
    let (status, json) =
        send_post(pool, "/v1/query", serde_json::to_vec(&q_asof_at).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    let results = json["results"].as_array().expect("results array");
    assert!(
        !results.is_empty(),
        "AsOf at entity registration should find it"
    );

    // ---- 8. Fresh mode with sources but no reconciler → fresh_unavailable ----
    let q_fresh = make_query(
        space,
        profile,
        scope,
        entity,
        QueryConsistency::Fresh {
            sources: vec!["some-source".into()],
        },
    );
    let (status, json) = send_post(pool, "/v1/query", serde_json::to_vec(&q_fresh).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["consistency"]["outcome"], "fresh_unavailable",
        "Fresh mode without reconciler must report unavailable"
    );

    // ---- 9. Invalid JSON → 400 ----
    let (status, json) = send_post(pool, "/v1/events", b"{not valid json".to_vec()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["error"]["code"], "validation_error");

    // ---- 10. Oversized body → 413 ----
    let large = vec![b'x'; 1_048_577]; // 1 byte over 1 MiB
    let (status, json) = send_post(pool, "/v1/events", large).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json["error"]["code"], "payload_too_large");

    db.cleanup().await;
}

#[tokio::test]
async fn event_batch_is_bounded_atomic_and_idempotent() {
    let db = setup().await;
    let pool = &db.pool;
    let profile = "default";
    let manifest = test_manifest(profile);

    // The second event is protocol-valid but cannot be applied because its
    // scope does not exist. The preceding registration must roll back too.
    let failed_space = SpaceId::new();
    let missing_scope = ScopeId::new();
    let failing_body = event_batch_body(
        &manifest,
        vec![
            make_envelope(
                KernelEvent::SpaceRegistered {
                    payload_version: KERNEL_PAYLOAD_VERSION,
                },
                failed_space,
                None,
                None,
                profile,
                "batch-failed-space",
            ),
            make_envelope(
                KernelEvent::EntityRegistered {
                    payload_version: KERNEL_PAYLOAD_VERSION,
                    scope: missing_scope,
                    label: nb("cannot-commit"),
                },
                failed_space,
                Some(missing_scope),
                Some(EntityId::new()),
                profile,
                "batch-failed-entity",
            ),
        ],
    );
    let (status, json) = send_post(pool, "/v1/events/batch", failing_body).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let failed_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE space_id = $1")
        .bind(failed_space.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(failed_count, 0, "the whole failed batch must roll back");

    // A valid ordered batch commits, and an exact retry returns stable
    // duplicate receipts without adding canonical events.
    let space = SpaceId::new();
    let scope = ScopeId::new();
    let valid_body = event_batch_body(
        &manifest,
        vec![
            make_envelope(
                KernelEvent::SpaceRegistered {
                    payload_version: KERNEL_PAYLOAD_VERSION,
                },
                space,
                None,
                None,
                profile,
                "batch-space",
            ),
            make_envelope(
                KernelEvent::ScopeCreated {
                    payload_version: KERNEL_PAYLOAD_VERSION,
                    parent: None,
                    label: nb("batch-root"),
                },
                space,
                Some(scope),
                None,
                profile,
                "batch-scope",
            ),
        ],
    );
    let (status, first) = send_post(pool, "/v1/events/batch", valid_body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["receipts"].as_array().unwrap().len(), 2);
    assert_eq!(first["receipts"][0]["duplicate"], false);
    assert_eq!(first["receipts"][1]["duplicate"], false);

    let (status, second) = send_post(pool, "/v1/events/batch", valid_body).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["receipts"][0]["duplicate"], true);
    assert_eq!(second["receipts"][1]["duplicate"], true);
    assert_eq!(
        first["receipts"][0]["event_id"],
        second["receipts"][0]["event_id"]
    );
    assert_eq!(
        first["receipts"][1]["ledger_sequence"],
        second["receipts"][1]["ledger_sequence"]
    );
    let committed_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE space_id = $1")
            .bind(space.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(committed_count, 2);

    let empty_body = serde_json::to_vec(&serde_json::json!({
        "manifest": manifest,
        "submissions": [],
    }))
    .unwrap();
    let (status, _) = send_post(pool, "/v1/events/batch", empty_body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let sample = to_pack(
        make_envelope(
            KernelEvent::SpaceRegistered {
                payload_version: KERNEL_PAYLOAD_VERSION,
            },
            SpaceId::new(),
            None,
            None,
            profile,
            "over-count-limit",
        ),
        &manifest,
    );
    let over_count_body = serde_json::to_vec(&serde_json::json!({
        "manifest": manifest,
        "submissions": vec![sample; 257],
    }))
    .unwrap();
    let (status, _) = send_post(pool, "/v1/events/batch", over_count_body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let over_body_limit = vec![b'x'; 16 * 1_048_576 + 1];
    let (status, json) = send_post(pool, "/v1/events/batch", over_body_limit).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{json}");

    db.cleanup().await;
}

#[tokio::test]
async fn readyz_returns_503_when_db_unreachable() {
    // Create a lazy pool pointing at a port nobody is listening on.
    let bad_url = "postgres://user:pass@127.0.0.1:1/nonexistent";
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_millis(500))
        .connect_lazy(bad_url)
        .expect("lazy pool should parse URL without connecting");

    let (status, json) = send_get(&pool, "/readyz").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["error"]["code"], "service_unavailable");
    // Must not leak connection details.
    let body_str = serde_json::to_string(&json).unwrap();
    assert!(!body_str.contains("pass@"));
    assert!(!body_str.contains("nonexistent"));
}

#[tokio::test]
async fn semantic_projection_is_writable_then_queryable() {
    // The semantic lane reads semantic_memory_units joined to embeddings, which
    // are only populated through the /v1/candidate-projections/semantic sink.
    // This test wires ingest -> projection -> semantic-lane query end to end and
    // confirms the candidate vector is revalidated against the canonical facet
    // rather than trusted blindly.
    let db = setup().await;
    let pool = &db.pool;
    let profile = "default";
    let manifest = test_manifest(profile);
    let space = SpaceId::new();
    let scope = ScopeId::new();
    let entity = EntityId::new();
    let second_entity = EntityId::new();

    // Register space, scope, entity, and a transcript facet the projection
    // will reference.
    let env_space = make_envelope(
        KernelEvent::SpaceRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
        },
        space,
        None,
        None,
        profile,
        "sem-space",
    );
    let env_scope = make_envelope(
        KernelEvent::ScopeCreated {
            payload_version: KERNEL_PAYLOAD_VERSION,
            parent: None,
            label: nb("sem-scope"),
        },
        space,
        Some(scope),
        None,
        profile,
        "sem-scope",
    );
    let env_entity = make_envelope(
        KernelEvent::EntityRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
            scope,
            label: nb("sem-entity"),
        },
        space,
        Some(scope),
        Some(entity),
        profile,
        "sem-entity",
    );
    let env_second_entity = make_envelope(
        KernelEvent::EntityRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
            scope,
            label: nb("sem-second-entity"),
        },
        space,
        Some(scope),
        Some(second_entity),
        profile,
        "sem-second-entity",
    );
    let transcript_value = "I deployed the budget tracker to Heroku.";
    let env_facet = make_envelope(
        KernelEvent::EntityStateFacetSet {
            payload_version: KERNEL_PAYLOAD_VERSION,
            entity,
            facet: nb("test:status"),
            value: serde_json::json!(transcript_value),
        },
        space,
        Some(scope),
        Some(entity),
        profile,
        "sem-facet",
    );
    let second_transcript_value = "I archived the old budget tracker.";
    let env_second_facet = make_envelope(
        KernelEvent::EntityStateFacetSet {
            payload_version: KERNEL_PAYLOAD_VERSION,
            entity: second_entity,
            facet: nb("test:status"),
            value: serde_json::json!(second_transcript_value),
        },
        space,
        Some(scope),
        Some(second_entity),
        profile,
        "sem-second-facet",
    );
    let (status, _) = send_post(
        pool,
        "/v1/events/batch",
        event_batch_body(
            &manifest,
            vec![env_space, env_scope, env_entity, env_second_entity],
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, j_facet) = send_post(pool, "/v1/events", event_body(&manifest, env_facet)).await;
    assert_eq!(status, StatusCode::OK);
    let source_set_seq = j_facet["ledger_sequence"].as_i64().unwrap();
    let (status, j_second_facet) =
        send_post(pool, "/v1/events", event_body(&manifest, env_second_facet)).await;
    assert_eq!(status, StatusCode::OK);
    let second_source_set_seq = j_second_facet["ledger_sequence"].as_i64().unwrap();

    // Project one normalized embedding through the new semantic sink. The sink
    // enforces L2 normalization, so provide an already-normalized 4-d vector.
    let projector_version = "test:semantic-projector-v1";
    let memory_unit_policy = "test:entity-unit-v1";
    let model_provider = "test";
    let model_name = "mini";
    let model_revision = "rev1";
    let unit_body = transcript_value;
    let query_vector = vec![0.5_f32, 0.5, 0.5, 0.5]; // L2-normalized
    let projection = serde_json::json!({
        "manifest": &manifest,
        "request": {
            "space": space,
            "profile": profile,
            "entity": entity,
            "source_facet": "test:status",
            "source_set_seq": source_set_seq,
            "projected_ledger_seq": second_source_set_seq,
            "projector_version": projector_version,
            "memory_unit_policy": memory_unit_policy,
            "model_provider": model_provider,
            "model_name": model_name,
            "model_revision": model_revision,
            "units": [{
                "unit_kind": "test:turn_group",
                "unit_ordinal": 0,
                "body": unit_body,
                "embedding": query_vector,
            }],
        },
    });

    let mut invented_projection = projection.clone();
    invented_projection["request"]["units"][0]["body"] =
        serde_json::json!("The model invented this sentence.");
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/semantic",
        serde_json::to_vec(&invented_projection).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");

    let mut wrong_pack_projection = projection.clone();
    wrong_pack_projection["manifest"]["pack_id"] = serde_json::json!("test.other-pack");
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/semantic",
        serde_json::to_vec(&wrong_pack_projection).unwrap(),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{json}");

    // Projecting only one of two current source facets cannot advertise a
    // fresh semantic watermark. The disposable unit may remain for resume.
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/semantic",
        serde_json::to_vec(&projection).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    let semantic_watermarks: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM projection_watermarks \
         WHERE space_id=$1 AND profile_namespace=$2 \
           AND projection_name LIKE 'semantic_memory:%'",
    )
    .bind(space.as_uuid())
    .bind(profile)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(semantic_watermarks, 0);

    let second_projection = serde_json::json!({
        "manifest": &manifest,
        "request": {
            "space": space,
            "profile": profile,
            "entity": second_entity,
            "source_facet": "test:status",
            "source_set_seq": second_source_set_seq,
            "projected_ledger_seq": second_source_set_seq,
            "projector_version": projector_version,
            "memory_unit_policy": memory_unit_policy,
            "model_provider": model_provider,
            "model_name": model_name,
            "model_revision": model_revision,
            "units": [{
                "unit_kind": "test:turn_group",
                "unit_ordinal": 0,
                "body": second_transcript_value,
                "embedding": [0.0, 0.0, 0.0, 1.0],
            }],
        },
    });
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/semantic",
        serde_json::to_vec(&second_projection).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["units"], 1);
    assert_eq!(json["dimension"], 4);
    assert_eq!(json["projected_ledger_seq"], second_source_set_seq);

    // The row must be a disposable projection, not canonical history.
    let stored: (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*)::bigint, COUNT(DISTINCT entity_id)::bigint \
         FROM semantic_memory_units WHERE entity_id = $1",
    )
    .bind(entity.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(stored, (1, 1));

    // Query through the semantic lane with the same vector. The lane should
    // rank the projected entity because the inner product is maximal (1.0).
    let q = HybridQueryRequest {
        filters: HardFilters {
            target_space: space,
            target_profiles: vec![ProfileNamespace::new(profile).unwrap()],
            permitted_scope_roots: vec![scope],
            recursive_scopes: true,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        terms: QueryTerms {
            entity_ids: vec![],
            facet_constraints: vec![],
            fts_text: None,
            graph_starts: vec![],
            semantic: Some(twin_query::SemanticQueryTerms {
                model_provider: model_provider.into(),
                model_name: model_name.into(),
                model_revision: model_revision.into(),
                projector_version: projector_version.into(),
                memory_unit_policy: memory_unit_policy.into(),
                entity_aggregation_policy: "entity-max-unit-v1".into(),
                coverage_policy: "distinct-entity-v1".into(),
                query_vector: query_vector.clone(),
            }),
            fact: None,
        },
        enabled_lanes: vec![LaneKind::Semantic],
        consistency: QueryConsistency::Fast,
        explanation: ExplanationLevel::Minimal,
        budget: QueryBudget::default(),
    };
    let (status, json) = send_post(pool, "/v1/query", serde_json::to_vec(&q).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let results = json["results"].as_array().expect("results array");
    assert!(
        !results.is_empty(),
        "semantic lane must recall projected entity"
    );
    assert_eq!(
        results[0]["entity_id"].as_str().unwrap(),
        entity.as_uuid().to_string()
    );

    db.cleanup().await;
}

fn fact_test_manifest(profile: &str) -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "test.fact".into(),
        pack_version: "0.1.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec![profile.into()],
        namespace_prefixes: vec!["test:".into(), "compat:".into()],
        entity_types: vec!["test:component".into()],
        event_types: vec!["test:observed".into()],
        relation_types: vec![],
        state_facets: vec!["test:status".into()],
        fact_predicates: vec!["test:has_type".into()],
        fact_roles: vec!["test:subject".into()],
        fact_inference_policy: Some(twin_domain_sdk::FactInferencePolicy {
            policy_version: "test:fact-rules-v1".into(),
            max_derivation_depth: 3,
            max_derived_facts: 8,
            rules: vec![],
        }),
        lenses: vec![LensDeclaration {
            lens_id: twin_storage_postgres::TYPED_FACT_COMPAT_LENS_ID.into(),
            lens_version: twin_storage_postgres::TYPED_FACT_COMPAT_LENS_VERSION.into(),
            input_contract_version: twin_storage_postgres::TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION
                .into(),
            output_contract_version:
                twin_storage_postgres::TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION.into(),
            execution_kind: LensExecutionKind::Deterministic,
            source_facets: vec!["test:status".into()],
            output_predicates: vec!["test:has_type".into()],
            max_claims_per_slice: 8,
            max_claims_per_batch: 16,
        }],
        authority_policy: "test.fact/auth".into(),
        query_policy: "test.fact/query".into(),
        migrations: vec![],
    }
}

#[tokio::test]
async fn typed_fact_projection_is_writable_then_queryable() {
    // The fact lane reads typed_facts (a VIEW over claims filtered by the
    // reserved compat:typed-fact lens). This test exercises the new HTTP route
    // end to end: ingest a transcript facet, project a typed fact through the
    // sink, then query via the fact lane and confirm the entity is recalled.
    let db = setup().await;
    let pool = &db.pool;
    let profile = "default";
    let manifest = fact_test_manifest(profile);
    let space = SpaceId::new();
    let scope = ScopeId::new();
    let entity = EntityId::new();

    // Register space, scope, entity, and a transcript facet.
    let env_space = make_envelope(
        KernelEvent::SpaceRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
        },
        space,
        None,
        None,
        profile,
        "fact-space",
    );
    let env_scope = make_envelope(
        KernelEvent::ScopeCreated {
            payload_version: KERNEL_PAYLOAD_VERSION,
            parent: None,
            label: nb("fact-scope"),
        },
        space,
        Some(scope),
        None,
        profile,
        "fact-scope",
    );
    let env_entity = make_envelope(
        KernelEvent::EntityRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
            scope,
            label: nb("fact-entity"),
        },
        space,
        Some(scope),
        Some(entity),
        profile,
        "fact-entity",
    );
    let transcript_value = "The user deployed the budget tracker to Heroku.";
    let env_facet = make_envelope(
        KernelEvent::EntityStateFacetSet {
            payload_version: KERNEL_PAYLOAD_VERSION,
            entity,
            facet: nb("test:status"),
            value: serde_json::json!(transcript_value),
        },
        space,
        Some(scope),
        Some(entity),
        profile,
        "fact-facet",
    );
    let (status, _) = send_post(
        pool,
        "/v1/events/batch",
        event_batch_body(&manifest, vec![env_space, env_scope, env_entity]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, j_facet) = send_post(pool, "/v1/events", event_body(&manifest, env_facet)).await;
    assert_eq!(status, StatusCode::OK);
    let source_set_seq = j_facet["ledger_sequence"].as_i64().unwrap();

    // The byte span must point at a valid UTF-8 substring of the transcript.
    let excerpt = "Heroku";
    let byte_start = transcript_value.find(excerpt).unwrap() as u32;
    let byte_end = byte_start + excerpt.len() as u32;

    // Project one typed fact through the new HTTP route.
    let projector_version = "test:fact-projector-v1";
    let extraction_version = "test:fact-extractor-v1";
    let normalization_version = "test:fact-normalizer-v1";
    let projection = serde_json::json!({
        "manifest": &manifest,
        "request": {
            "space": space,
            "profile": profile,
            "entity": entity,
            "source_facet": "test:status",
            "source_set_seq": source_set_seq,
            "projected_ledger_seq": source_set_seq,
            "projector_version": projector_version,
            "extraction_version": extraction_version,
            "normalization_version": normalization_version,
            "fact_inference_policy": manifest.fact_inference_policy.as_ref().unwrap(),
            "facts": [{
                "subject": "budget_tracker",
                "predicate": "test:has_type",
                "object": "deployment",
                "role": "test:subject",
                "state": "affirmed",
                "turn_ordinal": 0,
                "turn_role": "user",
                "byte_start": byte_start,
                "byte_end": byte_end,
                "confidence": 0.95,
            }],
        },
    });
    let mut mismatched_policy_projection = projection.clone();
    mismatched_policy_projection["request"]["fact_inference_policy"]["max_derived_facts"] =
        serde_json::json!(7);
    for route in [
        "/v1/candidate-projections/typed-facts",
        "/v1/candidate-projections/typed-facts/finalize",
    ] {
        let (status, json) = send_post(
            pool,
            route,
            serde_json::to_vec(&mismatched_policy_projection).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{route}: {json}");
    }
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/typed-facts",
        serde_json::to_vec(&projection).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["facts"], 1);
    assert_eq!(json["projected_ledger_seq"], source_set_seq);

    // Finalize: the typed-fact run needs all eligible sources projected
    // before finalization. This test has a single source, so finalize now.
    let (status, json) = send_post(
        pool,
        "/v1/candidate-projections/typed-facts/finalize",
        serde_json::to_vec(&projection).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");

    // Query through the fact lane with the matching predicate and versions.
    let q = HybridQueryRequest {
        filters: HardFilters {
            target_space: space,
            target_profiles: vec![ProfileNamespace::new(profile).unwrap()],
            permitted_scope_roots: vec![scope],
            recursive_scopes: true,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        terms: QueryTerms {
            entity_ids: vec![],
            facet_constraints: vec![],
            fts_text: None,
            graph_starts: vec![],
            semantic: None,
            fact: Some(twin_query::FactQueryTerms {
                predicate: "test:has_type".into(),
                subject: None,
                object: None,
                role: Some("test:subject".into()),
                state: Some("affirmed".into()),
                event_time_start: None,
                event_time_end: None,
                max_derivation_depth: 3,
                projector_version: projector_version.into(),
                extraction_version: extraction_version.into(),
                normalization_version: normalization_version.into(),
                rule_set_version: "test:fact-rules-v1".into(),
            }),
        },
        enabled_lanes: vec![LaneKind::Fact],
        consistency: QueryConsistency::Fast,
        explanation: ExplanationLevel::Minimal,
        budget: QueryBudget::default(),
    };
    let (status, json) = send_post(pool, "/v1/query", serde_json::to_vec(&q).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let results = json["results"].as_array().expect("results array");
    assert!(
        !results.is_empty(),
        "fact lane must recall projected entity"
    );
    assert_eq!(
        results[0]["entity_id"].as_str().unwrap(),
        entity.as_uuid().to_string()
    );

    db.cleanup().await;
}
