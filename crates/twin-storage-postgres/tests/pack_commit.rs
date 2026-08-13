//! Focused tests for the pack-protocol commit boundary.
//!
//! Proves: unsupported protocol rejected before writes, pack metadata stored
//! in events, idempotent duplicate returns original receipt, and conflicting
//! duplicate is rejected.

use std::str::FromStr;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use time::OffsetDateTime;
use twin_core::*;
use twin_domain_sdk::*;
use twin_storage_postgres::{PostgresStore, StorageError, migrate};

// ---------------------------------------------------------------------------
// Helpers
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
        lenses: vec![],
        authority_policy: "test.harness/auth".into(),
        query_policy: "test.harness/query".into(),
        migrations: vec![],
    }
}

fn to_pack(env: EventEnvelope, m: &PackManifest) -> PackEventSubmission {
    PackEventSubmission {
        protocol_version: PROTOCOL_VERSION,
        pack_ref: PackReference {
            pack_id: m.pack_id.clone(),
            pack_version: m.pack_version.clone(),
        },
        envelope: env,
    }
}

fn make_env(idem: &str, profile: &str) -> EventEnvelope {
    EventEnvelope {
        event_id: EventId::new(),
        producer_id: ProducerId::new("test-producer").expect("valid"),
        idempotency_key: IdempotencyKey::new(idem).expect("valid"),
        space: SpaceId::new(),
        scope: None,
        entity: None,
        profile: ProfileNamespace::new(profile).expect("valid"),
        occurred_at: OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("valid"),
        source: SourceIdentity::new("test-src").expect("valid"),
        source_revision: SourceRevision::new("rev-1").expect("valid"),
        provenance: Provenance::new(nb("agent"), nb("deterministic"), Some(0.95)).expect("valid"),
        event: KernelEvent::SpaceRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
        },
    }
}

// ---------------------------------------------------------------------------
// Pool setup (mirrors append_contract.rs)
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
        let schema = format!("twin_test_{}", uuid::Uuid::new_v4().simple());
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
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn unsupported_protocol_rejected_before_writes() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let m = test_manifest("default");
    let mut sub = to_pack(make_env("bad-proto", "default"), &m);
    sub.protocol_version = 99;

    let result = store.append_pack_event(&sub, &m).await;
    assert!(
        matches!(result, Err(StorageError::Protocol(_))),
        "unsupported protocol must be reported as a protocol error: {result:?}"
    );

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(count, 0, "zero events for rejected submission");

    let receipts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM idempotency_receipts")
        .fetch_one(pool)
        .await
        .expect("receipt count");
    assert_eq!(receipts, 0, "zero receipts for rejected submission");

    for table in ["sources", "source_revisions", "provenance", "outbox"] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(pool)
            .await
            .expect("count rejected-write side effects");
        assert_eq!(count, 0, "zero rows in {table} for rejected submission");
    }

    test_db.cleanup().await;
}

#[tokio::test]
async fn pack_metadata_stored_in_events() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let m = test_manifest("default");
    let sub = to_pack(make_env("meta-test", "default"), &m);

    store
        .append_pack_event(&sub, &m)
        .await
        .expect("append should succeed");

    let row: (i16, String, String) =
        sqlx::query_as("SELECT protocol_version, pack_id, pack_version FROM events LIMIT 1")
            .fetch_one(pool)
            .await
            .expect("query pack metadata");

    assert_eq!(row.0, 1, "protocol_version must be 1");
    assert_eq!(row.1, "test.harness", "pack_id must match");
    assert_eq!(row.2, "0.1.0", "pack_version must match");

    // Verify outbox stores the full PackEventSubmission
    let outbox_payload: serde_json::Value =
        sqlx::query_scalar("SELECT payload FROM outbox WHERE event_sequence = 1")
            .fetch_one(pool)
            .await
            .expect("outbox payload");
    assert_eq!(outbox_payload["protocol_version"], 1);
    assert_eq!(outbox_payload["pack_ref"]["pack_id"], "test.harness");
    assert!(outbox_payload.get("envelope").is_some(), "envelope present");

    test_db.cleanup().await;
}

#[tokio::test]
async fn duplicate_submission_returns_original_receipt() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let m = test_manifest("default");
    let sub = to_pack(make_env("dup-test", "default"), &m);

    let r1 = store
        .append_pack_event(&sub, &m)
        .await
        .expect("first append");
    assert!(!r1.duplicate, "first append is not a duplicate");

    let r2 = store
        .append_pack_event(&sub, &m)
        .await
        .expect("duplicate append");
    assert!(r2.duplicate, "second identical submission is a duplicate");
    assert_eq!(
        r1.ledger_sequence, r2.ledger_sequence,
        "duplicate returns same ledger sequence"
    );

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(count, 1, "only one event for duplicate submission");

    test_db.cleanup().await;
}

#[tokio::test]
async fn conflicting_duplicate_rejected() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let m = test_manifest("default");

    // First submission with producer+key "conflict"
    let sub1 = to_pack(make_env("conflict", "default"), &m);
    store
        .append_pack_event(&sub1, &m)
        .await
        .expect("first append");

    // Second submission: same producer+key but different event_id (different payload)
    let sub2 = to_pack(make_env("conflict", "default"), &m);
    let result = store.append_pack_event(&sub2, &m).await;
    assert!(
        matches!(result, Err(StorageError::IdempotencyConflict { .. })),
        "expected IdempotencyConflict, got {result:?}"
    );

    // Only the first event should exist
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(
        count, 1,
        "conflicting submission must not create a second event"
    );

    test_db.cleanup().await;
}

#[tokio::test]
async fn pack_metadata_participates_in_idempotency_digest() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let first_manifest = test_manifest("default");
    let envelope = make_env("pack-conflict", "default");
    let first = to_pack(envelope.clone(), &first_manifest);
    store
        .append_pack_event(&first, &first_manifest)
        .await
        .expect("first pack append");

    let mut second_manifest = test_manifest("default");
    second_manifest.pack_id = "test.alternate".into();
    let second = to_pack(envelope, &second_manifest);
    let result = store.append_pack_event(&second, &second_manifest).await;

    assert!(
        matches!(result, Err(StorageError::IdempotencyConflict { .. })),
        "pack-reference-only change must conflict: {result:?}"
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(count, 1);

    test_db.cleanup().await;
}
