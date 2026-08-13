//! Integration tests for projection rebuild, as-of queries, and recursive
//! descendants against real PostgreSQL 17.
//!
//! Covers: deterministic rebuild of all 7 rebuildable tables (byte-for-byte
//! comparison), as-of by ledger and source-revision (with space/profile
//! scoping and cross-profile leakage proof), recursive descendants with
//! visible paths, and failed-rebuild rollback preserving prior projections.

use std::str::FromStr;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use time::OffsetDateTime;
use twin_core::*;
use twin_domain_sdk::*;
use twin_storage_postgres::{EventReceipt, PostgresStore, StorageError, migrate};

// ---------------------------------------------------------------------------
// Deterministic helpers
// ---------------------------------------------------------------------------

fn nb(s: &str) -> NonBlank {
    NonBlank::new(s).expect("valid nonblank")
}

fn prov() -> Provenance {
    Provenance::new(nb("agent-1"), nb("human"), Some(0.9)).expect("valid")
}

fn eid(seed: u8) -> EventId {
    EventId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn sid(seed: u8) -> SpaceId {
    SpaceId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn scid(seed: u8) -> ScopeId {
    ScopeId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn enid(seed: u8) -> EntityId {
    EntityId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn aid(seed: u8) -> AssertionId {
    AssertionId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn rid(seed: u8) -> RelationId {
    RelationId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn ts(offset: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000 + offset).expect("valid")
}

const PV: u16 = KERNEL_PAYLOAD_VERSION;

fn env_src(template: EventEnvelope, source: &str, src_rev: &str) -> EventEnvelope {
    EventEnvelope {
        source: SourceIdentity::new(source).expect("valid"),
        source_revision: SourceRevision::new(src_rev).expect("valid"),
        ..template
    }
}

fn env(
    seed: u8,
    idem: &str,
    space: SpaceId,
    scope: Option<ScopeId>,
    entity: Option<EntityId>,
    profile: &str,
    event: KernelEvent,
) -> EventEnvelope {
    EventEnvelope {
        event_id: eid(seed),
        producer_id: ProducerId::new("test-producer").expect("valid"),
        idempotency_key: IdempotencyKey::new(idem).expect("valid"),
        space,
        scope,
        entity,
        profile: ProfileNamespace::new(profile).expect("valid"),
        occurred_at: ts(0),
        source: SourceIdentity::new("test-src").expect("valid"),
        source_revision: SourceRevision::new("rev-1").expect("valid"),
        provenance: prov(),
        event,
    }
}

// ---------------------------------------------------------------------------
// Pool setup
// ---------------------------------------------------------------------------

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

async fn append(store: &PostgresStore, env: EventEnvelope) -> Result<EventReceipt, StorageError> {
    let profile = env.profile.as_str().to_string();
    let m = test_manifest(&profile);
    let sub = to_pack(env, &m);
    store.append_pack_event(&sub, &m).await
}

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

/// Capture every rebuildable table as sorted JSON-string vectors for
/// deterministic before/after comparison.  Excludes auto-increment identity,
/// timestamp, and generated tsvector columns.
async fn snapshot_all_projections(pool: &PgPool) -> Vec<Vec<String>> {
    let queries: &[(&str, &str)] = &[
        (
            "current_space_profiles",
            "SELECT row_to_json(t)::text FROM (SELECT space_id::text, profile_namespace \
          FROM current_space_profiles ORDER BY space_id, profile_namespace) t",
        ),
        (
            "current_scopes",
            "SELECT row_to_json(t)::text FROM (SELECT scope_id::text, space_id::text, profile_namespace, \
          COALESCE(parent_scope_id::text, 'null') AS parent_scope_id, label \
          FROM current_scopes ORDER BY scope_id) t",
        ),
        (
            "current_entities",
            "SELECT row_to_json(t)::text FROM (SELECT entity_id::text, space_id::text, profile_namespace, \
          scope_id::text, label FROM current_entities ORDER BY entity_id) t",
        ),
        (
            "current_state_facets",
            "SELECT row_to_json(t)::text FROM (SELECT entity_id::text, space_id::text, profile_namespace, \
          facet, value::text AS value, set_seq FROM current_state_facets ORDER BY entity_id, facet) t",
        ),
        (
            "active_assertions",
            "SELECT row_to_json(t)::text FROM (SELECT assertion_id::text, space_id::text, profile_namespace, \
          subject_id::text, predicate, object_value::text AS object_value, lifecycle \
          FROM active_assertions ORDER BY assertion_id) t",
        ),
        (
            "active_relations",
            "SELECT row_to_json(t)::text FROM (SELECT relation_id::text, space_id::text, profile_namespace, \
          subject_id::text, predicate, object_id::text, object_space_id::text, object_profile_namespace \
          FROM active_relations ORDER BY relation_id) t",
        ),
        (
            "search_documents",
            "SELECT row_to_json(t)::text FROM (SELECT space_id::text, profile_namespace, \
          COALESCE(entity_id::text, 'null') AS entity_id, COALESCE(scope_id::text, 'null') AS scope_id, \
          doc_type, doc_key, body FROM search_documents \
          ORDER BY space_id, profile_namespace, doc_type, doc_key) t",
        ),
        (
            "projection_watermarks",
            "SELECT row_to_json(t)::text FROM (SELECT projection_name, space_id::text, \
          profile_namespace, canonical_ledger_seq, projected_ledger_seq \
          FROM projection_watermarks \
          ORDER BY projection_name, space_id, profile_namespace) t",
        ),
    ];
    let mut result = Vec::with_capacity(queries.len());
    for (_name, sql) in queries {
        let rows: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(pool)
            .await
            .expect("snapshot query");
        result.push(rows);
    }
    result
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .expect("count")
}

async fn canonical_counts(pool: &PgPool) -> Vec<i64> {
    let tables = [
        "sources",
        "source_revisions",
        "provenance",
        "events",
        "idempotency_receipts",
        "outbox",
        "source_watermarks",
        "containment_history",
        "assertion_lifecycle_history",
        "relation_lifecycle_history",
    ];
    let mut counts = Vec::with_capacity(tables.len());
    for table in tables {
        counts.push(count(pool, table).await);
    }
    counts
}

// ---------------------------------------------------------------------------
// Test suite
// ---------------------------------------------------------------------------

#[tokio::test]
async fn rebuild_asof_descendants_suite() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let sp1 = sid(1);
    let sp2 = sid(2);
    let prof_d = "default";
    let prof_e = "external";
    let profile_d = ProfileNamespace::new(prof_d).expect("valid profile");
    let profile_e = ProfileNamespace::new(prof_e).expect("valid profile");
    let scope_a = scid(10);
    let scope_b = scid(11);
    let scope_c = scid(12);
    let scope_d = scid(13);
    let entity_e = enid(20);
    let entity_g = enid(22);
    let entity_f = enid(21);
    let assertion1 = aid(30);
    let relation1 = rid(40);

    // ---- Space 1 / "default" -------------------------------------------
    append(
        &store,
        env(
            1,
            "sp1",
            sp1,
            None,
            None,
            prof_d,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await
    .expect("sp1");

    append(
        &store,
        env(
            2,
            "scA",
            sp1,
            Some(scope_a),
            None,
            prof_d,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: None,
                label: nb("root-A"),
            },
        ),
    )
    .await
    .expect("A");

    append(
        &store,
        env(
            3,
            "scB",
            sp1,
            Some(scope_b),
            None,
            prof_d,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: Some(scope_a),
                label: nb("child-B"),
            },
        ),
    )
    .await
    .expect("B");

    append(
        &store,
        env(
            4,
            "scC",
            sp1,
            Some(scope_c),
            None,
            prof_d,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: Some(scope_b),
                label: nb("grandchild-C"),
            },
        ),
    )
    .await
    .expect("C");

    append(
        &store,
        env(
            5,
            "entE",
            sp1,
            Some(scope_c),
            Some(entity_e),
            prof_d,
            KernelEvent::EntityRegistered {
                payload_version: PV,
                scope: scope_c,
                label: nb("Entity-E"),
            },
        ),
    )
    .await
    .expect("E");

    // State facet with JSON object value at rev-1
    let r_draft = append(
        &store,
        env_src(
            env(
                6,
                "facet1",
                sp1,
                Some(scope_c),
                Some(entity_e),
                prof_d,
                KernelEvent::EntityStateFacetSet {
                    payload_version: PV,
                    entity: entity_e,
                    facet: nb("status"),
                    value: serde_json::json!({"level": 3, "active": true}),
                },
            ),
            "facet-src",
            "rev-1",
        ),
    )
    .await
    .expect("facet1");
    let draft_ledger = r_draft.ledger_sequence;

    // State facet updated at rev-2
    let r_upd = append(
        &store,
        env_src(
            env(
                7,
                "facet2",
                sp1,
                Some(scope_c),
                Some(entity_e),
                prof_d,
                KernelEvent::EntityStateFacetSet {
                    payload_version: PV,
                    entity: entity_e,
                    facet: nb("status"),
                    value: serde_json::json!({"level": 5, "active": false}),
                },
            ),
            "facet-src",
            "rev-2",
        ),
    )
    .await
    .expect("facet2");
    let updated_ledger = r_upd.ledger_sequence;

    // Entity G in scope A
    append(
        &store,
        env(
            8,
            "entG",
            sp1,
            Some(scope_a),
            Some(entity_g),
            prof_d,
            KernelEvent::EntityRegistered {
                payload_version: PV,
                scope: scope_a,
                label: nb("Entity-G"),
            },
        ),
    )
    .await
    .expect("G");

    // Assertion (candidate → canonical) with JSON object value
    append(
        &store,
        env(
            9,
            "assert1",
            sp1,
            Some(scope_a),
            Some(entity_g),
            prof_d,
            KernelEvent::AssertionProposed {
                payload_version: PV,
                assertion: assertion1,
                subject: entity_g,
                predicate: nb("implements"),
                object: serde_json::json!({"requirement": "REQ-001", "priority": "high"}),
            },
        ),
    )
    .await
    .expect("assert propose");

    append(
        &store,
        env(
            10,
            "promote1",
            sp1,
            Some(scope_a),
            Some(entity_g),
            prof_d,
            KernelEvent::AssertionPromoted {
                payload_version: PV,
                assertion: assertion1,
                evidence: PromotionEvidence::HumanApproval {
                    approver: nb("alice"),
                    note: Some("ok".into()),
                },
            },
        ),
    )
    .await
    .expect("assert promote");

    // ---- Space 2 / "external" -------------------------------------------
    append(
        &store,
        env(
            11,
            "sp2",
            sp2,
            None,
            None,
            prof_e,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await
    .expect("sp2");

    append(
        &store,
        env(
            12,
            "scD",
            sp2,
            Some(scope_d),
            None,
            prof_e,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: None,
                label: nb("root-D"),
            },
        ),
    )
    .await
    .expect("D");

    append(
        &store,
        env(
            13,
            "entF",
            sp2,
            Some(scope_d),
            Some(entity_f),
            prof_e,
            KernelEvent::EntityRegistered {
                payload_version: PV,
                scope: scope_d,
                label: nb("Service-F"),
            },
        ),
    )
    .await
    .expect("F");

    append(
        &store,
        env_src(
            env(
                14,
                "facetF",
                sp2,
                Some(scope_d),
                Some(entity_f),
                prof_e,
                KernelEvent::EntityStateFacetSet {
                    payload_version: PV,
                    entity: entity_f,
                    facet: nb("status"),
                    value: serde_json::json!("external-value"),
                },
            ),
            "test-src",
            "rev-1",
        ),
    )
    .await
    .expect("facetF");

    // ---- Back to space 1 / "default" for cross-space relation -----------
    append(
        &store,
        env(
            15,
            "relGF",
            sp1,
            Some(scope_a),
            Some(entity_g),
            prof_d,
            KernelEvent::RelationActivated {
                payload_version: PV,
                relation: relation1,
                subject: entity_g,
                predicate: nb("depends_on"),
                object: entity_f,
                object_space: sp2,
                object_profile: ProfileNamespace::new(prof_e).expect("valid"),
            },
        ),
    )
    .await
    .expect("relation");

    // ==================================================================
    // 1. Snapshot projections BEFORE rebuild
    // ==================================================================
    let before = snapshot_all_projections(pool).await;
    let canonical_before = canonical_counts(pool).await;

    // ==================================================================
    // 2. Run rebuild
    // ==================================================================
    let report = store.rebuild_projections().await.expect("rebuild");

    // ==================================================================
    // 3. Compare every rebuildable table byte-for-byte
    // ==================================================================
    let after = snapshot_all_projections(pool).await;
    let table_names = [
        "current_space_profiles",
        "current_scopes",
        "current_entities",
        "current_state_facets",
        "active_assertions",
        "active_relations",
        "search_documents",
        "projection_watermarks",
    ];
    for (i, name) in table_names.iter().enumerate() {
        assert_eq!(
            before[i], after[i],
            "table {name} differs after rebuild (row {})",
            i
        );
    }

    // Verify report counts
    assert_eq!(report.scopes_rebuilt, 4, "4 scopes total");
    assert_eq!(report.entities_rebuilt, 3, "3 entities total");
    assert_eq!(report.state_facets_rebuilt, 2, "2 facets total");
    assert_eq!(report.assertions_rebuilt, 1, "1 assertion");
    assert_eq!(report.relations_rebuilt, 1, "1 relation");
    assert!(report.search_docs_rebuilt > 0, "search docs rebuilt");

    // ==================================================================
    // 4. Canonical tables unchanged
    // ==================================================================
    assert_eq!(report.canonical_events, 15, "15 canonical events");
    assert_eq!(canonical_counts(pool).await, canonical_before);
    assert_eq!(count(pool, "events").await, 15);
    assert_eq!(count(pool, "containment_history").await, 4);
    assert_eq!(
        count(pool, "assertion_lifecycle_history").await,
        2,
        "candidate + canonical"
    );

    // ==================================================================
    // 5. As-of by ledger — excludes later values, scoped to space/profile
    // ==================================================================

    // Before draft → None
    let none = store
        .state_facet_as_of(entity_e, "status", draft_ledger - 1, sp1, &profile_d)
        .await
        .expect("as-of before");
    assert!(none.is_none(), "no facet before draft_ledger");

    // At draft → JSON object value
    let as_draft = store
        .state_facet_as_of(entity_e, "status", draft_ledger, sp1, &profile_d)
        .await
        .expect("as-of draft")
        .expect("should have value");
    assert_eq!(
        as_draft.value,
        serde_json::json!({"level": 3, "active": true})
    );
    assert_eq!(as_draft.ledger_sequence, draft_ledger);
    assert_eq!(as_draft.source_revision, "rev-1");
    assert_eq!(as_draft.source_identity, "facet-src");
    assert_eq!(as_draft.provenance_actor, "agent-1");

    // At updated → latest value
    let as_upd = store
        .state_facet_as_of(entity_e, "status", updated_ledger, sp1, &profile_d)
        .await
        .expect("as-of updated")
        .expect("should have value");
    assert_eq!(
        as_upd.value,
        serde_json::json!({"level": 5, "active": false})
    );
    assert_eq!(as_upd.ledger_sequence, updated_ledger);

    // Projection watermark from StateFacetAsOf
    assert!(
        as_upd.canonical_ledger_seq >= updated_ledger,
        "canonical watermark >= event ledger"
    );
    assert_eq!(
        as_upd.canonical_ledger_seq, as_upd.projected_ledger_seq,
        "projected == canonical"
    );

    // ==================================================================
    // 6. Cross-profile leakage proof — querying E in "external" → None
    // ==================================================================
    let leak = store
        .state_facet_as_of(entity_e, "status", updated_ledger, sp1, &profile_e)
        .await
        .expect("cross-profile query");
    assert!(
        leak.is_none(),
        "entity E's facets must not leak into 'external' profile"
    );

    // ==================================================================
    // 7. As-of by source revision boundary
    // ==================================================================
    let src1 = store
        .state_facet_as_of_source(entity_e, "status", "facet-src", "rev-1", sp1, &profile_d)
        .await
        .expect("source rev-1")
        .expect("should find value");
    assert_eq!(src1.value, serde_json::json!({"level": 3, "active": true}));

    let src2 = store
        .state_facet_as_of_source(entity_e, "status", "facet-src", "rev-2", sp1, &profile_d)
        .await
        .expect("source rev-2")
        .expect("should find value");
    assert_eq!(src2.value, serde_json::json!({"level": 5, "active": false}));

    // ==================================================================
    // 8. Different profile watermark boundaries
    // ==================================================================
    let wm_default: i64 = sqlx::query_scalar(
        "SELECT canonical_ledger_seq FROM projection_watermarks \
         WHERE projection_name = 'current_state_facets' AND space_id = $1 AND profile_namespace = $2",
    ).bind(sp1.as_uuid()).bind(prof_d).fetch_one(pool).await.expect("wm default");

    let wm_external: i64 = sqlx::query_scalar(
        "SELECT canonical_ledger_seq FROM projection_watermarks \
         WHERE projection_name = 'current_state_facets' AND space_id = $1 AND profile_namespace = $2",
    ).bind(sp2.as_uuid()).bind(prof_e).fetch_one(pool).await.expect("wm external");

    assert_ne!(
        wm_default, wm_external,
        "different profiles must have different watermark boundaries"
    );
    assert_eq!(wm_default, 15, "default profile max ledger is 15");
    assert_eq!(wm_external, 14, "external profile max ledger is 14");

    // Verify all 7 projection names exist per space/profile
    let key_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM projection_watermarks WHERE space_id = $1 AND profile_namespace = $2",
    )
    .bind(sp1.as_uuid())
    .bind(prof_d)
    .fetch_one(pool)
    .await
    .expect("key count");
    assert_eq!(
        key_count, 7,
        "all 7 projection keys must exist per space/profile"
    );

    // ==================================================================
    // 9. Recursive descendants with visible paths
    // ==================================================================
    let descs = store
        .descendants(scope_a, sp1, &profile_d)
        .await
        .expect("descendants of A");
    assert_eq!(descs.len(), 2, "A has B and C");
    assert_eq!(descs[0].scope_id, scope_b.as_uuid());
    assert_eq!(descs[0].depth, 1);
    assert_eq!(descs[0].path, vec![scope_a.as_uuid(), scope_b.as_uuid()]);
    assert_eq!(descs[0].label, "child-B");
    assert_eq!(descs[1].scope_id, scope_c.as_uuid());
    assert_eq!(descs[1].depth, 2);
    assert_eq!(
        descs[1].path,
        vec![scope_a.as_uuid(), scope_b.as_uuid(), scope_c.as_uuid()]
    );
    assert_eq!(descs[1].label, "grandchild-C");

    // Cross-profile isolation: D in "external" must not appear
    let descs_d = store
        .descendants(scope_a, sp1, &profile_d)
        .await
        .expect("descendants filtered");
    assert!(
        descs_d.iter().all(|d| d.scope_id != scope_d.as_uuid()),
        "no cross-profile leak"
    );

    // ==================================================================
    // 10. Failed rebuild rollback — full projection snapshot comparison
    // ==================================================================
    let pre_fail = snapshot_all_projections(pool).await;
    let canonical_pre_fail = canonical_counts(pool).await;

    // Inject failure trigger
    sqlx::query(
        "CREATE OR REPLACE FUNCTION twin_test_block_search() RETURNS trigger AS $$ \
         BEGIN RAISE EXCEPTION 'injected search failure'; END; $$ LANGUAGE plpgsql;",
    )
    .execute(pool)
    .await
    .expect("create fn");
    sqlx::query(
        "CREATE TRIGGER twin_test_search_block BEFORE INSERT ON search_documents \
         FOR EACH ROW EXECUTE FUNCTION twin_test_block_search();",
    )
    .execute(pool)
    .await
    .expect("create trigger");

    let failed = store.rebuild_projections().await;
    assert!(failed.is_err(), "rebuild must fail with injected trigger");

    // Full projection snapshot must match pre-failure state
    let post_fail = snapshot_all_projections(pool).await;
    assert_eq!(canonical_counts(pool).await, canonical_pre_fail);
    for (i, name) in table_names.iter().enumerate() {
        assert_eq!(
            pre_fail[i], post_fail[i],
            "table {name} changed after failed rebuild"
        );
    }

    // Clean up trigger
    sqlx::query("DROP TRIGGER twin_test_search_block ON search_documents")
        .execute(pool)
        .await
        .expect("drop trigger");
    sqlx::query("DROP FUNCTION twin_test_block_search")
        .execute(pool)
        .await
        .expect("drop fn");

    // Rebuild succeeds after cleanup
    let _ = store
        .rebuild_projections()
        .await
        .expect("rebuild after cleanup");

    println!("rebuild_asof_descendants_suite: all assertions passed");
    test_db.cleanup().await;
}
