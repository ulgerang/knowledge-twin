//! Phase 1 append-path integration tests against real PostgreSQL 17.
//!
//! Uses testcontainers with `postgres:17-alpine` when `TEST_DATABASE_URL` is
//! absent, or isolates in a uniquely named schema when it is present.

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
    Provenance::new(nb("agent-1"), nb("human"), Some(0.8)).expect("valid provenance")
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
    OffsetDateTime::from_unix_timestamp(1_700_000_000 + offset).expect("valid timestamp")
}

const PV: u16 = KERNEL_PAYLOAD_VERSION;

fn env(
    event_id_seed: u8,
    idem: &str,
    space: SpaceId,
    scope: Option<ScopeId>,
    entity: Option<EntityId>,
    profile: &str,
    event: KernelEvent,
) -> EventEnvelope {
    EventEnvelope {
        event_id: eid(event_id_seed),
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
            sqlx::query(&format!("DROP SCHEMA \"{schema}\" CASCADE"))
                .execute(&admin)
                .await
                .expect("drop isolated test schema");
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
            .expect("create isolated test schema");

        let opts = base.options([("search_path", schema.as_str())]);
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await
            .expect("connect to isolated test schema");
        migrate(&pool).await.expect("run migrations");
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
        let container = image.start().await.expect("start postgres container");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("get host port");
        let url = format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(&url)
            .await
            .expect("connect to postgres container");
        migrate(&pool).await.expect("run migrations");
        TestDb {
            pool,
            admin_pool: None,
            schema: None,
            _container: Some(container),
        }
    }
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    let row: (i64,) = sqlx::query_as(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .expect("count query");
    row.0
}

// ---------------------------------------------------------------------------
// Comprehensive integration test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn append_contract_suite() {
    let test_db = setup().await;
    let pool = test_db.pool.clone();
    let store = PostgresStore::new(pool.clone());

    let space1 = sid(1);
    let scope_a = scid(10);
    let scope_b = scid(11);
    let scope_c = scid(12);
    let entity_e = enid(20);
    let prof = "default";

    // -----------------------------------------------------------------
    // 1. Accepted space / scope / entity append
    // -----------------------------------------------------------------

    let r = append(
        &store,
        env(
            1,
            "space",
            space1,
            None,
            None,
            prof,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await
    .expect("space");
    assert!(!r.duplicate);
    assert_eq!(r.ledger_sequence, 1);
    let outbox_envelope: serde_json::Value =
        sqlx::query_scalar("SELECT payload FROM outbox WHERE event_sequence = $1")
            .bind(r.ledger_sequence)
            .fetch_one(&pool)
            .await
            .expect("outbox envelope");
    assert_eq!(outbox_envelope["envelope"]["event_id"], eid(1).to_string());
    assert_eq!(outbox_envelope["envelope"]["source"], "test-src");
    assert!(outbox_envelope["envelope"].get("provenance").is_some());
    assert_eq!(outbox_envelope["pack_ref"]["pack_id"], "test.harness");

    let r = append(
        &store,
        env(
            2,
            "scopeA",
            space1,
            Some(scope_a),
            None,
            prof,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: None,
                label: nb("root-A"),
            },
        ),
    )
    .await
    .expect("scope A");
    assert!(!r.duplicate);

    append(
        &store,
        env(
            3,
            "scopeB",
            space1,
            Some(scope_b),
            None,
            prof,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: Some(scope_a),
                label: nb("child-B"),
            },
        ),
    )
    .await
    .expect("scope B");

    append(
        &store,
        env(
            4,
            "scopeC",
            space1,
            Some(scope_c),
            None,
            prof,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: Some(scope_b),
                label: nb("grandchild-C"),
            },
        ),
    )
    .await
    .expect("scope C");

    append(
        &store,
        env(
            5,
            "entityE",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::EntityRegistered {
                payload_version: PV,
                scope: scope_c,
                label: nb("verificationFixture"),
            },
        ),
    )
    .await
    .expect("entity E");

    assert_eq!(count(&pool, "events").await, 5);
    assert_eq!(count(&pool, "idempotency_receipts").await, 5);
    assert_eq!(count(&pool, "outbox").await, 5);

    // -----------------------------------------------------------------
    // 2. Identical retry returns duplicate receipt, count unchanged
    // -----------------------------------------------------------------

    let dup = append(
        &store,
        env(
            1,
            "space",
            space1,
            None,
            None,
            prof,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await
    .expect("duplicate");
    assert!(dup.duplicate);
    assert_eq!(dup.ledger_sequence, 1);
    assert_eq!(dup.event_id, eid(1));
    assert_eq!(count(&pool, "events").await, 5);

    // -----------------------------------------------------------------
    // 3. Same key, different payload → IdempotencyConflict
    // -----------------------------------------------------------------

    let conflict = append(
        &store,
        env(
            90,
            "space",
            space1,
            None,
            None,
            prof,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await;
    assert!(
        matches!(conflict, Err(StorageError::IdempotencyConflict { .. })),
        "expected IdempotencyConflict, got {conflict:?}"
    );
    assert_eq!(count(&pool, "events").await, 5);

    // -----------------------------------------------------------------
    // 4. Injected BEFORE INSERT outbox failure rolls back everything
    // -----------------------------------------------------------------

    sqlx::query(
        "CREATE OR REPLACE FUNCTION twin_test_block_outbox() RETURNS trigger AS $$ \
         BEGIN RAISE EXCEPTION 'injected outbox failure'; END; $$ LANGUAGE plpgsql;",
    )
    .execute(&pool)
    .await
    .expect("create function");

    sqlx::query(
        "CREATE TRIGGER twin_test_block BEFORE INSERT ON outbox \
         FOR EACH ROW EXECUTE FUNCTION twin_test_block_outbox();",
    )
    .execute(&pool)
    .await
    .expect("create trigger");

    let pre_events = count(&pool, "events").await;
    let pre_receipts = count(&pool, "idempotency_receipts").await;
    let pre_sources = count(&pool, "sources").await;
    let pre_revisions = count(&pool, "source_revisions").await;
    let pre_provenance = count(&pool, "provenance").await;
    let pre_outbox = count(&pool, "outbox").await;
    let pre_facets = count(&pool, "current_state_facets").await;

    let mut failing_envelope = env(
        6,
        "facetShouldFail",
        space1,
        Some(scope_c),
        Some(entity_e),
        prof,
        KernelEvent::EntityStateFacetSet {
            payload_version: PV,
            entity: entity_e,
            facet: nb("status"),
            value: serde_json::json!("blocked"),
        },
    );
    failing_envelope.source = SourceIdentity::new("rollback-source").expect("valid source");
    failing_envelope.source_revision =
        SourceRevision::new("rollback-revision").expect("valid revision");
    let m_fail = test_manifest(prof);
    let result = store
        .append_pack_event(&to_pack(failing_envelope, &m_fail), &m_fail)
        .await;
    assert!(result.is_err(), "injected outbox failure should roll back");

    assert_eq!(
        count(&pool, "events").await,
        pre_events,
        "no new event after rollback"
    );
    assert_eq!(
        count(&pool, "idempotency_receipts").await,
        pre_receipts,
        "no new receipt after rollback"
    );
    assert_eq!(count(&pool, "sources").await, pre_sources);
    assert_eq!(count(&pool, "source_revisions").await, pre_revisions);
    assert_eq!(count(&pool, "provenance").await, pre_provenance);
    assert_eq!(count(&pool, "outbox").await, pre_outbox);
    assert_eq!(count(&pool, "current_state_facets").await, pre_facets);

    // Clean up trigger so subsequent events can be appended
    sqlx::query("DROP TRIGGER twin_test_block ON outbox")
        .execute(&pool)
        .await
        .expect("drop trigger");
    sqlx::query("DROP FUNCTION twin_test_block_outbox")
        .execute(&pool)
        .await
        .expect("drop function");

    // -----------------------------------------------------------------
    // 5. Recursive descendants of scope A and cycle move rejection
    // -----------------------------------------------------------------

    let descendants: Vec<(uuid::Uuid,)> = sqlx::query_as(
        "WITH RECURSIVE descs AS ( \
           SELECT scope_id FROM current_scopes WHERE scope_id = $1 \
           UNION ALL \
           SELECT cs.scope_id FROM current_scopes cs \
           JOIN descs d ON cs.parent_scope_id = d.scope_id \
         ) \
         SELECT scope_id FROM descs WHERE scope_id <> $1",
    )
    .bind(scope_a.as_uuid())
    .fetch_all(&pool)
    .await
    .expect("recursive query");

    let descendant_ids: Vec<_> = descendants.into_iter().map(|(u,)| u).collect();
    assert_eq!(
        descendant_ids.len(),
        2,
        "A should have B and C as descendants"
    );
    assert!(descendant_ids.contains(&scope_b.as_uuid()));
    assert!(descendant_ids.contains(&scope_c.as_uuid()));

    // Attempt to move A under C → cycle
    let cycle_err = append(
        &store,
        env(
            7,
            "cycleMove",
            space1,
            Some(scope_a),
            None,
            prof,
            KernelEvent::ScopeMoved {
                payload_version: PV,
                scope: scope_a,
                new_parent: Some(scope_c),
                old_parent: None,
            },
        ),
    )
    .await;
    assert!(
        matches!(cycle_err, Err(StorageError::ScopeCycle { .. })),
        "expected ScopeCycle, got {cycle_err:?}"
    );
    // No event committed for the failed move
    assert_eq!(count(&pool, "events").await, 5);

    // -----------------------------------------------------------------
    // 6. Scope move preserves containment intervals
    // -----------------------------------------------------------------

    // Move C from B to A
    append(
        &store,
        env(
            8,
            "moveC",
            space1,
            Some(scope_c),
            None,
            prof,
            KernelEvent::ScopeMoved {
                payload_version: PV,
                scope: scope_c,
                new_parent: Some(scope_a),
                old_parent: Some(scope_b),
            },
        ),
    )
    .await
    .expect("move C");

    // Verify two containment intervals for C: one closed (parent B), one open (parent A)
    let intervals: Vec<(Option<uuid::Uuid>, bool)> = sqlx::query_as(
        "SELECT parent_scope_id, valid_to_seq IS NOT NULL \
         FROM containment_history WHERE scope_id = $1 \
         ORDER BY valid_from_seq",
    )
    .bind(scope_c.as_uuid())
    .fetch_all(&pool)
    .await
    .expect("containment history");
    assert_eq!(
        intervals.len(),
        2,
        "C should have two containment intervals"
    );
    assert_eq!(intervals[0].0, Some(scope_b.as_uuid()));
    assert!(intervals[0].1, "first interval should be closed");
    assert_eq!(intervals[1].0, Some(scope_a.as_uuid()));
    assert!(!intervals[1].1, "second interval should be open");

    // -----------------------------------------------------------------
    // 7. Candidate assertion excluded from canonical, then promoted
    // -----------------------------------------------------------------

    let assertion = aid(30);
    append(
        &store,
        env(
            9,
            "assert",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::AssertionProposed {
                payload_version: PV,
                assertion,
                subject: entity_e,
                predicate: nb("implements"),
                object: serde_json::json!({"requirement": "REQ-001"}),
            },
        ),
    )
    .await
    .expect("assertion proposed");

    // Candidate in active_assertions
    let lc: Option<String> =
        sqlx::query_scalar("SELECT lifecycle FROM active_assertions WHERE assertion_id = $1")
            .bind(assertion.as_uuid())
            .fetch_one(&pool)
            .await
            .expect("get lifecycle");
    assert_eq!(lc.as_deref(), Some("candidate"));

    // Canonical-only excludes it
    let canon_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM active_assertions WHERE lifecycle = 'canonical' AND subject_id = $1",
    )
    .bind(entity_e.as_uuid())
    .fetch_one(&pool)
    .await
    .expect("canonical count");
    assert_eq!(
        canon_count, 0,
        "candidate should not appear in canonical-only"
    );

    // Promote
    append(
        &store,
        env(
            10,
            "promote",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::AssertionPromoted {
                payload_version: PV,
                assertion,
                evidence: PromotionEvidence::HumanApproval {
                    approver: nb("alice"),
                    note: Some("approved".into()),
                },
            },
        ),
    )
    .await
    .expect("assertion promoted");

    let lc: String =
        sqlx::query_scalar("SELECT lifecycle FROM active_assertions WHERE assertion_id = $1")
            .bind(assertion.as_uuid())
            .fetch_one(&pool)
            .await
            .expect("get lifecycle after promote");
    assert_eq!(lc, "canonical");

    let canon_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM active_assertions WHERE lifecycle = 'canonical' AND subject_id = $1",
    )
    .bind(entity_e.as_uuid())
    .fetch_one(&pool)
    .await
    .expect("canonical count after promote");
    assert_eq!(canon_count, 1);

    // -----------------------------------------------------------------
    // 8. Retract removes active assertion, history remains
    // -----------------------------------------------------------------

    append(
        &store,
        env(
            11,
            "retract",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::AssertionRetracted {
                payload_version: PV,
                assertion,
                reason: nb("superseded"),
            },
        ),
    )
    .await
    .expect("assertion retracted");

    let active_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM active_assertions WHERE assertion_id = $1")
            .bind(assertion.as_uuid())
            .fetch_one(&pool)
            .await
            .expect("active count after retract");
    assert_eq!(active_count, 0, "retracted assertion removed from active");

    let history: Vec<(String, bool)> = sqlx::query_as(
        "SELECT lifecycle, valid_to_seq IS NOT NULL \
         FROM assertion_lifecycle_history WHERE assertion_id = $1 \
         ORDER BY valid_from_seq",
    )
    .bind(assertion.as_uuid())
    .fetch_all(&pool)
    .await
    .expect("lifecycle history");
    assert_eq!(history.len(), 3, "candidate, canonical, retracted");
    assert_eq!(history[0].0, "candidate");
    assert!(history[0].1, "candidate interval closed");
    assert_eq!(history[1].0, "canonical");
    assert!(history[1].1, "canonical interval closed");
    assert_eq!(history[2].0, "retracted");
    assert!(!history[2].1, "retracted interval still open");

    // -----------------------------------------------------------------
    // 9. Explicit cross-space/profile relation + retirement
    // -----------------------------------------------------------------

    let space2 = sid(2);
    let scope_d = scid(13);
    let entity_f = enid(21);
    let prof2 = "external";
    let relation = rid(40);

    append(
        &store,
        env(
            12,
            "space2",
            space2,
            None,
            None,
            prof2,
            KernelEvent::SpaceRegistered {
                payload_version: PV,
            },
        ),
    )
    .await
    .expect("space2");

    append(
        &store,
        env(
            13,
            "scopeD",
            space2,
            Some(scope_d),
            None,
            prof2,
            KernelEvent::ScopeCreated {
                payload_version: PV,
                parent: None,
                label: nb("root-D"),
            },
        ),
    )
    .await
    .expect("scope D");

    let missing_target_relation = append(
        &store,
        env(
            17,
            "missingTargetRelation",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::RelationActivated {
                payload_version: PV,
                relation: rid(41),
                subject: entity_e,
                predicate: nb("related_to"),
                object: entity_f,
                object_space: space2,
                object_profile: ProfileNamespace::new(prof2).expect("valid"),
            },
        ),
    )
    .await;
    assert!(
        matches!(missing_target_relation, Err(StorageError::NotFound(_))),
        "an unregistered relation target must be rejected"
    );

    append(
        &store,
        env(
            14,
            "entityF",
            space2,
            Some(scope_d),
            Some(entity_f),
            prof2,
            KernelEvent::EntityRegistered {
                payload_version: PV,
                scope: scope_d,
                label: nb("service-F"),
            },
        ),
    )
    .await
    .expect("entity F");

    append(
        &store,
        env(
            15,
            "relEF",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::RelationActivated {
                payload_version: PV,
                relation,
                subject: entity_e,
                predicate: nb("depends_on"),
                object: entity_f,
                object_space: space2,
                object_profile: ProfileNamespace::new(prof2).expect("valid"),
            },
        ),
    )
    .await
    .expect("relation E→F");

    let rel: (uuid::Uuid, String) = sqlx::query_as(
        "SELECT object_space_id, object_profile_namespace \
         FROM active_relations WHERE relation_id = $1",
    )
    .bind(relation.as_uuid())
    .fetch_one(&pool)
    .await
    .expect("relation data");
    assert_eq!(rel.0, space2.as_uuid());
    assert_eq!(rel.1, prof2);

    // Retire the relation
    append(
        &store,
        env(
            16,
            "relRetire",
            space1,
            Some(scope_c),
            Some(entity_e),
            prof,
            KernelEvent::RelationRetired {
                payload_version: PV,
                relation,
                reason: nb("no longer needed"),
            },
        ),
    )
    .await
    .expect("relation retired");

    let active_rel: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM active_relations WHERE relation_id = $1")
            .bind(relation.as_uuid())
            .fetch_one(&pool)
            .await
            .expect("active relation count");
    assert_eq!(active_rel, 0);

    let closed_rel: bool = sqlx::query_scalar(
        "SELECT valid_to_seq IS NOT NULL FROM relation_lifecycle_history \
         WHERE relation_id = $1 ORDER BY valid_from_seq LIMIT 1",
    )
    .bind(relation.as_uuid())
    .fetch_one(&pool)
    .await
    .expect("relation history");
    assert!(closed_rel, "relation interval should be closed");

    // -----------------------------------------------------------------
    // 10. FTS finds deterministic fixture text
    // -----------------------------------------------------------------

    let fts_hits: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM search_documents \
         WHERE search_tsv @@ to_tsquery('simple', 'verificationfixture')",
    )
    .fetch_one(&pool)
    .await
    .expect("fts query");
    assert!(fts_hits > 0, "FTS should find the entity label text");

    // -----------------------------------------------------------------
    // 11. Source and projection watermarks expose committed boundaries
    // -----------------------------------------------------------------

    let max_ledger: i64 = sqlx::query_scalar("SELECT MAX(ledger_sequence) FROM events")
        .fetch_one(&pool)
        .await
        .expect("max ledger");

    let sw: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(last_event_seq), 0) FROM source_watermarks")
            .fetch_one(&pool)
            .await
            .expect("source watermark");
    assert_eq!(sw, max_ledger, "source watermark should match latest event");

    let pw: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(canonical_ledger_seq), 0) FROM projection_watermarks",
    )
    .fetch_one(&pool)
    .await
    .expect("projection watermark");
    assert_eq!(
        pw, max_ledger,
        "projection watermark should match latest event"
    );

    let pw_proj: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(projected_ledger_seq), 0) FROM projection_watermarks",
    )
    .fetch_one(&pool)
    .await
    .expect("projected ledger");
    assert_eq!(pw_proj, max_ledger);

    // -----------------------------------------------------------------
    // 12. Immutable event update fails
    // -----------------------------------------------------------------

    let update_result =
        sqlx::query("UPDATE events SET event_type = 'hacked' WHERE ledger_sequence = 1")
            .execute(&pool)
            .await;
    assert!(
        update_result.is_err(),
        "immutable trigger must prevent UPDATE on events"
    );

    let delete_result = sqlx::query("DELETE FROM events WHERE ledger_sequence = 1")
        .execute(&pool)
        .await;
    assert!(
        delete_result.is_err(),
        "immutable trigger must prevent DELETE on events"
    );

    // Event still intact
    let etype: String =
        sqlx::query_scalar("SELECT event_type FROM events WHERE ledger_sequence = 1")
            .fetch_one(&pool)
            .await
            .expect("event type after attempted mutation");
    assert_eq!(etype, "space_registered");

    // Idempotency receipts are also immutable
    let replacement_digest = vec![0x55_u8; 32];
    let receipt_update =
        sqlx::query("UPDATE idempotency_receipts SET payload_digest = $1 WHERE id = 1")
            .bind(replacement_digest)
            .execute(&pool)
            .await;
    assert!(
        receipt_update.is_err(),
        "immutable trigger must prevent UPDATE on idempotency_receipts"
    );

    println!("append_contract_suite: all assertions passed");
    test_db.cleanup().await;
}
