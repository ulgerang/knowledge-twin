//! Integration test for the coding-external reference pack fixture.
//!
//! Deserializes checked-in JSON, validates through the SDK, appends through
//! the public `append_pack_event` API, and asserts the full lifecycle.

use std::str::FromStr;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use twin_core::*;
use twin_domain_sdk::*;
use twin_storage_postgres::{PostgresStore, migrate};

const MANIFEST_JSON: &str =
    include_str!("../../../examples/domain-packs/coding-external/manifest.json");
const FLOW_JSON: &str = include_str!("../../../examples/domain-packs/coding-external/flow.json");

fn uuid_from_seed(seed: u8) -> uuid::Uuid {
    uuid::Uuid::from_bytes([seed; 16])
}

// ---------------------------------------------------------------------------
// Pool setup
// ---------------------------------------------------------------------------

struct TestDb {
    pool: PgPool,
    admin_pool: Option<PgPool>,
    schema: Option<String>,
    #[allow(dead_code)]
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
        let base = PgConnectOptions::from_str(&url).expect("parse");
        let admin = PgPoolOptions::new()
            .connect_with(base.clone())
            .await
            .expect("admin");
        let schema = format!("twin_test_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA \"{schema}\""))
            .execute(&admin)
            .await
            .expect("schema");
        let opts = base.options([("search_path", schema.as_str())]);
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await
            .expect("pool");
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
        let container = image.start().await.expect("start");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("port");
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
// Test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn coding_external_reference_flow() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    // ---- Deserialize checked-in JSON fixtures ----
    let manifest: PackManifest = serde_json::from_str(MANIFEST_JSON).expect("deserialize manifest");
    let report = check_manifest_compatibility(&manifest);
    assert!(
        report.compatible,
        "manifest incompatible: {:?}",
        report.reasons
    );

    let flow: Vec<PackEventSubmission> = serde_json::from_str(FLOW_JSON).expect("deserialize flow");
    assert_eq!(flow.len(), 17, "flow must have 17 events");

    // Validate every submission against the checked-in manifest
    for (i, sub) in flow.iter().enumerate() {
        validate_event_submission(sub, &manifest)
            .unwrap_or_else(|e| panic!("submission {i} invalid: {e}"));
    }

    // ---- Append all events through the public API ----
    let mut receipts = Vec::with_capacity(flow.len());
    for sub in &flow {
        let r = store
            .append_pack_event(sub, &manifest)
            .await
            .unwrap_or_else(|e| panic!("append failed: {e}"));
        receipts.push(r);
    }

    // Key entities from the fixture
    let space = SpaceId::from_uuid(uuid_from_seed(0xA0));
    let project_a = ScopeId::from_uuid(uuid_from_seed(0xB2));
    let group_b = uuid_from_seed(0xB3);
    let comp_c = uuid_from_seed(0xB4);
    let comp_d = uuid_from_seed(0xB5);
    let feature = EntityId::from_uuid(uuid_from_seed(0xC0));
    let component = EntityId::from_uuid(uuid_from_seed(0xC1));
    let assertion_uuid = uuid_from_seed(0xD0);
    let prof = ProfileNamespace::new("coding.external.reference").expect("valid");
    let verified_ledger = receipts[14].ledger_sequence;

    // ==================================================================
    // 1. Event history retains lifecycle values in ledger order
    // ==================================================================
    let lifecycle_values: Vec<String> = sqlx::query_scalar(
        "SELECT payload->>'value' FROM events \
         WHERE event_type = 'entity_state_facet_set' \
           AND entity_id = $1 AND space_id = $2 AND profile_namespace = $3 \
           AND payload->>'facet' = 'code:lifecycle' \
         ORDER BY ledger_sequence",
    )
    .bind(feature.as_uuid())
    .bind(space.as_uuid())
    .bind("coding.external.reference")
    .fetch_all(pool)
    .await
    .expect("lifecycle query");

    assert_eq!(
        lifecycle_values,
        vec![
            "code:requested",
            "code:designed",
            "code:observed",
            "code:verified",
            "code:superseded",
        ],
        "lifecycle values must appear in ledger order"
    );

    let evidence: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT s.identity, sr.revision, p.method FROM events e \
         JOIN sources s ON e.source_id = s.id \
         JOIN source_revisions sr \
           ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
         JOIN provenance p ON e.provenance_id = p.id \
         WHERE e.event_type = 'entity_state_facet_set' \
           AND e.entity_id = $1 AND e.space_id = $2 AND e.profile_namespace = $3 \
           AND e.payload->>'facet' = 'code:lifecycle' \
         ORDER BY e.ledger_sequence",
    )
    .bind(feature.as_uuid())
    .bind(space.as_uuid())
    .bind("coding.external.reference")
    .fetch_all(pool)
    .await
    .expect("lifecycle evidence query");
    assert_eq!(
        evidence,
        vec![
            (
                "openspec://coding-external-reference".into(),
                "change:v1".into(),
                "approved-contract".into(),
            ),
            (
                "design-doc://coding-external".into(),
                "v2".into(),
                "design-review".into(),
            ),
            (
                "git://repo@commit".into(),
                "abc123".into(),
                "evidence-extraction".into(),
            ),
            (
                "test-report://suite".into(),
                "run-001".into(),
                "deterministic-verification".into(),
            ),
            (
                "openspec://coding-external-reference".into(),
                "change:v2".into(),
                "approved-contract".into(),
            ),
        ]
    );

    // ==================================================================
    // 2. current_state_facet is superseded
    // ==================================================================
    let current = store
        .current_state_facet(feature, "code:lifecycle", space, &prof)
        .await
        .expect("current query");
    let current = current.expect("should have current value");
    assert_eq!(current.value, serde_json::json!("code:superseded"));
    assert_eq!(current.source_revision, "change:v2");
    assert_eq!(current.provenance_method, "approved-contract");

    // ==================================================================
    // 3. state_facet_as_of at verified ledger returns verified (not superseded)
    // ==================================================================
    let as_of = store
        .state_facet_as_of(feature, "code:lifecycle", verified_ledger, space, &prof)
        .await
        .expect("as-of query");
    let as_of = as_of.expect("should have value at verified boundary");
    assert_eq!(
        as_of.value,
        serde_json::json!("code:verified"),
        "as-of at verified_ledger must show verified, not superseded"
    );
    assert_eq!(as_of.source_revision, "run-001");
    assert_eq!(as_of.provenance_method, "deterministic-verification");

    // ==================================================================
    // 4. Deterministic promotion produces canonical assertion
    // ==================================================================
    let lc: String =
        sqlx::query_scalar("SELECT lifecycle FROM active_assertions WHERE assertion_id = $1")
            .bind(assertion_uuid)
            .fetch_one(pool)
            .await
            .expect("assertion lifecycle");

    assert_eq!(
        lc, "canonical",
        "deterministic promotion must produce canonical, not implicit inference"
    );
    let promotion_kind: String = sqlx::query_scalar(
        "SELECT payload->'evidence'->>'kind' FROM events \
         WHERE event_type = 'assertion_promoted' AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space.as_uuid())
    .bind(prof.as_str())
    .fetch_one(pool)
    .await
    .expect("promotion evidence");
    assert_eq!(promotion_kind, "deterministic_verification");

    // ==================================================================
    // 5. descendants(project A) returns B, C, D with paths
    // ==================================================================
    let descs = store
        .descendants(project_a, space, &prof)
        .await
        .expect("descendants query");
    assert_eq!(
        descs.len(),
        3,
        "project A should have group-B, comp-C, comp-D"
    );

    let group = descs
        .iter()
        .find(|d| d.scope_id == group_b)
        .expect("group B");
    assert_eq!(group.depth, 1);
    assert_eq!(group.path, vec![project_a.as_uuid(), group_b]);
    let component_c = descs
        .iter()
        .find(|d| d.scope_id == comp_c)
        .expect("component C");
    assert_eq!(component_c.depth, 2);
    assert_eq!(component_c.path, vec![project_a.as_uuid(), group_b, comp_c]);
    let component_d = descs
        .iter()
        .find(|d| d.scope_id == comp_d)
        .expect("component D");
    assert_eq!(component_d.depth, 2);
    assert_eq!(component_d.path, vec![project_a.as_uuid(), group_b, comp_d]);

    // ==================================================================
    // 6. active_relations_from returns code:impacts with provenance/freshness
    // ==================================================================
    let rels = store
        .active_relations_from(feature, space, &prof)
        .await
        .expect("relations query");
    assert_eq!(rels.len(), 1, "one active relation from feature");
    let rel = &rels[0];
    assert_eq!(rel.predicate, "code:impacts");
    assert_eq!(rel.object_id, component.as_uuid());
    assert!(rel.valid_from_seq > 0, "valid_from_seq must be positive");
    // Provenance present
    assert_eq!(rel.source_identity, "structure://analysis");
    assert_eq!(rel.source_revision, "v1");
    assert_eq!(rel.provenance_actor, "structure-adapter");
    assert_eq!(rel.provenance_method, "analysis");
    // Freshness
    assert!(!rel.stale, "should be current after normal commits");

    // ==================================================================
    // 7. Wrong profile returns nothing
    // ==================================================================
    let wrong_prof = ProfileNamespace::new("wrong.profile").expect("valid");

    let wrong_state = store
        .current_state_facet(feature, "code:lifecycle", space, &wrong_prof)
        .await
        .expect("wrong state query");
    assert!(wrong_state.is_none(), "wrong profile must return no state");

    let wrong_rels = store
        .active_relations_from(feature, space, &wrong_prof)
        .await
        .expect("wrong rels query");
    assert!(
        wrong_rels.is_empty(),
        "wrong profile must return no relations"
    );

    let wrong_descs = store
        .descendants(project_a, space, &wrong_prof)
        .await
        .expect("wrong descs query");
    assert!(
        wrong_descs.is_empty(),
        "wrong profile must return no descendants"
    );

    // ==================================================================
    // 8. Stored events have pack/protocol metadata
    // ==================================================================
    let meta: (i16, String, String) =
        sqlx::query_as("SELECT protocol_version, pack_id, pack_version FROM events LIMIT 1")
            .fetch_one(pool)
            .await
            .expect("metadata query");

    assert_eq!(meta.0, 1, "protocol_version");
    assert_eq!(meta.1, "coding.external.reference", "pack_id");
    assert_eq!(meta.2, "0.1.0", "pack_version");

    // No direct producer storage path — all writes went through append_pack_event
    let event_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(pool)
        .await
        .expect("count");
    assert_eq!(
        event_count, 17,
        "exactly 17 canonical events from public API"
    );

    println!("coding_external_reference_flow: all assertions passed");
    test_db.cleanup().await;
}
