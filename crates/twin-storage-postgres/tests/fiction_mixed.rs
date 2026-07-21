//! Mixed-profile integration test: deserializes both coding-external and
//! fiction-reference checked-in fixtures, appends via public API, and asserts
//! cross-profile isolation, lifecycle, freshness, and negative promotion.

use std::str::FromStr;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use time::OffsetDateTime;
use twin_core::*;
use twin_domain_sdk::*;
use twin_storage_postgres::{PostgresStore, StorageError, migrate};

const CODING_MANIFEST: &str =
    include_str!("../../../examples/domain-packs/coding-external/manifest.json");
const CODING_FLOW: &str = include_str!("../../../examples/domain-packs/coding-external/flow.json");
const FICTION_MANIFEST: &str =
    include_str!("../../../examples/domain-packs/fiction-reference/manifest.json");
const FICTION_FLOW: &str =
    include_str!("../../../examples/domain-packs/fiction-reference/flow.json");

fn uuid_from_seed(seed: u8) -> uuid::Uuid {
    uuid::Uuid::from_bytes([seed; 16])
}

fn nb(s: &str) -> NonBlank {
    NonBlank::new(s).expect("valid")
}

fn prof(s: &str) -> ProfileNamespace {
    ProfileNamespace::new(s).expect("valid")
}

/// Build a cross-profile promotion attempt that passes SDK validation
/// but must fail at the storage layer.
fn make_promote_sub(
    pack_id: &str,
    profile: &str,
    scope_seed: u8,
    entity_seed: u8,
    assertion_seed: u8,
    idem: &str,
) -> PackEventSubmission {
    PackEventSubmission {
        protocol_version: PROTOCOL_VERSION,
        pack_ref: PackReference {
            pack_id: pack_id.into(),
            pack_version: "0.1.0".parse().expect("valid"),
        },
        envelope: EventEnvelope {
            event_id: EventId::new(),
            producer_id: ProducerId::new("cross-profile-test").expect("valid"),
            idempotency_key: IdempotencyKey::new(idem).expect("valid"),
            space: SpaceId::from_uuid(uuid_from_seed(0xA0)),
            scope: Some(ScopeId::from_uuid(uuid_from_seed(scope_seed))),
            entity: Some(EntityId::from_uuid(uuid_from_seed(entity_seed))),
            profile: ProfileNamespace::new(profile).expect("valid"),
            occurred_at: OffsetDateTime::from_unix_timestamp(1_700_005_000).expect("valid"),
            source: SourceIdentity::new("cross-profile-test").expect("valid"),
            source_revision: SourceRevision::new("bad-attempt").expect("valid"),
            provenance: Provenance::new(nb("test"), nb("test"), None).expect("valid"),
            event: KernelEvent::AssertionPromoted {
                payload_version: KERNEL_PAYLOAD_VERSION,
                assertion: AssertionId::from_uuid(uuid_from_seed(assertion_seed)),
                evidence: PromotionEvidence::HumanApproval {
                    approver: nb("test"),
                    note: None,
                },
            },
        },
    }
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

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .expect("count")
}

