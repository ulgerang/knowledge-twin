//! Domain-neutral read API integration tests: projection_freshness and
//! active_relations_from.

use std::str::FromStr;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use time::OffsetDateTime;
use twin_core::*;
use twin_domain_sdk::*;
use twin_storage_postgres::{PostgresStore, migrate};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn nb(s: &str) -> NonBlank {
    NonBlank::new(s).expect("valid")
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

fn rid(seed: u8) -> RelationId {
    RelationId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn prof(s: &str) -> ProfileNamespace {
    ProfileNamespace::new(s).expect("valid")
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

fn make_env(
    idem: &str,
    space: SpaceId,
    scope: Option<ScopeId>,
    entity: Option<EntityId>,
    profile: &str,
    event: KernelEvent,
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
        provenance: Provenance::new(nb("agent"), nb("human"), Some(0.9)).expect("valid"),
        event,
    }
}

const PV: u16 = KERNEL_PAYLOAD_VERSION;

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

async fn append(store: &PostgresStore, env: EventEnvelope) -> twin_storage_postgres::EventReceipt {
    let profile_str = env.profile.as_str().to_string();
    let m = test_manifest(&profile_str);
    store
        .append_pack_event(&to_pack(env, &m), &m)
        .await
        .expect("append")
}

// ---------------------------------------------------------------------------
// Test suite
// ---------------------------------------------------------------------------

#[tokio::test]
async fn read_apis_suite() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    let space1 = sid(1);
    let space2 = sid(2);
    let prof_d = "default";
    let prof_e = "external";
    let scope_a = scid(10);
    let scope_d = scid(13);
    let entity_e = enid(20);
    let entity_f = enid(21);
    let relation1 = rid(40);

    // ---- Create fixture data -------------------------------------------
    append(
        &store,
        make_env(
            "sp1",
            space1,
            None,
            None,
            prof_d,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await;

    append(
        &store,
        make_env(
            "scA",
            space1,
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
    .await;

    append(
        &store,
        make_env(
            "entE",
            space1,
            Some(scope_a),
            Some(entity_e),
            prof_d,
            KernelEvent::EntityRegistered {
                payload_version: PV,
                scope: scope_a,
                label: nb("Entity-E"),
            },
        ),
    )
    .await;

    // Space 2 / external
    append(
        &store,
        make_env(
            "sp2",
            space2,
            None,
            None,
            prof_e,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await;

    append(
        &store,
        make_env(
            "scD",
            space2,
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
    .await;

    append(
        &store,
        make_env(
            "entF",
            space2,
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
    .await;

    // Cross-space relation: E (space1/default) depends_on F (space2/external)
    append(
        &store,
        make_env(
            "relEF",
            space1,
            Some(scope_a),
            Some(entity_e),
            prof_d,
            KernelEvent::RelationActivated {
                payload_version: PV,
                relation: relation1,
                subject: entity_e,
                predicate: nb("depends_on"),
                object: entity_f,
                object_space: space2,
                object_profile: prof(prof_e),
            },
        ),
    )
    .await;

    // State facet events for current_state_facet tests
    let r_draft = append(
        &store,
        make_env(
            "facet-draft",
            space1,
            Some(scope_a),
            Some(entity_e),
            prof_d,
            KernelEvent::EntityStateFacetSet {
                payload_version: PV,
                entity: entity_e,
                facet: nb("status"),
                value: serde_json::json!("draft"),
            },
        ),
    )
    .await;
    let draft_ledger = r_draft.ledger_sequence;

    let r_active = append(
        &store,
        make_env(
            "facet-active",
            space1,
            Some(scope_a),
            Some(entity_e),
            prof_d,
            KernelEvent::EntityStateFacetSet {
                payload_version: PV,
                entity: entity_e,
                facet: nb("status"),
                value: serde_json::json!("active"),
            },
        ),
    )
    .await;
    let active_ledger = r_active.ledger_sequence;

    let max_ledger: i64 = sqlx::query_scalar("SELECT MAX(ledger_sequence) FROM events")
        .fetch_one(pool)
        .await
        .expect("max ledger");

    // ==================================================================
    // 1. Freshness is current after normal commits
    // ==================================================================
    let fr = store
        .projection_freshness("active_relations", space1, &prof(prof_d))
        .await
        .expect("freshness");
    assert!(
        !fr.stale,
        "should be current: projected={} canonical={}",
        fr.projected_ledger_seq, fr.canonical_ledger_seq
    );
    assert_eq!(fr.projected_ledger_seq, fr.canonical_ledger_seq);
    assert_eq!(fr.canonical_ledger_seq, max_ledger);

    // Source boundary exists and is not ahead
    assert!(
        fr.source_boundaries
            .iter()
            .any(|sb| { sb.source_identity == "test-src" && !sb.ahead_of_projection }),
        "source should not be ahead when current: {:?}",
        fr.source_boundaries
    );

    // ==================================================================
    // 2. Lowering projected_ledger_seq makes stale true + source ahead
    // ==================================================================
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = projected_ledger_seq - 1 \
         WHERE projection_name = 'active_relations' \
           AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("lower watermark");

    let fr_stale = store
        .projection_freshness("active_relations", space1, &prof(prof_d))
        .await
        .expect("freshness stale");
    assert!(fr_stale.stale, "should be stale after lowering projected");
    assert!(fr_stale.projected_ledger_seq < fr_stale.canonical_ledger_seq);

    // A source boundary should be ahead
    assert!(
        fr_stale
            .source_boundaries
            .iter()
            .any(|sb| sb.ahead_of_projection),
        "at least one source should be ahead of lowered projection"
    );

    // A rebuildable watermark cannot redefine the canonical event boundary.
    sqlx::query(
        "UPDATE projection_watermarks \
         SET canonical_ledger_seq = 0, projected_ledger_seq = 0 \
         WHERE projection_name = 'active_relations' \
           AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("lower rebuildable watermark boundaries");
    let fr_untrusted_watermark = store
        .projection_freshness("active_relations", space1, &prof(prof_d))
        .await
        .expect("freshness from canonical events");
    assert_eq!(fr_untrusted_watermark.canonical_ledger_seq, max_ledger);
    assert!(fr_untrusted_watermark.stale);

    // Restore for subsequent tests
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = canonical_ledger_seq \
         WHERE projection_name = 'active_relations' \
           AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("restore watermark");

    // ==================================================================
    // 3. Missing watermark is stale when canonical events exist
    // ==================================================================
    sqlx::query(
        "DELETE FROM projection_watermarks \
         WHERE projection_name = 'active_relations' \
           AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("delete watermark");

    let fr_missing = store
        .projection_freshness("active_relations", space1, &prof(prof_d))
        .await
        .expect("freshness missing");
    assert!(
        fr_missing.stale,
        "missing watermark with events must be stale"
    );
    assert_eq!(fr_missing.projected_ledger_seq, 0, "projected must be 0");
    assert!(
        fr_missing.canonical_ledger_seq > 0,
        "canonical must reflect MAX(events)"
    );
    assert_eq!(fr_missing.canonical_ledger_seq, max_ledger);

    // ==================================================================
    // 4. Active relation includes provenance / validity / freshness
    // ==================================================================
    let rels = store
        .active_relations_from(entity_e, space1, &prof(prof_d))
        .await
        .expect("active relations");
    assert_eq!(rels.len(), 1, "one active relation from E");

    let r = &rels[0];
    assert_eq!(r.relation_id, relation1.as_uuid());
    assert_eq!(r.subject_id, entity_e.as_uuid());
    assert_eq!(r.predicate, "depends_on");
    assert_eq!(r.object_id, entity_f.as_uuid());
    assert_eq!(r.object_space_id, space2.as_uuid());
    assert_eq!(r.object_profile_namespace, prof_e);
    assert!(r.valid_from_seq > 0, "valid_from_seq must be positive");

    // Provenance
    assert_eq!(r.source_identity, "test-src");
    assert_eq!(r.source_revision, "rev-1");
    assert_eq!(r.provenance_actor, "agent");
    assert_eq!(r.provenance_method, "human");
    assert_eq!(r.provenance_confidence, Some(0.9));

    // Freshness (watermark was deleted above, so should be stale)
    assert!(r.stale, "relation should reflect stale watermark");
    assert_eq!(r.projected_ledger_seq, 0);
    assert!(r.canonical_ledger_seq > 0);

    // ==================================================================
    // 5. Wrong profile / space / subject leaks nothing
    // ==================================================================

    // Wrong profile
    let wrong_profile = store
        .active_relations_from(entity_e, space1, &prof("other-profile"))
        .await
        .expect("wrong profile query");
    assert!(
        wrong_profile.is_empty(),
        "wrong profile must return no relations"
    );

    // Wrong space
    let wrong_space = store
        .active_relations_from(entity_e, space2, &prof(prof_d))
        .await
        .expect("wrong space query");
    assert!(
        wrong_space.is_empty(),
        "wrong space must return no relations"
    );

    // Wrong subject (F is the object, not the subject)
    let wrong_subject = store
        .active_relations_from(entity_f, space1, &prof(prof_d))
        .await
        .expect("wrong subject query");
    assert!(
        wrong_subject.is_empty(),
        "object entity must not appear as subject"
    );

    // Freshness with wrong space also leaks nothing useful
    let fr_wrong = store
        .projection_freshness("active_relations", space2, &prof(prof_d))
        .await
        .expect("wrong space freshness");
    assert_eq!(
        fr_wrong.canonical_ledger_seq, 0,
        "no events in wrong space+profile"
    );

    // ==================================================================
    // 6. Current state facet returns latest value with full metadata
    // ==================================================================
    let current = store
        .current_state_facet(entity_e, "status", space1, &prof(prof_d))
        .await
        .expect("current facet query");
    let current = current.expect("should have current value");
    assert_eq!(current.value, serde_json::json!("active"));
    assert_eq!(current.ledger_sequence, active_ledger);
    assert!(!current.stale, "should be current after normal commits");
    assert_eq!(current.source_identity, "test-src");
    assert_eq!(current.source_revision, "rev-1");
    assert_eq!(current.provenance_actor, "agent");
    assert_eq!(current.provenance_method, "human");

    sqlx::query(
        "UPDATE current_state_facets SET value = '\"tampered\"'::jsonb \
         WHERE entity_id = $1 AND facet = 'status' \
           AND space_id = $2 AND profile_namespace = $3",
    )
    .bind(entity_e.as_uuid())
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("tamper disposable projection value");
    let tampered = store
        .current_state_facet(entity_e, "status", space1, &prof(prof_d))
        .await
        .expect("tampered projection query");
    assert!(
        tampered.is_none(),
        "projection value that disagrees with its canonical event must be rejected"
    );
    sqlx::query(
        "UPDATE current_state_facets SET value = $1 \
         WHERE entity_id = $2 AND facet = 'status' \
           AND space_id = $3 AND profile_namespace = $4",
    )
    .bind(serde_json::json!("active"))
    .bind(entity_e.as_uuid())
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("restore disposable projection value");

    // ==================================================================
    // 7. Historical as-of returns earlier value
    // ==================================================================
    let as_of_draft = store
        .state_facet_as_of(entity_e, "status", draft_ledger, space1, &prof(prof_d))
        .await
        .expect("as-of draft query");
    let as_of_draft = as_of_draft.expect("should have value at draft boundary");
    assert_eq!(as_of_draft.value, serde_json::json!("draft"));
    assert!(!as_of_draft.stale, "should be current at draft boundary");

    // ==================================================================
    // 8. Later event absent from earlier boundary
    // ==================================================================
    let before_draft = store
        .state_facet_as_of(entity_e, "status", draft_ledger - 1, space1, &prof(prof_d))
        .await
        .expect("before draft query");
    assert!(
        before_draft.is_none(),
        "no facet value should exist before draft_ledger"
    );

    // ==================================================================
    // 9. Wrong profile leaks nothing
    // ==================================================================
    let wrong_profile = store
        .current_state_facet(entity_e, "status", space1, &prof("other"))
        .await
        .expect("wrong profile query");
    assert!(
        wrong_profile.is_none(),
        "wrong profile must return None for current_state_facet"
    );

    // ==================================================================
    // 10. Stale flag after lowering and deleting watermark
    // ==================================================================

    // Lower the projected watermark for current_state_facets
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = projected_ledger_seq - 1 \
         WHERE projection_name = 'current_state_facets' \
           AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("lower watermark");

    let stale_cur = store
        .current_state_facet(entity_e, "status", space1, &prof(prof_d))
        .await
        .expect("stale current facet query");
    let stale_cur = stale_cur.expect("should still have value when stale");
    assert!(
        stale_cur.stale,
        "should be stale after lowering projected watermark"
    );
    assert!(stale_cur.projected_ledger_seq < stale_cur.canonical_ledger_seq);

    // Delete the watermark entirely
    sqlx::query(
        "DELETE FROM projection_watermarks \
         WHERE projection_name = 'current_state_facets' \
           AND space_id = $1 \
           AND profile_namespace = $2",
    )
    .bind(space1.as_uuid())
    .bind(prof_d)
    .execute(pool)
    .await
    .expect("delete watermark");

    let deleted_cur = store
        .current_state_facet(entity_e, "status", space1, &prof(prof_d))
        .await
        .expect("deleted watermark query");
    let deleted_cur = deleted_cur.expect("should still have value with deleted watermark");
    assert!(deleted_cur.stale, "should be stale with deleted watermark");
    assert_eq!(
        deleted_cur.projected_ledger_seq, 0,
        "projected must be 0 when watermark missing"
    );
    assert!(
        deleted_cur.canonical_ledger_seq > 0,
        "canonical must be MAX(events) even without watermark"
    );

    println!("read_apis_suite: all assertions passed");
    test_db.cleanup().await;
}
