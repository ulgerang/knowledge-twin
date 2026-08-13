//! Integration test for Phase 4B2 hybrid query.
//!
//! Loads coding + fiction fixtures, then exercises hard filters,
//! multi-lane fusion (Exact/Tag/FTS/External), evidence, external
//! candidates, watermark freshness, and budget enforcement.

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use twin_core::*;
use twin_domain_sdk::{PackEventSubmission, PackManifest};
use twin_query::*;
use twin_storage_postgres::{
    PostgresStore, SemanticMemoryUnitInput, SemanticProjectionBatch, SemanticProjectionSink,
    SourceReconciler, migrate,
};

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

fn eid(seed: u8) -> EntityId {
    EntityId::from_uuid(uuid_from_seed(seed))
}

fn sid(seed: u8) -> SpaceId {
    SpaceId::from_uuid(uuid_from_seed(seed))
}

fn scid(seed: u8) -> ScopeId {
    ScopeId::from_uuid(uuid_from_seed(seed))
}

fn prof(s: &str) -> ProfileNamespace {
    ProfileNamespace::new(s).expect("valid")
}

async fn event_ledger(pool: &PgPool, seed: u8) -> i64 {
    sqlx::query_scalar("SELECT ledger_sequence FROM events WHERE event_id = $1")
        .bind(uuid_from_seed(seed))
        .fetch_one(pool)
        .await
        .expect("fixture event ledger")
}

