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
use twin_domain_sdk::{PROTOCOL_VERSION, PackEventSubmission, PackManifest, PackReference};
use twin_query::{
    ExplanationLevel, HardFilters, HybridQueryRequest, LaneKind, QueryBoundary, QueryBudget,
    QueryConsistency, QueryTerms,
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

    // ---- 5. Fast query (Exact lane) → entity found ----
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