// ---------------------------------------------------------------------------
// Test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn fiction_mixed_profile_flow() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    // ---- Deserialize and validate both manifests ----
    let coding_m: PackManifest = serde_json::from_str(CODING_MANIFEST).expect("coding manifest");
    let fiction_m: PackManifest = serde_json::from_str(FICTION_MANIFEST).expect("fiction manifest");

    let cr = check_manifest_compatibility(&coding_m);
    assert!(cr.compatible, "coding manifest: {:?}", cr.reasons);
    let fr = check_manifest_compatibility(&fiction_m);
    assert!(fr.compatible, "fiction manifest: {:?}", fr.reasons);

    // ---- Deserialize and validate both flows ----
    let coding_flow: Vec<PackEventSubmission> =
        serde_json::from_str(CODING_FLOW).expect("coding flow");
    let fiction_flow: Vec<PackEventSubmission> =
        serde_json::from_str(FICTION_FLOW).expect("fiction flow");

    for (i, s) in coding_flow.iter().enumerate() {
        validate_event_submission(s, &coding_m)
            .unwrap_or_else(|e| panic!("coding submission {i}: {e}"));
    }
    for (i, s) in fiction_flow.iter().enumerate() {
        validate_event_submission(s, &fiction_m)
            .unwrap_or_else(|e| panic!("fiction submission {i}: {e}"));
    }

    // ---- Append coding then fiction via public API ----
    for s in &coding_flow {
        store
            .append_pack_event(s, &coding_m)
            .await
            .expect("coding append");
    }
    for s in &fiction_flow {
        store
            .append_pack_event(s, &fiction_m)
            .await
            .expect("fiction append");
    }

    let total_events = count(pool, "events").await;
    assert_eq!(total_events, 34, "17 coding + 17 fiction events");

    // Key entities / scopes
    let space = SpaceId::from_uuid(uuid_from_seed(0xA0));
    let quest = EntityId::from_uuid(uuid_from_seed(0xC8));
    let coding_comp = uuid_from_seed(0xC1);
    let inference_a = uuid_from_seed(0xD8);
    let early_a = uuid_from_seed(0xD9);
    let repl_a = uuid_from_seed(0xDA);
    let world_scope = ScopeId::from_uuid(uuid_from_seed(0xF1));
    let coding_proj = ScopeId::from_uuid(uuid_from_seed(0xB2));
    let fiction_p = prof("fiction.reference");
    let coding_p = prof("coding.external.reference");

    // ==================================================================
    // 1. Identities and profiles remain distinct
    // ==================================================================
    let fiction_ent_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM current_entities WHERE profile_namespace = 'fiction.reference'",
    )
    .fetch_one(pool)
    .await
    .expect("fiction ent count");
    assert_eq!(fiction_ent_count, 3, "Quest, scene-detail, main-event");

    let quests: Vec<(uuid::Uuid, String)> = sqlx::query_as(
        "SELECT entity_id, profile_namespace FROM current_entities \
         WHERE label = 'Quest' ORDER BY profile_namespace",
    )
    .fetch_all(pool)
    .await
    .expect("same-label identities");
    assert_eq!(quests.len(), 2, "both profiles deliberately contain Quest");
    assert_ne!(
        quests[0].0, quests[1].0,
        "same label must keep distinct identities"
    );
    assert_eq!(
        quests.iter().map(|row| row.1.as_str()).collect::<Vec<_>>(),
        vec!["coding.external.reference", "fiction.reference"]
    );

    // Fiction Quest UUID does NOT appear in coding profile
    let leak: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM current_entities \
         WHERE entity_id = $1 AND profile_namespace = 'coding.external.reference'",
    )
    .bind(quest.as_uuid())
    .fetch_one(pool)
    .await
    .expect("leak check");
    assert_eq!(leak, 0, "Quest entity must not appear in coding profile");

    // ==================================================================
    // 2. Story-time current and as_of_source
    // ==================================================================
    let current = store
        .current_state_facet(quest, "fiction:story-time", space, &fiction_p)
        .await
        .expect("current story-time");
    let current = current.expect("should have value");
    assert_eq!(current.value, serde_json::json!("manuscript-v2-revised"));

    let at_v1 = store
        .state_facet_as_of_source(
            quest,
            "fiction:story-time",
            "manuscript://fiction-reference",
            "v1",
            space,
            &fiction_p,
        )
        .await
        .expect("as-of v1");
    let at_v1 = at_v1.expect("should have value at v1 boundary");
    assert_eq!(at_v1.value, serde_json::json!("manuscript-v1-draft"));

    let at_v2 = store
        .state_facet_as_of_source(
            quest,
            "fiction:story-time",
            "manuscript://fiction-reference",
            "v2",
            space,
            &fiction_p,
        )
        .await
        .expect("as-of v2");
    let at_v2 = at_v2.expect("should have value at v2 boundary");
    assert_eq!(at_v2.value, serde_json::json!("manuscript-v2-revised"));

    // ==================================================================
    // 3. Agent inference is candidate, excluded from canonical-only
    // ==================================================================
    let infer_lc: String = sqlx::query_scalar(
        "SELECT lifecycle FROM active_assertions \
         WHERE assertion_id = $1 AND profile_namespace = 'fiction.reference'",
    )
    .bind(inference_a)
    .fetch_one(pool)
    .await
    .expect("inference lifecycle");
    assert_eq!(infer_lc, "candidate", "agent inference must be candidate");

    let canon_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM active_assertions \
         WHERE lifecycle = 'canonical' AND profile_namespace = 'fiction.reference'",
    )
    .fetch_one(pool)
    .await
    .expect("canon count");
    assert_eq!(canon_count, 1, "only replacement canon is canonical");

    // ==================================================================
    // 4. Earlier canon retracted, replacement canonical; both histories
    // ==================================================================
    let early_history: Vec<String> = sqlx::query_scalar(
        "SELECT lifecycle FROM assertion_lifecycle_history \
         WHERE assertion_id = $1 AND profile_namespace = 'fiction.reference' \
         ORDER BY valid_from_seq",
    )
    .bind(early_a)
    .fetch_all(pool)
    .await
    .expect("early canon history");
    assert_eq!(
        early_history,
        vec!["candidate", "canonical", "retracted"],
        "earlier canon lifecycle"
    );
    let early_evidence: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT alh.lifecycle, s.identity, sr.revision, p.method \
         FROM assertion_lifecycle_history alh \
         JOIN events e ON e.ledger_sequence = alh.valid_from_seq \
         JOIN sources s ON e.source_id = s.id \
         JOIN source_revisions sr \
           ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
         JOIN provenance p ON e.provenance_id = p.id \
         WHERE alh.assertion_id = $1 AND alh.profile_namespace = 'fiction.reference' \
         ORDER BY alh.valid_from_seq",
    )
    .bind(early_a)
    .fetch_all(pool)
    .await
    .expect("early canon evidence");
    assert_eq!(
        early_evidence,
        vec![
            (
                "candidate".into(),
                "author://draft".into(),
                "draft-v1".into(),
                "text-extraction".into()
            ),
            (
                "canonical".into(),
                "author://approval".into(),
                "approved-v1".into(),
                "human-approval".into()
            ),
            (
                "retracted".into(),
                "scene://evidence".into(),
                "chapter-1-scene-1".into(),
                "evidence-extraction".into()
            ),
        ]
    );

    let early_active: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM active_assertions WHERE assertion_id = $1")
            .bind(early_a)
            .fetch_one(pool)
            .await
            .expect("early active");
    assert_eq!(early_active, 0, "retracted canon not active");

    let repl_history: Vec<String> = sqlx::query_scalar(
        "SELECT lifecycle FROM assertion_lifecycle_history \
         WHERE assertion_id = $1 AND profile_namespace = 'fiction.reference' \
         ORDER BY valid_from_seq",
    )
    .bind(repl_a)
    .fetch_all(pool)
    .await
    .expect("repl canon history");
    assert_eq!(
        repl_history,
        vec!["candidate", "canonical"],
        "replacement canon lifecycle"
    );
    let replacement_evidence: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT alh.lifecycle, s.identity, sr.revision, p.method \
         FROM assertion_lifecycle_history alh \
         JOIN events e ON e.ledger_sequence = alh.valid_from_seq \
         JOIN sources s ON e.source_id = s.id \
         JOIN source_revisions sr \
           ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
         JOIN provenance p ON e.provenance_id = p.id \
         WHERE alh.assertion_id = $1 AND alh.profile_namespace = 'fiction.reference' \
         ORDER BY alh.valid_from_seq",
    )
    .bind(repl_a)
    .fetch_all(pool)
    .await
    .expect("replacement canon evidence");
    assert_eq!(
        replacement_evidence,
        vec![
            (
                "candidate".into(),
                "scene://evidence".into(),
                "chapter-1-scene-1".into(),
                "evidence-extraction".into()
            ),
            (
                "canonical".into(),
                "author://approval".into(),
                "approved-v2".into(),
                "human-approval".into()
            ),
        ]
    );

    let repl_active: String =
        sqlx::query_scalar("SELECT lifecycle FROM active_assertions WHERE assertion_id = $1")
            .bind(repl_a)
            .fetch_one(pool)
            .await
            .expect("repl active");
    assert_eq!(
        repl_active, "canonical",
        "replacement canon is active canonical"
    );

    // ==================================================================
    // 5. Cross-profile relation: fiction:implemented_by → coding component
    // ==================================================================
    let rels = store
        .active_relations_from(quest, space, &fiction_p)
        .await
        .expect("fiction relations");
    assert_eq!(rels.len(), 1, "one fiction:implemented_by");
    let rel = &rels[0];
    assert_eq!(rel.predicate, "fiction:implemented_by");
    assert_eq!(rel.object_id, coding_comp);
    assert_eq!(rel.object_profile_namespace, "coding.external.reference");
    assert!(rel.valid_from_seq > 0);
    assert!(!rel.stale, "should be current after normal commits");
    assert_eq!(rel.source_identity, "bridge://mixed-profile");
    assert_eq!(rel.source_revision, "initial");
    assert_eq!(rel.provenance_actor, "bridge-adapter");
    assert_eq!(rel.provenance_method, "cross-profile-link");

    // Relation does NOT create containment — fiction scopes don't contain coding scopes
    let coding_descs = store
        .descendants(coding_proj, space, &coding_p)
        .await
        .expect("coding descendants");
    assert!(
        !coding_descs
            .iter()
            .any(|d| d.scope_id == uuid_from_seed(0xF1)),
        "fiction scope must not appear as coding descendant"
    );

    // ==================================================================
    // 6. Wrong profile leaks nothing
    // ==================================================================
    let wrong = prof("nonexistent.profile");
    assert!(
        store
            .current_state_facet(quest, "fiction:story-time", space, &wrong)
            .await
            .expect("wrong state")
            .is_none(),
        "wrong profile: no state"
    );
    assert!(
        store
            .active_relations_from(quest, space, &wrong)
            .await
            .expect("wrong rels")
            .is_empty(),
        "wrong profile: no relations"
    );
    assert!(
        store
            .descendants(world_scope, space, &wrong)
            .await
            .expect("wrong descs")
            .is_empty(),
        "wrong profile: no descendants"
    );

    // ==================================================================
    // 7. Negative cross-profile promotion BOTH directions
    // ==================================================================

    // Direction 1: fiction profile attempts to promote coding assertion
    let bad_1 = make_promote_sub(
        "fiction.reference",
        "fiction.reference",
        0xF1,
        0xC8,
        0xD0,
        "bad-promo-fic-to-code",
    );
    validate_event_submission(&bad_1, &fiction_m).expect("SDK validation passes");
    let events_before = count(pool, "events").await;
    let result_1 = store.append_pack_event(&bad_1, &fiction_m).await;
    assert!(
        matches!(result_1, Err(StorageError::NotFound(_))),
        "fiction must not see the coding assertion: {result_1:?}"
    );
    assert_eq!(
        count(pool, "events").await,
        events_before,
        "failed promotion: event count unchanged"
    );
    // Coding assertion lifecycle unchanged
    let coding_lc: String = sqlx::query_scalar(
        "SELECT lifecycle FROM active_assertions \
         WHERE assertion_id = $1 AND profile_namespace = 'coding.external.reference'",
    )
    .bind(uuid_from_seed(0xD0))
    .fetch_one(pool)
    .await
    .expect("coding lc");
    assert_eq!(
        coding_lc, "canonical",
        "coding assertion unchanged after failed promo"
    );

    // Direction 2: coding profile attempts to promote fiction assertion
    let bad_2 = make_promote_sub(
        "coding.external.reference",
        "coding.external.reference",
        0xB2,
        0xC0,
        0xD8,
        "bad-promo-code-to-fic",
    );
    validate_event_submission(&bad_2, &coding_m).expect("SDK validation passes");
    let result_2 = store.append_pack_event(&bad_2, &coding_m).await;
    assert!(
        matches!(result_2, Err(StorageError::NotFound(_))),
        "coding must not see the fiction assertion: {result_2:?}"
    );
    assert_eq!(
        count(pool, "events").await,
        events_before,
        "failed promotion: event count unchanged"
    );
    // Fiction inference lifecycle unchanged
    let fic_lc: String = sqlx::query_scalar(
        "SELECT lifecycle FROM active_assertions \
         WHERE assertion_id = $1 AND profile_namespace = 'fiction.reference'",
    )
    .bind(inference_a)
    .fetch_one(pool)
    .await
    .expect("fiction lc");
    assert_eq!(
        fic_lc, "candidate",
        "fiction assertion unchanged after failed promo"
    );

    // ==================================================================
    // 8. No fiction-specific words in production source
    // ==================================================================
    let store_src = include_str!("../src/store.rs");
    let query_src = include_str!("../src/query.rs");
    let migration = include_str!("../migrations/0001_foundation.sql");
    let core_lib = include_str!("../../twin-core/src/lib.rs");
    let core_event = include_str!("../../twin-core/src/event.rs");
    let core_lifecycle = include_str!("../../twin-core/src/lifecycle.rs");
    for (name, src) in [
        ("store.rs", store_src),
        ("query.rs", query_src),
        ("migration.sql", migration),
        ("core/lib.rs", core_lib),
        ("core/event.rs", core_event),
        ("core/lifecycle.rs", core_lifecycle),
    ] {
        let lower = src.to_lowercase();
        for word in ["fiction", "manuscript", "dawnblade"] {
            assert!(
                !lower.contains(word),
                "fiction-specific word '{word}' in production source {name}"
            );
        }
    }

    // ==================================================================
    // 9. Protocol/pack metadata stored for each profile
    // ==================================================================
    let fiction_meta: (String, i16) = sqlx::query_as(
        "SELECT pack_id, protocol_version FROM events \
         WHERE profile_namespace = 'fiction.reference' LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .expect("fiction metadata");
    assert_eq!(fiction_meta.0, "fiction.reference");
    assert_eq!(fiction_meta.1, 1);

    let coding_meta: (String, i16) = sqlx::query_as(
        "SELECT pack_id, protocol_version FROM events \
         WHERE profile_namespace = 'coding.external.reference' LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .expect("coding metadata");
    assert_eq!(coding_meta.0, "coding.external.reference");
    assert_eq!(coding_meta.1, 1);

    println!("fiction_mixed_profile_flow: all assertions passed");
    test_db.cleanup().await;
}