fn base_request(
    profiles: &[&str],
    roots: &[u8],
    recursive: bool,
    entity_seeds: &[u8],
) -> HybridQueryRequest {
    HybridQueryRequest {
        filters: HardFilters {
            target_space: sid(0xA0),
            target_profiles: profiles.iter().map(|p| prof(p)).collect(),
            permitted_scope_roots: roots.iter().map(|s| scid(*s)).collect(),
            recursive_scopes: recursive,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        terms: QueryTerms {
            entity_ids: entity_seeds.iter().map(|s| eid(*s)).collect(),
            facet_constraints: vec![],
            fts_text: None,
            graph_starts: vec![],
            semantic: None,
            fact: None,
        },
        enabled_lanes: vec![LaneKind::Exact],
        consistency: QueryConsistency::Fast,
        explanation: ExplanationLevel::Minimal,
        budget: QueryBudget::default(),
    }
}

struct RecordingReconciler {
    calls: Arc<Mutex<Vec<String>>>,
    fail_on: Option<String>,
}

#[async_trait::async_trait]
impl SourceReconciler for RecordingReconciler {
    async fn reconcile(&self, source_identity: &str) -> Result<(), String> {
        self.calls
            .lock()
            .expect("reconciler calls lock")
            .push(source_identity.to_string());
        if self.fail_on.as_deref() == Some(source_identity) {
            Err("fixture reconciliation failed".into())
        } else {
            Ok(())
        }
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

// ---------------------------------------------------------------------------
// Test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hybrid_exact_lane_suite() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());

    // ---- Load coding fixture ----
    let coding_m: PackManifest = serde_json::from_str(CODING_MANIFEST).expect("coding manifest");
    let coding_flow: Vec<PackEventSubmission> =
        serde_json::from_str(CODING_FLOW).expect("coding flow");
    for s in &coding_flow {
        store
            .append_pack_event(s, &coding_m)
            .await
            .expect("coding append");
    }

    // ---- Load fiction fixture ----
    let fiction_m: PackManifest = serde_json::from_str(FICTION_MANIFEST).expect("fiction manifest");
    let fiction_flow: Vec<PackEventSubmission> =
        serde_json::from_str(FICTION_FLOW).expect("fiction flow");
    for s in &fiction_flow {
        store
            .append_pack_event(s, &fiction_m)
            .await
            .expect("fiction append");
    }

    let feature = eid(0xC0); // coding Quest
    let component = eid(0xC1);
    let fiction_quest = eid(0xC8); // fiction Quest

    let coding_ledger: i64 = sqlx::query_scalar(
        "SELECT MAX(ledger_sequence) FROM events \
         WHERE profile_namespace = 'coding.external.reference'",
    )
    .fetch_one(pool)
    .await
    .expect("coding ledger");

    // A projection worker receives a restricted handle with no canonical
    // write methods. Both profiles get a semantically similar unit so the
    // query proves PostgreSQL profile/scope filtering happens before scoring.
    let semantic_store = store.semantic_projection_store();
    let coding_batch = SemanticProjectionBatch {
        pack_id: coding_m.pack_id.clone(),
        pack_version: coding_m.pack_version.to_string(),
        space: sid(0xA0),
        profile: prof("coding.external.reference"),
        entity: feature,
        source_facet: "code:lifecycle".into(),
        source_set_seq: event_ledger(pool, 0x11).await,
        projected_ledger_seq: coding_ledger,
        projector_version: "fixture-projector-v1".into(),
        memory_unit_policy: "fixture-units-v1".into(),
        model_provider: "fixture-provider".into(),
        model_name: "fixture-model".into(),
        model_revision: "fixture-model@1".into(),
        units: vec![SemanticMemoryUnitInput {
            unit_kind: "facet".into(),
            unit_ordinal: 0,
            body: "code:superseded".into(),
            embedding: vec![0.8, 0.6],
        }],
    };
    let fiction_ledger: i64 = sqlx::query_scalar(
        "SELECT MAX(ledger_sequence) FROM events \
         WHERE profile_namespace = 'fiction.reference'",
    )
    .fetch_one(pool)
    .await
    .expect("fiction ledger");
    let fiction_batch = SemanticProjectionBatch {
        pack_id: fiction_m.pack_id.clone(),
        pack_version: fiction_m.pack_version.to_string(),
        profile: prof("fiction.reference"),
        entity: fiction_quest,
        source_facet: "fiction:story-time".into(),
        source_set_seq: event_ledger(pool, 0x2A).await,
        projected_ledger_seq: fiction_ledger,
        units: vec![SemanticMemoryUnitInput {
            unit_kind: "facet".into(),
            unit_ordinal: 0,
            body: "manuscript-v2-revised".into(),
            embedding: vec![1.0, 0.0],
        }],
        ..coding_batch.clone()
    };
    let canonical_event_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(pool)
        .await
        .expect("canonical event count");
    let coding_receipt = semantic_store
        .project_semantic_batch(&coding_batch)
        .await
        .expect("project coding semantic unit");
    semantic_store
        .project_semantic_batch(&fiction_batch)
        .await
        .expect("project fiction semantic unit");
    semantic_store
        .finalize_semantic_watermark(&coding_batch)
        .await
        .expect("coding semantic watermark");
    semantic_store
        .finalize_semantic_watermark(&fiction_batch)
        .await
        .expect("fiction semantic watermark");

    let mut semantic_request = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    semantic_request.enabled_lanes = vec![LaneKind::Semantic];
    semantic_request.terms.semantic = Some(SemanticQueryTerms {
        model_provider: coding_batch.model_provider.clone(),
        model_name: coding_batch.model_name.clone(),
        model_revision: coding_batch.model_revision.clone(),
        projector_version: coding_batch.projector_version.clone(),
        memory_unit_policy: coding_batch.memory_unit_policy.clone(),
        entity_aggregation_policy: "entity-max-unit-v1".into(),
        coverage_policy: "distinct-entity-v1".into(),
        query_vector: vec![1.0, 0.0],
    });
    let semantic_response = store
        .execute_fast_hybrid_query(&semantic_request, &[])
        .await
        .expect("semantic query");
    assert_eq!(
        semantic_response,
        store
            .execute_fast_hybrid_query(&semantic_request, &[])
            .await
            .expect("repeat semantic query")
    );
    assert_eq!(
        semantic_response
            .results
            .iter()
            .map(|result| result.entity_id)
            .collect::<Vec<_>>(),
        vec![feature]
    );
    let semantic_result = &semantic_response.results[0];
    assert_eq!(semantic_result.matched_lanes, vec![LaneKind::Semantic]);
    assert_eq!(
        semantic_result
            .semantic_policy
            .as_ref()
            .expect("semantic policy")
            .model_revision,
        coding_batch.model_revision
    );
    assert_eq!(
        semantic_result
            .minimal_explanation
            .watermarks
            .projected_ledger_seq,
        coding_ledger
    );
    let mut unavailable_model = semantic_request.clone();
    unavailable_model
        .terms
        .semantic
        .as_mut()
        .expect("semantic terms")
        .model_revision = "fixture-model@missing".into();
    assert!(
        store
            .execute_fast_hybrid_query(&unavailable_model, &[])
            .await
            .expect("unavailable semantic model")
            .results
            .is_empty(),
        "a different model revision cannot reuse stored vectors"
    );
    semantic_request.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: coding_ledger,
        },
    };
    let semantic_asof = store
        .execute_hybrid_query(&semantic_request, &[], None)
        .await
        .expect("semantic AsOf query");
    assert_eq!(semantic_asof.results.len(), 1);
    assert_eq!(semantic_asof.results[0].entity_id, feature);
    assert_eq!(
        semantic_asof.results[0]
            .semantic_policy
            .as_ref()
            .expect("AsOf semantic policy")
            .projected_ledger_seq,
        coding_ledger
    );

    let projection_snapshot: Vec<(String, String, Vec<f32>)> = sqlx::query_as(
        "SELECT encode(smu.unit_id, 'hex'), smu.body, sme.embedding \
         FROM semantic_memory_units smu \
         JOIN semantic_memory_embeddings sme USING (unit_id) \
         ORDER BY smu.unit_id",
    )
    .fetch_all(pool)
    .await
    .expect("semantic snapshot");
    sqlx::query("DELETE FROM semantic_memory_embeddings")
        .execute(pool)
        .await
        .expect("delete embeddings");
    sqlx::query("DELETE FROM semantic_memory_units")
        .execute(pool)
        .await
        .expect("delete units");
    let rebuilt_coding = semantic_store
        .project_semantic_batch(&coding_batch)
        .await
        .expect("rebuild coding semantic unit");
    semantic_store
        .project_semantic_batch(&fiction_batch)
        .await
        .expect("rebuild fiction semantic unit");
    let rebuilt_snapshot: Vec<(String, String, Vec<f32>)> = sqlx::query_as(
        "SELECT encode(smu.unit_id, 'hex'), smu.body, sme.embedding \
         FROM semantic_memory_units smu \
         JOIN semantic_memory_embeddings sme USING (unit_id) \
         ORDER BY smu.unit_id",
    )
    .fetch_all(pool)
    .await
    .expect("rebuilt semantic snapshot");
    assert_eq!(projection_snapshot, rebuilt_snapshot);
    assert_eq!(coding_receipt.unit_ids, rebuilt_coding.unit_ids);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM events")
            .fetch_one(pool)
            .await
            .expect("canonical event recount"),
        canonical_event_count
    );

    let mut non_deterministic = coding_batch.clone();
    non_deterministic.units[0].embedding = vec![0.6, 0.8];
    assert!(
        semantic_store
            .project_semantic_batch(&non_deterministic)
            .await
            .is_err(),
        "one exact model revision cannot replay a different vector"
    );

    // A complete natural-language query is normalized into OR-connected
    // lexemes. The labels live on separate eligible entities, so the old
    // all-term plainto_tsquery behavior returned nothing.
    let mut partial_fts = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    partial_fts.enabled_lanes = vec![LaneKind::Fts];
    partial_fts.terms.fts_text = Some("Quest Component".into());
    let partial_fast = store
        .execute_fast_hybrid_query(&partial_fts, &[])
        .await
        .expect("partial-term Fast FTS");
    let partial_fast_ids: Vec<_> = partial_fast
        .results
        .iter()
        .map(|result| result.entity_id)
        .collect();
    assert!(partial_fast_ids.contains(&feature));
    assert!(partial_fast_ids.contains(&component));
    let partial_fast_repeat = store
        .execute_fast_hybrid_query(&partial_fts, &[])
        .await
        .expect("repeat partial-term Fast FTS");
    assert_eq!(partial_fast.results, partial_fast_repeat.results);

    partial_fts.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: coding_ledger,
        },
    };
    let partial_asof = store
        .execute_hybrid_query(&partial_fts, &[], None)
        .await
        .expect("partial-term AsOf FTS");
    let partial_asof_ids: Vec<_> = partial_asof
        .results
        .iter()
        .map(|result| result.entity_id)
        .collect();
    assert!(partial_asof_ids.contains(&feature));
    assert!(partial_asof_ids.contains(&component));

    // Base request: coding profile, project-A root, recursive, both entities
    let req = base_request(&["coding.external.reference"], &[0xB2], true, &[0xC0, 0xC1]);

    // ==================================================================
    // 1. Recursive permission: coding Quest + Component-Y
    // ==================================================================
    let resp = store
        .execute_fast_hybrid_query(&req, &[])
        .await
        .expect("recursive query");
    assert_eq!(resp.results.len(), 2, "recursive: both entities");

    // ==================================================================
    // 2. Nonrecursive permission: coding Quest only
    // ==================================================================
    let mut req_nr = req.clone();
    req_nr.filters.recursive_scopes = false;
    let resp_nr = store
        .execute_fast_hybrid_query(&req_nr, &[])
        .await
        .expect("nonrecursive query");
    assert_eq!(resp_nr.results.len(), 1, "nonrecursive: coding Quest only");
    assert_eq!(resp_nr.results[0].entity_id, feature);

    // ==================================================================
    // 3. Same-label fiction Quest excluded from coding profile
    // ==================================================================
    let mut req_q = req.clone();
    req_q.terms.entity_ids = vec![fiction_quest];
    let resp_q = store
        .execute_fast_hybrid_query(&req_q, &[])
        .await
        .expect("quest query");
    assert_eq!(
        resp_q.results.len(),
        0,
        "fiction Quest must not appear in coding"
    );

    // ==================================================================
    // 4. Type constraint (code:lifecycle): only coding Quest
    // ==================================================================
    let mut req_tc = req.clone();
    req_tc.filters.type_constraints = vec![FacetConstraint {
        facet: "code:lifecycle".into(),
        allowed_values: vec![serde_json::json!("code:superseded")],
    }];
    let resp_tc = store
        .execute_fast_hybrid_query(&req_tc, &[])
        .await
        .expect("type constraint query");
    assert_eq!(
        resp_tc.results.len(),
        1,
        "only coding Quest has code:lifecycle"
    );
    assert_eq!(resp_tc.results[0].entity_id, feature);

    req_tc.filters.type_constraints[0].allowed_values = vec![serde_json::json!("code:verified")];
    let wrong_type = store
        .execute_fast_hybrid_query(&req_tc, &[])
        .await
        .expect("wrong type value query");
    assert!(
        wrong_type.results.is_empty(),
        "type constraints must compare allowed values, not facet presence"
    );

    // ==================================================================
    // 5. canonical_assertions_only
    // ==================================================================
    let mut req_ca = req.clone();
    req_ca.filters.canonical_assertions_only = true;
    let resp_ca = store
        .execute_fast_hybrid_query(&req_ca, &[])
        .await
        .expect("canonical query");
    assert_eq!(
        resp_ca.results.len(),
        1,
        "only coding Quest has canonical assertion"
    );
    assert_eq!(resp_ca.results[0].entity_id, feature);

    // ==================================================================
    // 6. Exact dedup
    // ==================================================================
    let mut req_dup = req.clone();
    req_dup.terms.entity_ids = vec![feature, feature];
    let resp_dup = store
        .execute_fast_hybrid_query(&req_dup, &[])
        .await
        .expect("dedup query");
    assert_eq!(resp_dup.results.len(), 1, "duplicate entity deduped");

    // ==================================================================
    // 7. Minimal vs detailed evidence
    // ==================================================================
    assert!(
        resp.results[0].detailed_explanation.is_none(),
        "minimal by default"
    );
    assert!(
        !resp.results[0]
            .minimal_explanation
            .source_identity
            .is_empty()
    );
    assert!(
        !resp.results[0]
            .minimal_explanation
            .authority_method
            .is_empty()
    );
    assert_eq!(
        resp.results[0].minimal_explanation.profile,
        "coding.external.reference"
    );
    assert!(
        resp.results[0]
            .minimal_explanation
            .watermarks
            .canonical_ledger_seq
            > 0,
        "canonical watermark > 0"
    );
    assert!(!resp.results[0].minimal_explanation.watermarks.is_stale);

    let mut req_d = req.clone();
    req_d.explanation = ExplanationLevel::Detailed;
    let resp_d = store
        .execute_fast_hybrid_query(&req_d, &[])
        .await
        .expect("detailed query");
    assert!(
        resp_d.results[0].detailed_explanation.is_some(),
        "detailed when requested"
    );
    let det = resp_d.results[0].detailed_explanation.as_ref().unwrap();
    assert!(!det.lane_ranks.is_empty(), "lane ranks present in detailed");
    assert_eq!(det.fusion_policy_version, FusionPolicy::default().version());

    // ==================================================================
    // 8. Result truncation
    // ==================================================================
    let mut req_t = req.clone();
    req_t.budget.max_results = 1;
    let resp_t = store
        .execute_fast_hybrid_query(&req_t, &[])
        .await
        .expect("truncated query");
    assert_eq!(resp_t.results.len(), 1);
    assert!(resp_t.truncated);
    assert!(resp_t.truncation_reasons.iter().any(|r| r == "max_results"));

    // ==================================================================
    // 9. Repeatability
    // ==================================================================
    let resp2 = store
        .execute_fast_hybrid_query(&req, &[])
        .await
        .expect("repeat query");
    assert_eq!(resp, resp2, "same query must produce same response");

    // ==================================================================
    // 10. Non-Fast rejected
    // ==================================================================
    let mut req_nf = req.clone();
    req_nf.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence { ledger: 1 },
    };
    assert!(
        store.execute_fast_hybrid_query(&req_nf, &[]).await.is_err(),
        "non-Fast must be rejected"
    );

    // ==================================================================
    // 11. Graph lane: coding start C0 returns C1, not C0, not truncated
    // ==================================================================
    let mut req_graph = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    req_graph.enabled_lanes = vec![LaneKind::Graph];
    req_graph.terms.graph_starts = vec![feature];

    let resp_graph = store
        .execute_fast_hybrid_query(&req_graph, &[])
        .await
        .expect("graph query");
    assert_eq!(resp_graph.results.len(), 1, "graph from C0 finds C1");
    assert_eq!(resp_graph.results[0].entity_id, component);
    assert!(
        resp_graph.results.iter().all(|r| r.entity_id != feature),
        "start C0 must not be returned"
    );
    assert!(!resp_graph.truncated, "not truncated at default depth");

    // ==================================================================
    // 11b. Graph Detailed: path [C0,C1] depth 1; Minimal has no detailed
    // ==================================================================
    let mut req_graph_d = req_graph.clone();
    req_graph_d.explanation = ExplanationLevel::Detailed;

    let resp_graph_d = store
        .execute_fast_hybrid_query(&req_graph_d, &[])
        .await
        .expect("graph detailed");
    let det_g = resp_graph_d.results[0]
        .detailed_explanation
        .as_ref()
        .expect("detailed present");
    assert_eq!(det_g.graph_paths.len(), 1, "one path");
    assert_eq!(det_g.graph_paths[0].depth, 1, "depth 1");
    assert_eq!(
        det_g.graph_paths[0].path,
        vec![feature, component],
        "path is [C0, C1]"
    );
    assert!(
        resp_graph.results[0].detailed_explanation.is_none(),
        "minimal mode has no detailed"
    );

    // ==================================================================
    // 11c. Exact+Fts+Graph: C1 with all three matched lanes, reproducible
    // ==================================================================
    let mut req_efg = base_request(&["coding.external.reference"], &[0xB2], true, &[0xC1]);
    req_efg.enabled_lanes = vec![LaneKind::Exact, LaneKind::Fts, LaneKind::Graph];
    req_efg.terms.fts_text = Some("Component".into());
    req_efg.terms.graph_starts = vec![feature];
    req_efg.explanation = ExplanationLevel::Detailed;

    let resp_efg = store
        .execute_fast_hybrid_query(&req_efg, &[])
        .await
        .expect("exact+fts+graph");
    assert_eq!(resp_efg.results.len(), 1, "C1 deduped");
    assert_eq!(resp_efg.results[0].entity_id, component);
    let lanes = &resp_efg.results[0].matched_lanes;
    assert!(lanes.contains(&LaneKind::Exact), "Exact matched");
    assert!(lanes.contains(&LaneKind::Fts), "FTS matched");
    assert!(lanes.contains(&LaneKind::Graph), "Graph matched");
    let ranked_lanes: Vec<_> = resp_efg.results[0]
        .detailed_explanation
        .as_ref()
        .expect("multi-lane detailed evidence")
        .lane_ranks
        .iter()
        .map(|rank| rank.lane)
        .collect();
    assert_eq!(
        ranked_lanes,
        vec![LaneKind::Exact, LaneKind::Fts, LaneKind::Graph]
    );

    let resp_efg2 = store
        .execute_fast_hybrid_query(&req_efg, &[])
        .await
        .expect("exact+fts+graph repeat");
    assert_eq!(resp_efg, resp_efg2, "reproducible");

    // ==================================================================
    // 11d. Coding-only permissions: fiction C8 start returns nothing
    // ==================================================================
    let mut req_c8_coding = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    req_c8_coding.enabled_lanes = vec![LaneKind::Graph];
    req_c8_coding.terms.graph_starts = vec![fiction_quest];

    let resp_c8_coding = store
        .execute_fast_hybrid_query(&req_c8_coding, &[])
        .await
        .expect("fiction start coding-only");
    assert!(
        resp_c8_coding.results.is_empty(),
        "fiction C8 not eligible under coding-only permissions"
    );

    // ==================================================================
    // 11e. Mixed profiles: fiction C8 -> coding C1 via bridge relation
    // ==================================================================
    let mut req_mixed_g = base_request(
        &["coding.external.reference", "fiction.reference"],
        &[0xB2, 0xF1],
        true,
        &[],
    );
    req_mixed_g.enabled_lanes = vec![LaneKind::Graph];
    req_mixed_g.terms.graph_starts = vec![fiction_quest];

    let resp_mixed_g = store
        .execute_fast_hybrid_query(&req_mixed_g, &[])
        .await
        .expect("mixed graph");
    assert!(
        resp_mixed_g
            .results
            .iter()
            .any(|r| r.entity_id == component),
        "C1 reachable from fiction C8 via bridge"
    );
    assert!(
        resp_mixed_g
            .results
            .iter()
            .all(|r| r.entity_id != fiction_quest),
        "start C8 not returned"
    );

    // ==================================================================
    // 11f. Tamper active_relations predicate: canonical revalidation rejects
    // ==================================================================
    let relation_uuid = uuid_from_seed(0xE0);
    sqlx::query("UPDATE active_relations SET predicate = 'WRONG' WHERE relation_id = $1")
        .bind(relation_uuid)
        .execute(pool)
        .await
        .expect("tamper predicate");

    let resp_tamper = store
        .execute_fast_hybrid_query(&req_graph, &[])
        .await
        .expect("tampered graph query");
    assert!(
        resp_tamper.results.iter().all(|r| r.entity_id != component),
        "tampered edge must fail canonical revalidation"
    );

    // Restore
    sqlx::query("UPDATE active_relations SET predicate = 'code:impacts' WHERE relation_id = $1")
        .bind(relation_uuid)
        .execute(pool)
        .await
        .expect("restore predicate");

    let resp_restore = store
        .execute_fast_hybrid_query(&req_graph, &[])
        .await
        .expect("restored graph query");
    assert!(
        resp_restore
            .results
            .iter()
            .any(|r| r.entity_id == component),
        "C1 found after restore"
    );

    // ==================================================================
    // 12. Applied budget and fusion version
    // ==================================================================
    assert_eq!(
        resp.fusion_policy_version,
        FusionPolicy::default().version()
    );
    assert_eq!(
        resp.applied_budget.max_results,
        QueryBudget::default().max_results
    );

    // ==================================================================
    // 13. Exact+Tag+FTS combined: coding Quest once, all three lanes
    // ==================================================================
    let mut req_multi = base_request(&["coding.external.reference"], &[0xB2], true, &[0xC0]);
    req_multi.enabled_lanes = vec![LaneKind::Exact, LaneKind::Tag, LaneKind::Fts];
    req_multi.terms.facet_constraints = vec![FacetConstraint {
        facet: "code:lifecycle".into(),
        allowed_values: vec![serde_json::json!("code:superseded")],
    }];
    req_multi.terms.fts_text = Some("Quest".into());

    let resp_multi = store
        .execute_fast_hybrid_query(&req_multi, &[])
        .await
        .expect("multi-lane query");
    assert_eq!(resp_multi.results.len(), 1, "coding Quest deduped to one");
    let r = &resp_multi.results[0];
    assert_eq!(r.entity_id, feature);
    assert!(
        r.matched_lanes.contains(&LaneKind::Exact),
        "Exact lane matched"
    );
    assert!(r.matched_lanes.contains(&LaneKind::Tag), "Tag lane matched");
    assert!(r.matched_lanes.contains(&LaneKind::Fts), "FTS lane matched");

    // Reproducible fused score and order
    let resp_multi2 = store
        .execute_fast_hybrid_query(&req_multi, &[])
        .await
        .expect("multi-lane repeat");
    assert_eq!(resp_multi, resp_multi2, "multi-lane must be reproducible");

    // ==================================================================
    // 14. FTS same-label fiction Quest excluded (coding-only permission)
    // ==================================================================
    let mut req_fts = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    req_fts.enabled_lanes = vec![LaneKind::Fts];
    req_fts.terms.fts_text = Some("Quest".into());

    let resp_fts = store
        .execute_fast_hybrid_query(&req_fts, &[])
        .await
        .expect("FTS-only query");
    assert!(
        resp_fts
            .results
            .iter()
            .all(|r| r.entity_id != fiction_quest),
        "fiction Quest must not appear in coding-only FTS"
    );
    assert!(
        resp_fts.results.iter().any(|r| r.entity_id == feature),
        "coding Quest should appear via FTS"
    );

    // ==================================================================
    // 15. Mixed profiles: both Quest entities deterministically
    // ==================================================================
    let mut req_mixed = base_request(
        &["coding.external.reference", "fiction.reference"],
        &[0xB2, 0xF1], // project-A + world
        true,
        &[0xC0, 0xC8], // both Quests
    );
    req_mixed.enabled_lanes = vec![LaneKind::Exact];
    let resp_mixed = store
        .execute_fast_hybrid_query(&req_mixed, &[])
        .await
        .expect("mixed query");
    let ids: Vec<_> = resp_mixed.results.iter().map(|r| r.entity_id).collect();
    assert!(ids.contains(&feature), "coding Quest present");
    assert!(ids.contains(&fiction_quest), "fiction Quest present");

    // Deterministic order: repeat must match
    let resp_mixed2 = store
        .execute_fast_hybrid_query(&req_mixed, &[])
        .await
        .expect("mixed repeat");
    assert_eq!(
        resp_mixed, resp_mixed2,
        "mixed results must be reproducible"
    );

    // ==================================================================
    // 16. Tampered tag projection rejected by canonical revalidation
    // ==================================================================
    // Save original value, tamper, query, restore.
    let original_value: serde_json::Value = sqlx::query_scalar(
        "SELECT value FROM current_state_facets \
         WHERE entity_id = $1 AND facet = 'code:lifecycle'",
    )
    .bind(feature.as_uuid())
    .fetch_one(pool)
    .await
    .expect("get original facet value");

    sqlx::query(
        "UPDATE current_state_facets SET value = '\"TAMPERED\"'::jsonb \
         WHERE entity_id = $1 AND facet = 'code:lifecycle'",
    )
    .bind(feature.as_uuid())
    .execute(pool)
    .await
    .expect("tamper facet value");

    let mut req_tag = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    req_tag.enabled_lanes = vec![LaneKind::Tag];
    req_tag.terms.facet_constraints = vec![FacetConstraint {
        facet: "code:lifecycle".into(),
        allowed_values: vec![serde_json::json!("code:superseded")],
    }];
    let resp_tag = store
        .execute_fast_hybrid_query(&req_tag, &[])
        .await
        .expect("tag query with tampered projection");
    assert!(
        resp_tag.results.iter().all(|r| r.entity_id != feature),
        "tampered facet value must be rejected by canonical revalidation"
    );

    // Restore original value
    sqlx::query(
        "UPDATE current_state_facets SET value = $1 \
         WHERE entity_id = $2 AND facet = 'code:lifecycle'",
    )
    .bind(&original_value)
    .bind(feature.as_uuid())
    .execute(pool)
    .await
    .expect("restore facet value");

    // Verify restored
    let req_tag2 = req_tag.clone();
    let resp_tag2 = store
        .execute_fast_hybrid_query(&req_tag2, &[])
        .await
        .expect("tag query after restore");
    assert!(
        resp_tag2.results.iter().any(|r| r.entity_id == feature),
        "coding Quest must match Tag after restore"
    );

    // ==================================================================
    // 17. External candidates: stale, fresh+permitted, fresh+private, dup
    // ==================================================================
    let ext_stale = ExternalCandidate {
        entity_id: feature,
        projection_name: "test-ext".into(),
        canonical_watermark: coding_ledger,
        projected_watermark: coding_ledger - 1,
    };
    let ext_pg_stale = ExternalCandidate {
        entity_id: feature,
        projection_name: "test-ext".into(),
        canonical_watermark: coding_ledger - 1,
        projected_watermark: coding_ledger - 1,
    };
    let ext_fresh = ExternalCandidate {
        entity_id: feature,
        projection_name: "test-ext".into(),
        canonical_watermark: coding_ledger + 1,
        projected_watermark: coding_ledger + 1,
    };
    let ext_fresh_dup = ExternalCandidate {
        entity_id: feature,
        projection_name: "test-ext-2".into(),
        canonical_watermark: coding_ledger,
        projected_watermark: coding_ledger,
    };
    let ext_component = ExternalCandidate {
        entity_id: component,
        projection_name: "test-ext".into(),
        canonical_watermark: coding_ledger,
        projected_watermark: coding_ledger,
    };
    let ext_private = ExternalCandidate {
        entity_id: fiction_quest,
        projection_name: "test-ext".into(),
        canonical_watermark: coding_ledger + 2,
        projected_watermark: coding_ledger + 2,
    };

    // External without External lane → error
    let req_ext_no_lane = req.clone();
    assert!(
        store
            .execute_fast_hybrid_query(&req_ext_no_lane, std::slice::from_ref(&ext_fresh))
            .await
            .is_err(),
        "external candidates without External lane must error"
    );

    // External with lane: stale omitted, fresh+permitted included,
    // fresh+private omitted, dup uses conservative min
    let mut req_ext = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    req_ext.enabled_lanes = vec![LaneKind::External];

    let resp_ext = store
        .execute_fast_hybrid_query(
            &req_ext,
            &[
                ext_component,
                ext_stale.clone(),
                ext_pg_stale.clone(),
                ext_fresh.clone(),
                ext_fresh_dup.clone(),
                ext_private.clone(),
            ],
        )
        .await
        .expect("external query");
    let ids: Vec<_> = resp_ext.results.iter().map(|r| r.entity_id).collect();
    assert_eq!(
        ids,
        vec![component, feature],
        "fresh permitted candidates preserve external rank order"
    );
    assert!(
        !ids.contains(&fiction_quest),
        "fresh private external omitted"
    );
    // Conservative watermark: dup should use min(projected) from both candidates
    let ext_result = resp_ext
        .results
        .iter()
        .find(|r| r.entity_id == feature)
        .expect("coding Quest present");
    assert_eq!(ext_result.matched_lanes, vec![LaneKind::External]);
    assert_eq!(
        ext_result
            .minimal_explanation
            .watermarks
            .projected_ledger_seq,
        coding_ledger,
        "duplicate external rows use the conservative projected boundary"
    );

    // Stale-only external: coding Quest omitted from external lane
    let req_stale_only = req_ext.clone();
    let resp_stale = store
        .execute_fast_hybrid_query(&req_stale_only, &[ext_stale, ext_pg_stale])
        .await
        .expect("stale-only external");
    assert!(
        resp_stale.results.iter().all(|r| r.entity_id != feature),
        "self-stale and PostgreSQL-boundary-stale external candidates must be omitted"
    );

    // ==================================================================
    // 18. FTS watermark stale when projected < canonical
    // ==================================================================
    // Lower search_documents watermark
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = projected_ledger_seq - 1 \
         WHERE projection_name = 'search_documents' \
           AND space_id = $1 \
           AND profile_namespace = 'coding.external.reference'",
    )
    .bind(sid(0xA0).as_uuid())
    .execute(pool)
    .await
    .expect("lower search watermark");

    let resp_fts_stale = store
        .execute_fast_hybrid_query(&req_fts, &[])
        .await
        .expect("FTS with stale watermark");
    let coding_result = resp_fts_stale
        .results
        .iter()
        .find(|r| r.entity_id == feature)
        .expect("coding Quest in FTS results");
    assert!(
        coding_result.minimal_explanation.watermarks.is_stale,
        "FTS result must be stale when search_documents watermark < canonical"
    );

    // Restore watermark
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = canonical_ledger_seq \
         WHERE projection_name = 'search_documents' \
           AND space_id = $1 \
           AND profile_namespace = 'coding.external.reference'",
    )
    .bind(sid(0xA0).as_uuid())
    .execute(pool)
    .await
    .expect("restore search watermark");

    // ==================================================================
    // 19. Detailed with all matched lanes
    // ==================================================================
    let mut req_multi_d = req_multi.clone();
    req_multi_d.explanation = ExplanationLevel::Detailed;

    let resp_multi_d = store
        .execute_fast_hybrid_query(&req_multi_d, &[])
        .await
        .expect("detailed multi-lane");
    let det = resp_multi_d.results[0]
        .detailed_explanation
        .as_ref()
        .expect("detailed explanation present");
    let ranked_lanes: Vec<_> = det.lane_ranks.iter().map(|lr| lr.lane).collect();
    assert!(
        ranked_lanes.contains(&LaneKind::Exact),
        "Exact in detailed ranks"
    );
    assert!(
        ranked_lanes.contains(&LaneKind::Tag),
        "Tag in detailed ranks"
    );
    assert!(
        ranked_lanes.contains(&LaneKind::Fts),
        "Fts in detailed ranks"
    );

    // Minimal mode has no detailed
    assert!(
        resp_multi.results[0].detailed_explanation.is_none(),
        "minimal mode has no detailed"
    );

    // ==================================================================
    // 20. Fresh consistency outcomes and reconciler ordering
    // ==================================================================
    let generic_fast = store
        .execute_hybrid_query(&req, &[], None)
        .await
        .expect("generic Fast query");
    assert_eq!(generic_fast, resp, "generic Fast preserves Fast behavior");

    let mut fresh_empty_req = req.clone();
    fresh_empty_req.consistency = QueryConsistency::Fresh { sources: vec![] };
    let fresh_empty = store
        .execute_hybrid_query(&fresh_empty_req, &[], None)
        .await
        .expect("empty-source Fresh query");
    assert_eq!(fresh_empty.results, resp.results);
    assert_eq!(
        fresh_empty.consistency,
        ConsistencyOutcome::FreshEstablished {
            reconciled_sources: vec![]
        }
    );

    let requested_sources = vec!["source-a".to_string(), "source-b".to_string()];
    let mut fresh_req = req.clone();
    fresh_req.consistency = QueryConsistency::Fresh {
        sources: requested_sources.clone(),
    };
    let unavailable = store
        .execute_hybrid_query(&fresh_req, &[], None)
        .await
        .expect("Fresh query without reconciler");
    assert_eq!(unavailable.results, resp.results);
    assert!(matches!(
        unavailable.consistency,
        ConsistencyOutcome::FreshUnavailable { .. }
    ));

    let success_calls = Arc::new(Mutex::new(Vec::new()));
    let success_reconciler = RecordingReconciler {
        calls: Arc::clone(&success_calls),
        fail_on: None,
    };
    let established = store
        .execute_hybrid_query(&fresh_req, &[], Some(&success_reconciler))
        .await
        .expect("successful Fresh query");
    assert_eq!(established.results, resp.results);
    assert_eq!(
        established.consistency,
        ConsistencyOutcome::FreshEstablished {
            reconciled_sources: requested_sources.clone()
        }
    );
    assert_eq!(
        *success_calls.lock().expect("success calls lock"),
        requested_sources
    );

    let failure_calls = Arc::new(Mutex::new(Vec::new()));
    let failure_reconciler = RecordingReconciler {
        calls: Arc::clone(&failure_calls),
        fail_on: Some("source-b".into()),
    };
    let mut failing_req = req.clone();
    failing_req.consistency = QueryConsistency::Fresh {
        sources: vec!["source-a".into(), "source-b".into(), "source-c".into()],
    };
    let failed_fresh = store
        .execute_hybrid_query(&failing_req, &[], Some(&failure_reconciler))
        .await
        .expect("failed Fresh reconciliation still returns latest-known results");
    assert_eq!(failed_fresh.results, resp.results);
    match failed_fresh.consistency {
        ConsistencyOutcome::FreshUnavailable { reason } => {
            assert!(reason.contains("source-b"));
        }
        other => panic!("failed reconciliation claimed freshness: {other:?}"),
    }
    assert_eq!(
        *failure_calls.lock().expect("failure calls lock"),
        vec!["source-a".to_string(), "source-b".to_string()]
    );

    // ==================================================================
    // 21. AsOf canonical reconstruction by ledger and source revision
    // ==================================================================
    let registered_ledger = event_ledger(pool, 0x08).await;
    let requested_ledger = event_ledger(pool, 0x0A).await;
    let proposed_ledger = event_ledger(pool, 0x0D).await;
    let promoted_ledger = event_ledger(pool, 0x0E).await;
    let relation_ledger = event_ledger(pool, 0x10).await;
    let superseded_ledger = event_ledger(pool, 0x11).await;

    let mut asof_exact = base_request(&["coding.external.reference"], &[0xB2], true, &[0xC0]);
    asof_exact.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: registered_ledger - 1,
        },
    };
    let before_registration = store
        .execute_hybrid_query(&asof_exact, &[], None)
        .await
        .expect("AsOf before registration");
    assert!(before_registration.results.is_empty());
    assert_eq!(
        before_registration.consistency,
        ConsistencyOutcome::AsOfResolved {
            boundary_ledger: registered_ledger - 1
        }
    );

    asof_exact.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: registered_ledger,
        },
    };
    let at_registration = store
        .execute_hybrid_query(&asof_exact, &[], None)
        .await
        .expect("AsOf at registration");
    assert_eq!(at_registration.results.len(), 1);
    let registration_wm = &at_registration.results[0].minimal_explanation.watermarks;
    assert_eq!(registration_wm.canonical_ledger_seq, registered_ledger);
    assert_eq!(registration_wm.projected_ledger_seq, registered_ledger);
    assert!(!registration_wm.is_stale);

    let mut asof_tag = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    asof_tag.enabled_lanes = vec![LaneKind::Tag];
    asof_tag.terms.facet_constraints = vec![FacetConstraint {
        facet: "code:lifecycle".into(),
        allowed_values: vec![serde_json::json!("code:requested")],
    }];
    asof_tag.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: requested_ledger,
        },
    };
    let requested_tag = store
        .execute_hybrid_query(&asof_tag, &[], None)
        .await
        .expect("historical requested Tag");
    assert_eq!(requested_tag.results[0].entity_id, feature);

    asof_tag.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: superseded_ledger,
        },
    };
    let superseded_tag = store
        .execute_hybrid_query(&asof_tag, &[], None)
        .await
        .expect("latest facet excludes old Tag value");
    assert!(superseded_tag.results.is_empty());

    let mut asof_fts = asof_tag.clone();
    asof_fts.enabled_lanes = vec![LaneKind::Fts];
    asof_fts.terms.facet_constraints.clear();
    asof_fts.terms.fts_text = Some("requested".into());
    asof_fts.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: requested_ledger,
        },
    };
    let requested_fts = store
        .execute_hybrid_query(&asof_fts, &[], None)
        .await
        .expect("historical FTS requested");
    assert!(requested_fts.results.iter().any(|r| r.entity_id == feature));
    asof_fts.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: superseded_ledger,
        },
    };
    let superseded_fts = store
        .execute_hybrid_query(&asof_fts, &[], None)
        .await
        .expect("historical FTS uses latest facet only");
    assert!(superseded_fts.results.is_empty());

    asof_tag.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::SourceRevision {
            source_identity: "openspec://coding-external-reference".into(),
            source_revision: "change:v1".into(),
        },
    };
    let source_boundary = store
        .execute_hybrid_query(&asof_tag, &[], None)
        .await
        .expect("source-revision AsOf");
    assert_eq!(
        source_boundary.consistency,
        ConsistencyOutcome::AsOfResolved {
            boundary_ledger: requested_ledger
        }
    );
    assert_eq!(source_boundary.results[0].entity_id, feature);

    let mut asof_canonical = asof_exact.clone();
    asof_canonical.filters.canonical_assertions_only = true;
    asof_canonical.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: proposed_ledger,
        },
    };
    assert!(
        store
            .execute_hybrid_query(&asof_canonical, &[], None)
            .await
            .expect("pre-promotion canonical filter")
            .results
            .is_empty()
    );
    asof_canonical.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: promoted_ledger,
        },
    };
    assert_eq!(
        store
            .execute_hybrid_query(&asof_canonical, &[], None)
            .await
            .expect("post-promotion canonical filter")
            .results[0]
            .entity_id,
        feature
    );

    let mut asof_graph = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    asof_graph.enabled_lanes = vec![LaneKind::Graph];
    asof_graph.terms.graph_starts = vec![feature];
    asof_graph.explanation = ExplanationLevel::Detailed;
    asof_graph.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: relation_ledger - 1,
        },
    };
    assert!(
        store
            .execute_hybrid_query(&asof_graph, &[], None)
            .await
            .expect("graph before relation")
            .results
            .is_empty()
    );
    asof_graph.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: relation_ledger,
        },
    };
    let graph_at_relation = store
        .execute_hybrid_query(&asof_graph, &[], None)
        .await
        .expect("graph at relation boundary");
    assert_eq!(graph_at_relation.results[0].entity_id, component);
    assert_eq!(
        graph_at_relation.results[0]
            .detailed_explanation
            .as_ref()
            .expect("historical graph details")
            .graph_paths[0]
            .path,
        vec![feature, component]
    );

    let global_ledger: i64 = sqlx::query_scalar("SELECT MAX(ledger_sequence) FROM events")
        .fetch_one(pool)
        .await
        .expect("global ledger");
    assert!(global_ledger > superseded_ledger);
    asof_exact.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: global_ledger,
        },
    };
    assert_eq!(
        store
            .execute_hybrid_query(&asof_exact, &[], None)
            .await
            .expect("global ledger after coding profile max")
            .results[0]
            .entity_id,
        feature
    );
    asof_exact.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: global_ledger + 1,
        },
    };
    assert!(
        store
            .execute_hybrid_query(&asof_exact, &[], None)
            .await
            .is_err()
    );

    let mut asof_external = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    asof_external.enabled_lanes = vec![LaneKind::External];
    asof_external.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence {
            ledger: global_ledger,
        },
    };
    assert!(
        store
            .execute_hybrid_query(&asof_external, &[], None)
            .await
            .is_err()
    );

    // ==================================================================
    // 22. Append extra coding relations for graph budget tests
    // ==================================================================
    let space_s = uuid_from_seed(0xA0).to_string();
    let c0_s = uuid_from_seed(0xC0).to_string();
    let c1_s = uuid_from_seed(0xC1).to_string();
    let c8_s = uuid_from_seed(0xC8).to_string();
    let b2_s = uuid_from_seed(0xB2).to_string();
    let b4_s = uuid_from_seed(0xB4).to_string();

    // Second C0 -> C1 (distinct relation ID E1, predicate code:impacts)
    let r2_sub: PackEventSubmission = serde_json::from_str(
        &serde_json::json!({
            "protocol_version": 1,
            "pack_ref": {"pack_id": "coding.external.reference", "pack_version": "0.1.0"},
            "envelope": {
                "event_id": uuid_from_seed(0x41).to_string(),
                "producer_id": "test-graph-extra",
                "idempotency_key": "graph-rel-c0c1-extra",
                "space": space_s, "scope": b2_s, "entity": c0_s,
                "profile": "coding.external.reference",
                "occurred_at": "2023-11-14T22:30:00Z",
                "source": "structure://test-graph",
                "source_revision": "graph-v1",
                "provenance": {"actor": "test", "method": "deterministic", "confidence": 1.0},
                "event": {"type": "relation_activated", "payload_version": 1,
                    "relation": uuid_from_seed(0xE1).to_string(),
                    "subject": c0_s, "predicate": "code:impacts",
                    "object": c1_s, "object_space": space_s,
                    "object_profile": "coding.external.reference"}
            }
        })
        .to_string(),
    )
    .expect("deserialize r2");
    store
        .append_pack_event(&r2_sub, &coding_m)
        .await
        .expect("append r2");

    // C1 -> C8 (relation E2, predicate code:impacts, object_profile fiction.reference)
    let r3_sub: PackEventSubmission = serde_json::from_str(
        &serde_json::json!({
            "protocol_version": 1,
            "pack_ref": {"pack_id": "coding.external.reference", "pack_version": "0.1.0"},
            "envelope": {
                "event_id": uuid_from_seed(0x42).to_string(),
                "producer_id": "test-graph-extra",
                "idempotency_key": "graph-rel-c1c8-extra",
                "space": space_s, "scope": b4_s, "entity": c1_s,
                "profile": "coding.external.reference",
                "occurred_at": "2023-11-14T22:31:00Z",
                "source": "structure://test-graph",
                "source_revision": "graph-v2",
                "provenance": {"actor": "test", "method": "deterministic", "confidence": 1.0},
                "event": {"type": "relation_activated", "payload_version": 1,
                    "relation": uuid_from_seed(0xE2).to_string(),
                    "subject": c1_s, "predicate": "code:impacts",
                    "object": c8_s, "object_space": space_s,
                    "object_profile": "fiction.reference"}
            }
        })
        .to_string(),
    )
    .expect("deserialize r3");
    store
        .append_pack_event(&r3_sub, &coding_m)
        .await
        .expect("append r3");

    // ==================================================================
    // 21. max_graph_depth=1: C1 returned, C8 not, truncated
    // ==================================================================
    let mut req_gd1 = base_request(
        &["coding.external.reference", "fiction.reference"],
        &[0xB2, 0xF1],
        true,
        &[],
    );
    req_gd1.enabled_lanes = vec![LaneKind::Graph];
    req_gd1.terms.graph_starts = vec![feature];
    req_gd1.explanation = ExplanationLevel::Detailed;
    req_gd1.budget.max_graph_depth = 1;

    let resp_gd1 = store
        .execute_fast_hybrid_query(&req_gd1, &[])
        .await
        .expect("depth-1 graph");
    let gd1_ids: Vec<_> = resp_gd1.results.iter().map(|r| r.entity_id).collect();
    assert!(gd1_ids.contains(&component), "C1 at depth 1");
    assert!(!gd1_ids.contains(&fiction_quest), "C8 not at depth 1");
    assert!(resp_gd1.truncated, "truncated at depth 1");
    assert!(
        resp_gd1
            .truncation_reasons
            .iter()
            .any(|r| r == "max_graph_depth"),
        "max_graph_depth reason present"
    );
    assert_eq!(resp_gd1.applied_budget.max_graph_depth, 1);

    // ==================================================================
    // 22. Default depth: C1 and C8 returned, C8 path [C0,C1,C8]
    // ==================================================================
    let mut req_gd2 = req_gd1.clone();
    req_gd2.budget = QueryBudget::default();
    req_gd2.enabled_lanes = vec![LaneKind::Graph];
    req_gd2.explanation = ExplanationLevel::Detailed;

    let resp_gd2 = store
        .execute_fast_hybrid_query(&req_gd2, &[])
        .await
        .expect("default-depth graph");
    let gd2_ids: Vec<_> = resp_gd2.results.iter().map(|r| r.entity_id).collect();
    assert!(gd2_ids.contains(&component), "C1 present");
    assert!(gd2_ids.contains(&fiction_quest), "C8 present");

    let c8_res = resp_gd2
        .results
        .iter()
        .find(|r| r.entity_id == fiction_quest)
        .expect("C8 result");
    let c8_det = c8_res.detailed_explanation.as_ref().expect("C8 detailed");
    assert_eq!(c8_det.graph_paths.len(), 1, "one path to C8");
    assert_eq!(c8_det.graph_paths[0].depth, 2, "C8 at depth 2");
    assert_eq!(
        c8_det.graph_paths[0].path,
        vec![feature, component, fiction_quest],
        "C8 path is [C0, C1, C8]"
    );

    // ==================================================================
    // 23. max_graph_nodes=1: no neighbor returned, truncated
    // ==================================================================
    let mut req_gn1 = req_gd1.clone();
    req_gn1.budget = QueryBudget::default();
    req_gn1.budget.max_graph_nodes = 1;
    req_gn1.budget.max_graph_depth = 3;

    let resp_gn1 = store
        .execute_fast_hybrid_query(&req_gn1, &[])
        .await
        .expect("nodes-1 graph");
    assert!(
        resp_gn1
            .results
            .iter()
            .all(|r| r.entity_id != component && r.entity_id != fiction_quest),
        "no neighbor when max_graph_nodes=1"
    );
    assert!(resp_gn1.truncated, "truncated with max_graph_nodes=1");
    assert!(
        resp_gn1
            .truncation_reasons
            .iter()
            .any(|r| r == "max_graph_nodes"),
        "max_graph_nodes reason"
    );
    assert_eq!(resp_gn1.applied_budget.max_graph_nodes, 1);

    // ==================================================================
    // 24. max_graph_edges=1 coding-only: detects 2 edges, returns C1, truncated
    // ==================================================================
    let mut req_ge1 = base_request(&["coding.external.reference"], &[0xB2], true, &[]);
    req_ge1.enabled_lanes = vec![LaneKind::Graph];
    req_ge1.terms.graph_starts = vec![feature];
    req_ge1.budget.max_graph_edges = 1;

    let resp_ge1 = store
        .execute_fast_hybrid_query(&req_ge1, &[])
        .await
        .expect("edges-1 graph");
    let ge1_ids: Vec<_> = resp_ge1.results.iter().map(|r| r.entity_id).collect();
    assert!(
        ge1_ids.iter().all(|id| *id == component),
        "at most C1 with edge budget 1"
    );
    assert!(resp_ge1.truncated, "truncated with max_graph_edges=1");
    assert!(
        resp_ge1
            .truncation_reasons
            .iter()
            .any(|r| r == "max_graph_edges"),
        "max_graph_edges reason"
    );
    assert_eq!(resp_ge1.applied_budget.max_graph_edges, 1);

    // ==================================================================
    // 25. Lower active_relations watermark: Graph result stale, then restore
    // ==================================================================
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = projected_ledger_seq - 1 \
         WHERE projection_name = 'active_relations' \
           AND space_id = $1 \
           AND profile_namespace = 'coding.external.reference'",
    )
    .bind(sid(0xA0).as_uuid())
    .execute(pool)
    .await
    .expect("lower relations watermark");

    let resp_stale_g = store
        .execute_fast_hybrid_query(&req_ge1, &[])
        .await
        .expect("stale graph query");
    let stale_result = resp_stale_g
        .results
        .iter()
        .find(|r| r.entity_id == component)
        .expect("C1 in stale graph results");
    assert!(
        stale_result.minimal_explanation.watermarks.is_stale,
        "graph result must be stale when active_relations watermark lowered"
    );
    assert!(
        stale_result
            .minimal_explanation
            .watermarks
            .projected_ledger_seq
            < stale_result
                .minimal_explanation
                .watermarks
                .canonical_ledger_seq,
        "projected < canonical for stale graph"
    );

    // Restore
    sqlx::query(
        "UPDATE projection_watermarks \
         SET projected_ledger_seq = canonical_ledger_seq \
         WHERE projection_name = 'active_relations' \
           AND space_id = $1 \
           AND profile_namespace = 'coding.external.reference'",
    )
    .bind(sid(0xA0).as_uuid())
    .execute(pool)
    .await
    .expect("restore relations watermark");

    println!("hybrid_exact_lane_suite: all assertions passed");
    test_db.cleanup().await;
}
