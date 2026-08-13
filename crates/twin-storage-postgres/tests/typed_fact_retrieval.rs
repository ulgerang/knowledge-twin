use std::str::FromStr;

use sha2::{Digest, Sha256};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};
use time::Duration;
use twin_core::{
    EntityId, EventId, IdempotencyKey, KernelEvent, NonBlank, ProfileNamespace, ScopeId,
    SourceRevision, SpaceId,
};
use twin_domain_sdk::{
    FactInferencePolicy, FactInferenceRule, LensDeclaration, LensExecutionKind,
    PackEventSubmission, PackManifest,
};
use twin_query::{
    ConsistencyOutcome, ExplanationLevel, FactQueryTerms, HardFilters, HybridQueryRequest,
    LaneKind, LensSelection, QueryBoundary, QueryBudget, QueryConsistency, QueryTerms,
};
use twin_storage_postgres::{
    EvidenceSliceInput, FactInput, FactProjectionBatch, LensProjectionCoverageSink,
    LensProjectionRunInput, PostgresStore, TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION,
    TYPED_FACT_COMPAT_LENS_ID, TYPED_FACT_COMPAT_LENS_VERSION,
    TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION, TYPED_FACT_SEGMENTATION_VERSION,
    TypedFactProjectionSink, evidence_slice_id, lens_projection_run_id, migrate,
    typed_fact_generator_version, typed_fact_projection_name,
};

const CODING_MANIFEST: &str =
    include_str!("../../../examples/domain-packs/coding-external/manifest.json");
const CODING_FLOW: &str = include_str!("../../../examples/domain-packs/coding-external/flow.json");

fn uuid_from_seed(seed: u8) -> uuid::Uuid {
    uuid::Uuid::from_bytes([seed; 16])
}

fn entity(seed: u8) -> EntityId {
    EntityId::from_uuid(uuid_from_seed(seed))
}

fn scope(seed: u8) -> ScopeId {
    ScopeId::from_uuid(uuid_from_seed(seed))
}

fn profile(value: &str) -> ProfileNamespace {
    ProfileNamespace::new(value).expect("valid profile")
}

struct TestDb {
    pool: PgPool,
    admin_pool: Option<PgPool>,
    schema: Option<String>,
    _container: Option<testcontainers::ContainerAsync<GenericImage>>,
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
        let base = PgConnectOptions::from_str(&url).expect("parse database URL");
        let admin = PgPoolOptions::new()
            .connect_with(base.clone())
            .await
            .expect("connect admin pool");
        let schema = format!("twin_fact_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA \"{schema}\""))
            .execute(&admin)
            .await
            .expect("create test schema");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(base.options([("search_path", schema.as_str())]))
            .await
            .expect("connect test pool");
        migrate(&pool).await.expect("migrate test schema");
        TestDb {
            pool,
            admin_pool: Some(admin),
            schema: Some(schema),
            _container: None,
        }
    } else {
        let container = GenericImage::new("postgres", "17-alpine")
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_PASSWORD", "postgres")
            .start()
            .await
            .expect("start postgres");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("postgres port");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(&format!(
                "postgres://postgres:postgres@127.0.0.1:{port}/postgres"
            ))
            .await
            .expect("connect postgres");
        migrate(&pool).await.expect("migrate postgres");
        TestDb {
            pool,
            admin_pool: None,
            schema: None,
            _container: Some(container),
        }
    }
}

fn fact_manifest() -> PackManifest {
    let mut manifest: PackManifest = serde_json::from_str(CODING_MANIFEST).expect("manifest");
    manifest.namespace_prefixes.push("compat:".into());
    manifest.fact_predicates = vec!["code:has_type".into(), "code:type_of".into()];
    manifest.fact_roles = vec!["code:subject".into()];
    manifest.fact_inference_policy = Some(FactInferencePolicy {
        policy_version: "code:fact-rules-v1".into(),
        max_derivation_depth: 3,
        max_derived_facts: 8,
        rules: vec![
            FactInferenceRule::Subtype {
                rule_id: "code:component-is-feature".into(),
                predicate: "code:has_type".into(),
                child: "code:component".into(),
                parent: "code:feature".into(),
            },
            FactInferenceRule::Inverse {
                rule_id: "code:has-type-inverse".into(),
                predicate: "code:has_type".into(),
                inverse_predicate: "code:type_of".into(),
            },
            FactInferenceRule::Inverse {
                rule_id: "code:type-of-inverse".into(),
                predicate: "code:type_of".into(),
                inverse_predicate: "code:has_type".into(),
            },
        ],
    });
    manifest.lenses.push(LensDeclaration {
        lens_id: TYPED_FACT_COMPAT_LENS_ID.into(),
        lens_version: TYPED_FACT_COMPAT_LENS_VERSION.into(),
        input_contract_version: TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION.into(),
        output_contract_version: TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION.into(),
        execution_kind: LensExecutionKind::Deterministic,
        source_facets: vec!["code:lifecycle".into()],
        output_predicates: manifest.fact_predicates.clone(),
        max_claims_per_slice: 8,
        max_claims_per_batch: 16,
    });
    manifest
}

fn fact_lens_run(batch: &FactProjectionBatch) -> LensProjectionRunInput {
    LensProjectionRunInput {
        run_id: None,
        manifest: batch.manifest.clone(),
        space: batch.space,
        profile: batch.profile.clone(),
        lens: LensSelection {
            pack_id: batch.manifest.pack_id.clone(),
            pack_version: batch.manifest.pack_version.to_string(),
            lens_id: TYPED_FACT_COMPAT_LENS_ID.into(),
            lens_version: TYPED_FACT_COMPAT_LENS_VERSION.into(),
        },
        generator_version: typed_fact_generator_version(
            &batch.projector_version,
            &batch.extraction_version,
            &batch.normalization_version,
            &batch
                .manifest
                .fact_inference_policy
                .as_ref()
                .expect("fact policy")
                .policy_version,
        ),
        canonical_boundary_seq: batch.projected_ledger_seq,
    }
}

fn fact_input(subject: &str, source_text: &str) -> FactInput {
    FactInput {
        subject: serde_json::json!(subject),
        predicate: "code:has_type".into(),
        object: serde_json::json!("code:component"),
        role: Some("code:subject".into()),
        state: "affirmed".into(),
        event_time_start: None,
        event_time_end: None,
        turn_ordinal: 0,
        turn_role: "assistant".into(),
        byte_start: 0,
        byte_end: u32::try_from(source_text.len()).expect("short fixture"),
        confidence: 0.9,
    }
}

#[test]
fn typed_fact_generator_signature_binds_every_fact_policy_version() {
    let base = typed_fact_generator_version("projector", "extractor", "normalizer", "rules");
    assert_ne!(
        base,
        typed_fact_generator_version("projector-v2", "extractor", "normalizer", "rules")
    );
    assert_ne!(
        base,
        typed_fact_generator_version("projector", "extractor-v2", "normalizer", "rules")
    );
    assert_ne!(
        base,
        typed_fact_generator_version("projector", "extractor", "normalizer-v2", "rules")
    );
    assert_ne!(
        base,
        typed_fact_generator_version("projector", "extractor", "normalizer", "rules-v2")
    );
    let delimiter_collision_left =
        typed_fact_generator_version("projector\u{1f}extractor", "normalizer", "rules", "policy");
    let delimiter_collision_right =
        typed_fact_generator_version("projector", "extractor", "normalizer", "rules\u{1f}policy");
    assert_ne!(
        delimiter_collision_left, delimiter_collision_right,
        "length-prefixed tuple hashing must distinguish embedded delimiter bytes"
    );
}

fn fact_request(root: ScopeId, consistency: QueryConsistency) -> HybridQueryRequest {
    HybridQueryRequest {
        filters: HardFilters {
            target_space: SpaceId::from_uuid(uuid_from_seed(0xA0)),
            target_profiles: vec![profile("coding.external.reference")],
            permitted_scope_roots: vec![root],
            recursive_scopes: false,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        terms: QueryTerms {
            entity_ids: vec![],
            facet_constraints: vec![],
            fts_text: None,
            graph_starts: vec![],
            semantic: None,
            fact: Some(FactQueryTerms {
                predicate: "code:has_type".into(),
                subject: None,
                object: Some(serde_json::json!("code:feature")),
                role: Some("code:subject".into()),
                state: Some("affirmed".into()),
                event_time_start: None,
                event_time_end: None,
                max_derivation_depth: 3,
                projector_version: "typed-projector-v1".into(),
                extraction_version: "typed-extractor-v1".into(),
                normalization_version: "typed-normalizer-v1".into(),
                rule_set_version: "code:fact-rules-v1".into(),
            }),
        },
        enabled_lanes: vec![LaneKind::Fact],
        consistency,
        explanation: ExplanationLevel::Detailed,
        budget: QueryBudget::default(),
    }
}

fn replacement_event(
    template: &PackEventSubmission,
    event_seed: u8,
    idempotency_key: &str,
    revision: &str,
    target_entity: EntityId,
    target_scope: ScopeId,
    value: &str,
) -> PackEventSubmission {
    let mut submission = template.clone();
    submission.envelope.event_id = EventId::from_uuid(uuid_from_seed(event_seed));
    submission.envelope.idempotency_key =
        IdempotencyKey::new(idempotency_key).expect("idempotency key");
    submission.envelope.source_revision = SourceRevision::new(revision).expect("revision");
    submission.envelope.occurred_at += Duration::seconds(i64::from(event_seed));
    submission.envelope.scope = Some(target_scope);
    submission.envelope.entity = Some(target_entity);
    submission.envelope.event = KernelEvent::EntityStateFacetSet {
        payload_version: 1,
        entity: target_entity,
        facet: NonBlank::new("code:lifecycle").expect("facet"),
        value: serde_json::json!(value),
    };
    submission
}

fn unrelated_scope_event(template: &PackEventSubmission) -> PackEventSubmission {
    let mut submission = template.clone();
    submission.envelope.event_id = EventId::from_uuid(uuid_from_seed(0x72));
    submission.envelope.idempotency_key =
        IdempotencyKey::new("fact-lag-scope").expect("idempotency key");
    submission.envelope.source_revision = SourceRevision::new("fact-lag").expect("revision");
    submission.envelope.occurred_at += Duration::seconds(200);
    let new_scope = scope(0x72);
    submission.envelope.scope = Some(new_scope);
    submission.envelope.entity = None;
    submission.envelope.event = KernelEvent::ScopeCreated {
        payload_version: 1,
        parent: Some(scope(0xB0)),
        label: NonBlank::new("fact-lag-scope").expect("label"),
    };
    submission
}

async fn canonical_counts(pool: &PgPool) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM events), \
                (SELECT COUNT(*) FROM assertion_lifecycle_history), \
                (SELECT COUNT(*) FROM relation_lifecycle_history)",
    )
    .fetch_one(pool)
    .await
    .expect("canonical counts")
}

type FactSnapshot = (
    Vec<u8>,
    String,
    serde_json::Value,
    i32,
    Option<Vec<u8>>,
    Option<String>,
    i64,
    i64,
);

#[derive(sqlx::FromRow)]
struct StoredEvidenceSlice {
    space_id: uuid::Uuid,
    profile_namespace: String,
    entity_id: uuid::Uuid,
    source_facet: String,
    source_set_seq: i64,
    segmentation_version: String,
    segment_metadata: serde_json::Value,
    byte_start: i32,
    byte_end: i32,
    source_digest: Vec<u8>,
    excerpt_digest: Vec<u8>,
    projected_ledger_seq: i64,
}

async fn insert_evidence_slice(pool: &PgPool, slice_id: &[u8], slice: &StoredEvidenceSlice) {
    sqlx::query(
        "INSERT INTO evidence_slices (slice_id,space_id,profile_namespace,entity_id,source_facet,source_set_seq,segmentation_version,segment_metadata,byte_start,byte_end,source_digest,excerpt_digest,projected_ledger_seq) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(slice_id)
    .bind(slice.space_id)
    .bind(&slice.profile_namespace)
    .bind(slice.entity_id)
    .bind(&slice.source_facet)
    .bind(slice.source_set_seq)
    .bind(&slice.segmentation_version)
    .bind(&slice.segment_metadata)
    .bind(slice.byte_start)
    .bind(slice.byte_end)
    .bind(&slice.source_digest)
    .bind(&slice.excerpt_digest)
    .bind(slice.projected_ledger_seq)
    .execute(pool)
    .await
    .expect("insert Evidence Slice fixture");
}

async fn fact_snapshot(pool: &PgPool) -> Vec<FactSnapshot> {
    sqlx::query_as(
        "SELECT fact_id, predicate, object_value, derivation_depth, parent_fact_id, \
                rule_id, source_set_seq, projected_ledger_seq \
         FROM typed_facts WHERE projector_version = 'typed-projector-v1' \
         ORDER BY fact_id",
    )
    .fetch_all(pool)
    .await
    .expect("fact snapshot")
}

#[tokio::test]
async fn typed_fact_projection_and_retrieval_contract() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());
    let manifest = fact_manifest();
    let flow: Vec<PackEventSubmission> = serde_json::from_str(CODING_FLOW).expect("flow");
    for submission in &flow {
        store
            .append_pack_event(submission, &manifest)
            .await
            .expect("append coding fixture");
    }

    let feature = entity(0xC0);
    let component = entity(0xC1);
    let feature_scope = scope(0xB2);
    let component_scope = scope(0xB4);
    let feature_source_seq: i64 =
        sqlx::query_scalar("SELECT ledger_sequence FROM events WHERE event_id = $1")
            .bind(uuid_from_seed(0x11))
            .fetch_one(pool)
            .await
            .expect("feature source sequence");
    let projection = store.typed_fact_projection_store();
    let feature_fact = fact_input("alice", "code:superseded");
    let mut lower_confidence_duplicate = feature_fact.clone();
    lower_confidence_duplicate.confidence = 0.4;
    let feature_batch = FactProjectionBatch {
        manifest: manifest.clone(),
        space: SpaceId::from_uuid(uuid_from_seed(0xA0)),
        profile: profile("coding.external.reference"),
        entity: feature,
        source_facet: "code:lifecycle".into(),
        source_set_seq: feature_source_seq,
        projected_ledger_seq: feature_source_seq,
        projector_version: "typed-projector-v1".into(),
        extraction_version: "typed-extractor-v1".into(),
        normalization_version: "typed-normalizer-v1".into(),
        facts: vec![lower_confidence_duplicate, feature_fact],
    };

    let mut undeclared_lens_batch = feature_batch.clone();
    undeclared_lens_batch.manifest.lenses.clear();
    undeclared_lens_batch.projector_version = "typed-projector-undeclared-lens-v1".into();
    assert!(
        projection
            .project_fact_batch(&undeclared_lens_batch)
            .await
            .is_err(),
        "the compatibility Lens must be declared exactly"
    );

    let mut wrong_kind_batch = feature_batch.clone();
    wrong_kind_batch.manifest.lenses[0].execution_kind = LensExecutionKind::ExternalProjection;
    wrong_kind_batch.projector_version = "typed-projector-wrong-kind-v1".into();
    assert!(
        projection
            .project_fact_batch(&wrong_kind_batch)
            .await
            .is_err(),
        "the compatibility Lens execution kind is part of the contract"
    );

    let mut wrong_contract_batch = feature_batch.clone();
    wrong_contract_batch.manifest.lenses[0].output_contract_version =
        "compat:typed-fact-output-v2".into();
    wrong_contract_batch.projector_version = "typed-projector-wrong-contract-v1".into();
    assert!(
        projection
            .project_fact_batch(&wrong_contract_batch)
            .await
            .is_err(),
        "the compatibility Lens contract versions must match exactly"
    );

    let mut over_lens_bound_batch = feature_batch.clone();
    over_lens_bound_batch.manifest.lenses[0].max_claims_per_slice = 3;
    over_lens_bound_batch.projector_version = "typed-projector-over-lens-bound-v1".into();
    assert!(
        projection
            .project_fact_batch(&over_lens_bound_batch)
            .await
            .is_err(),
        "normalized extracted and derived Claims must obey the Lens slice bound"
    );

    let mut over_batch_bound = feature_batch.clone();
    over_batch_bound.manifest.lenses[0].max_claims_per_slice = 4;
    over_batch_bound.manifest.lenses[0].max_claims_per_batch = 7;
    over_batch_bound.projector_version = "typed-projector-over-batch-bound-v1".into();
    let mut second_slice_fact = over_batch_bound.facts[0].clone();
    second_slice_fact.subject = serde_json::json!("carol");
    second_slice_fact.turn_ordinal = 1;
    over_batch_bound.facts.push(second_slice_fact);
    assert!(
        projection
            .project_fact_batch(&over_batch_bound)
            .await
            .is_err(),
        "normalized extracted and derived Claims must obey the Lens batch bound"
    );

    let mut undeclared_output_batch = feature_batch.clone();
    undeclared_output_batch.manifest.lenses[0].output_predicates = vec!["code:has_type".into()];
    undeclared_output_batch.projector_version = "typed-projector-undeclared-output-v1".into();
    assert!(
        projection
            .project_fact_batch(&undeclared_output_batch)
            .await
            .is_err(),
        "every expanded predicate must be declared by the compatibility Lens"
    );

    let feature_receipt = projection
        .project_fact_batch(&feature_batch)
        .await
        .expect("project feature facts");
    assert_eq!(feature_receipt.derived_count, 3, "cycles must deduplicate");
    let mut numeric_batch = feature_batch.clone();
    numeric_batch.projector_version = "typed-projector-jsonb-numeric-v1".into();
    let mut integer_fact = fact_input("ignored", "code:superseded");
    integer_fact.subject = serde_json::json!({"rank": 1});
    let temporal_instant =
        time::OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("typed temporal instant");
    integer_fact.event_time_start = Some(temporal_instant + time::Duration::nanoseconds(999));
    let mut decimal_fact = integer_fact.clone();
    decimal_fact.subject = serde_json::json!({"rank": 1.0});
    decimal_fact.event_time_start =
        Some(temporal_instant.to_offset(time::UtcOffset::from_hms(9, 0, 0).expect("UTC+9")));
    numeric_batch.facts = vec![integer_fact, decimal_fact];
    let numeric_receipt = projection
        .project_fact_batch(&numeric_batch)
        .await
        .expect("JSONB-equivalent typed facts");
    assert_eq!(numeric_receipt.fact_ids.len(), 4);
    let mut numeric_replay = numeric_batch.clone();
    numeric_replay.facts.remove(0);
    assert_eq!(
        projection
            .project_fact_batch(&numeric_replay)
            .await
            .expect("JSONB-equivalent typed-fact replay")
            .fact_ids,
        numeric_receipt.fact_ids
    );
    let mut collapsed_interval = feature_batch.clone();
    collapsed_interval.projector_version = "typed-projector-collapsed-time-v1".into();
    collapsed_interval.facts[0].event_time_start = Some(temporal_instant);
    collapsed_interval.facts[0].event_time_end =
        Some(temporal_instant + time::Duration::nanoseconds(999));
    assert!(
        projection
            .project_fact_batch(&collapsed_interval)
            .await
            .is_err(),
        "an interval must remain positive at PostgreSQL microsecond precision"
    );
    let mut policy_body_conflict = feature_batch.clone();
    policy_body_conflict
        .manifest
        .fact_inference_policy
        .as_mut()
        .expect("fact policy")
        .max_derived_facts -= 1;
    assert!(
        projection
            .project_fact_batch(&policy_body_conflict)
            .await
            .is_err(),
        "one Pack/Lens and policy version cannot acquire a different rule body"
    );
    let mut vocabulary_conflict = feature_batch.clone();
    vocabulary_conflict
        .manifest
        .fact_predicates
        .push("code:related_to".into());
    vocabulary_conflict
        .manifest
        .fact_roles
        .push("code:object".into());
    assert!(
        projection
            .project_fact_batch(&vocabulary_conflict)
            .await
            .is_err(),
        "one Pack/Lens version cannot acquire different typed execution vocabulary"
    );

    let expected_slice = evidence_slice_id(
        feature_batch.space,
        &feature_batch.profile,
        feature_batch.entity,
        &EvidenceSliceInput {
            source_set_seq: feature_batch.source_set_seq,
            source_facet: feature_batch.source_facet.clone(),
            segmentation_version: TYPED_FACT_SEGMENTATION_VERSION.into(),
            segment_metadata: serde_json::json!({
                "turn_ordinal": 0,
                "turn_role": "assistant"
            }),
            byte_start: 0,
            byte_end: u32::try_from("code:superseded".len()).expect("short fixture"),
        },
    );
    let stored_slice: Vec<u8> = sqlx::query_scalar(
        "SELECT DISTINCT cel.slice_id FROM claim_evidence_links cel \
         JOIN typed_facts tf ON tf.fact_id=cel.claim_id WHERE tf.entity_id=$1",
    )
    .bind(feature.as_uuid())
    .fetch_one(pool)
    .await
    .expect("typed-fact Evidence Slice");
    assert_eq!(stored_slice, expected_slice.as_slice());
    let feature_fact_ids: Vec<Vec<u8>> = feature_receipt
        .fact_ids
        .iter()
        .map(|id| id.to_vec())
        .collect();
    let matching_feature_fact_id: Vec<u8> = sqlx::query_scalar(
        "SELECT fact_id FROM typed_facts WHERE entity_id=$1 AND predicate='code:has_type' \
         AND object_value=$2 AND projector_version=$3 ORDER BY fact_id LIMIT 1",
    )
    .bind(feature.as_uuid())
    .bind(serde_json::json!("code:feature"))
    .bind(&feature_batch.projector_version)
    .fetch_one(pool)
    .await
    .expect("matching feature Fact");
    let feature_excerpt_digest = Sha256::digest(b"code:superseded").to_vec();
    let stored_contract: (String, String, String, bool) = sqlx::query_as(
        "SELECT DISTINCT generator_version,input_contract_version,output_contract_version, \
         derivation_metadata @> '{\"typed_fact_compatibility\":true}'::jsonb \
         FROM claims WHERE claim_id=$1 AND lens_id=$2 AND lens_version=$3",
    )
    .bind(&matching_feature_fact_id)
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .fetch_one(pool)
    .await
    .expect("typed-fact Claim contract");
    assert_eq!(
        stored_contract.0,
        typed_fact_generator_version(
            &feature_batch.projector_version,
            &feature_batch.extraction_version,
            &feature_batch.normalization_version,
            &feature_batch
                .manifest
                .fact_inference_policy
                .as_ref()
                .expect("fact policy")
                .policy_version,
        )
    );
    assert_eq!(stored_contract.1, TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION);
    assert_eq!(stored_contract.2, TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION);
    assert!(stored_contract.3);

    projection
        .finalize_fact_watermark(&feature_batch)
        .await
        .expect_err("compat finalizer must refuse incomplete coverage");

    let feature_run = fact_lens_run(&feature_batch);
    let feature_run_id = lens_projection_run_id(&feature_run).expect("compat Lens run id");
    let covered_after_fact_finalize: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM lens_projection_coverage WHERE run_id=$1")
            .bind(feature_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("typed-fact Lens coverage");
    assert_eq!(covered_after_fact_finalize, 1);

    let eligible_feature_sources: Vec<(i64, uuid::Uuid)> = sqlx::query_as(
        "SELECT ledger_sequence,entity_id FROM events WHERE space_id=$1 AND profile_namespace=$2 \
         AND ledger_sequence <= $3 AND event_type='entity_state_facet_set' \
         AND entity_id IS NOT NULL AND jsonb_typeof(payload->'value')='string' \
         AND payload->>'facet'='code:lifecycle' ORDER BY ledger_sequence",
    )
    .bind(feature_batch.space.as_uuid())
    .bind(feature_batch.profile.as_str())
    .bind(feature_batch.projected_ledger_seq)
    .fetch_all(pool)
    .await
    .expect("eligible compat Lens sources");
    for (source_set_seq, source_entity) in &eligible_feature_sources {
        if *source_set_seq == feature_batch.source_set_seq {
            continue;
        }
        let mut zero_output_batch = feature_batch.clone();
        zero_output_batch.source_set_seq = *source_set_seq;
        zero_output_batch.entity = EntityId::from_uuid(*source_entity);
        zero_output_batch.facts.clear();
        let receipt = projection
            .project_fact_batch(&zero_output_batch)
            .await
            .expect("project zero-output typed-fact source");
        assert!(receipt.fact_ids.is_empty());
        let _ = projection.finalize_fact_watermark(&zero_output_batch).await;
    }
    projection
        .finalize_fact_watermark(&feature_batch)
        .await
        .expect("complete compatibility Lens coverage including zero-output sources");
    let lens_projection = store.lens_projection_store();
    let complete_run: bool =
        sqlx::query_scalar("SELECT complete FROM lens_projection_runs WHERE run_id=$1")
            .bind(feature_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("read completed compat Lens run");
    assert!(complete_run);
    let mut completed_source_subset = feature_batch.clone();
    completed_source_subset.facts.clear();
    let completed_subset_error = projection
        .project_fact_batch(&completed_source_subset)
        .await
        .expect_err("a completed source rejects an empty/subset replay");
    assert!(
        completed_subset_error
            .to_string()
            .contains("exact replay only")
    );
    let (zero_source_seq, zero_source_entity) = eligible_feature_sources
        .iter()
        .find(|(source_set_seq, _)| *source_set_seq != feature_batch.source_set_seq)
        .copied()
        .expect("at least one covered zero-output source");
    let zero_source_text: String =
        sqlx::query_scalar("SELECT payload->>'value' FROM events WHERE ledger_sequence=$1")
            .bind(zero_source_seq)
            .fetch_one(pool)
            .await
            .expect("read covered zero-output source text");
    let mut covered_zero_mutation = feature_batch.clone();
    covered_zero_mutation.source_set_seq = zero_source_seq;
    covered_zero_mutation.entity = EntityId::from_uuid(zero_source_entity);
    covered_zero_mutation.facts = vec![fact_input("unexpected", &zero_source_text)];
    let covered_zero_error = projection
        .project_fact_batch(&covered_zero_mutation)
        .await
        .expect_err("covered empty output set rejects later nonempty projection");
    assert!(covered_zero_error.to_string().contains("exact replay only"));
    assert!(
        lens_projection
            .finalize_lens_run(&feature_run)
            .await
            .is_err(),
        "the public general Lens sink must not mutate the reserved typed-fact run"
    );
    assert_eq!(
        typed_fact_projection_name(&feature_batch),
        format!("lens:{}", hex::encode(feature_run_id))
    );

    let initial = store
        .execute_hybrid_query(
            &fact_request(feature_scope, QueryConsistency::Fast),
            &[],
            None,
        )
        .await
        .expect("initial Fast fact query");
    assert_eq!(initial.results.len(), 1);
    let evidence = initial.results[0]
        .fact_policy
        .as_ref()
        .expect("fact evidence");
    assert_eq!(evidence.evidence_authority, "candidate_projection");
    assert_eq!(evidence.confidence, 0.9);
    assert_eq!(evidence.derivation_kind, "derived");
    assert_eq!(evidence.derivation_depth, 1);
    assert_eq!(
        evidence.rule_id.as_deref(),
        Some("code:component-is-feature")
    );
    assert!(evidence.parent_fact_id.is_some());
    assert_eq!(evidence.turn_role, "assistant");
    assert_eq!(
        evidence.source_identity,
        "openspec://coding-external-reference"
    );
    assert_eq!(evidence.source_revision, "change:v2");
    assert_ne!(
        evidence.source_identity, initial.results[0].minimal_explanation.source_identity,
        "Fact evidence provenance is the facet event, while minimal provenance remains entity registration"
    );
    assert_eq!(evidence.source_digest.len(), 64);
    let stored_lens_contract_digest: Vec<u8> =
        sqlx::query_scalar("SELECT lens_contract_digest FROM typed_facts WHERE fact_id=$1")
            .bind(&matching_feature_fact_id)
            .fetch_one(pool)
            .await
            .expect("stored Fact Lens contract digest");
    assert_eq!(
        evidence.lens_contract_digest,
        hex::encode(stored_lens_contract_digest),
        "Fact evidence exposes the exact completed Lens declaration fingerprint"
    );
    assert_eq!(
        initial.results[0]
            .minimal_explanation
            .watermarks
            .projected_ledger_seq,
        feature_source_seq
    );
    assert!(!initial.results[0].minimal_explanation.watermarks.is_stale);

    let historical_request = fact_request(
        feature_scope,
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence {
                ledger: feature_source_seq,
            },
        },
    );

    sqlx::query("UPDATE claims SET subject_payload=$1,subject_value=$1 WHERE claim_id=$2")
        .bind(serde_json::json!("mallory"))
        .bind(&matching_feature_fact_id)
        .execute(pool)
        .await
        .expect("tamper typed-fact stable identity");
    let mut tampered_fast = fact_request(feature_scope, QueryConsistency::Fast);
    tampered_fast
        .terms
        .fact
        .as_mut()
        .expect("Fact terms")
        .subject = Some(serde_json::json!("mallory"));
    let mut tampered_asof = historical_request.clone();
    tampered_asof
        .terms
        .fact
        .as_mut()
        .expect("Fact terms")
        .subject = Some(serde_json::json!("mallory"));
    for request in [&tampered_fast, &tampered_asof] {
        assert!(
            store
                .execute_hybrid_query(request, &[], None)
                .await
                .expect("query with tampered typed-fact identity")
                .results
                .is_empty(),
            "Fast and AsOf must recompute typed-fact stable identities"
        );
    }
    sqlx::query("UPDATE claims SET subject_payload=$1,subject_value=$1 WHERE claim_id=$2")
        .bind(serde_json::json!("alice"))
        .bind(&matching_feature_fact_id)
        .execute(pool)
        .await
        .expect("restore typed-fact stable identity");

    sqlx::query("UPDATE claims SET generator_version='typed_fact:tampered' WHERE claim_id=$1")
        .bind(&matching_feature_fact_id)
        .execute(pool)
        .await
        .expect("tamper typed-fact generator contract");
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with tampered typed-fact generator")
                .results
                .is_empty(),
            "Fast and AsOf must bind a candidate to the selected generator contract"
        );
    }
    sqlx::query("UPDATE claims SET generator_version=$1 WHERE claim_id=$2")
        .bind(&stored_contract.0)
        .bind(&matching_feature_fact_id)
        .execute(pool)
        .await
        .expect("restore typed-fact generator contract");

    sqlx::query(
        "UPDATE claims SET input_contract_version='tampered-input', \
         output_contract_version='tampered-output' WHERE claim_id=$1",
    )
    .bind(&matching_feature_fact_id)
    .execute(pool)
    .await
    .expect("tamper typed-fact input/output contracts");
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with tampered typed-fact contracts")
                .results
                .is_empty(),
            "Fast and AsOf must require the fixed typed-fact input/output contracts"
        );
    }
    sqlx::query(
        "UPDATE claims SET input_contract_version=$1,output_contract_version=$2 \
         WHERE claim_id=$3",
    )
    .bind(TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION)
    .bind(TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION)
    .bind(&matching_feature_fact_id)
    .execute(pool)
    .await
    .expect("restore typed-fact input/output contracts");

    let original_derivation: (String, i32, Option<Vec<u8>>, Option<String>) = sqlx::query_as(
        "SELECT derivation_kind,derivation_depth,parent_fact_id,rule_id \
         FROM claims WHERE claim_id=$1",
    )
    .bind(&matching_feature_fact_id)
    .fetch_one(pool)
    .await
    .expect("read typed-fact derivation identity");
    sqlx::query(
        "UPDATE claims SET derivation_kind='extracted',derivation_depth=0, \
         parent_fact_id=NULL,rule_id=NULL WHERE claim_id=$1",
    )
    .bind(&matching_feature_fact_id)
    .execute(pool)
    .await
    .expect("tamper typed-fact derivation identity");
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with tampered derivation identity")
                .results
                .is_empty(),
            "Fast and AsOf must bind derivation kind, depth, parent, and rule into Fact identity"
        );
    }
    sqlx::query(
        "UPDATE claims SET derivation_kind=$1,derivation_depth=$2,parent_fact_id=$3,rule_id=$4 \
         WHERE claim_id=$5",
    )
    .bind(&original_derivation.0)
    .bind(original_derivation.1)
    .bind(&original_derivation.2)
    .bind(&original_derivation.3)
    .bind(&matching_feature_fact_id)
    .execute(pool)
    .await
    .expect("restore typed-fact derivation identity");

    assert!(
        sqlx::query("DELETE FROM claims WHERE claim_id=$1")
            .bind(&matching_feature_fact_id)
            .execute(pool)
            .await
            .is_err(),
        "frozen typed membership must protect a covered Claim from partial deletion"
    );
    assert!(
        sqlx::query("DELETE FROM claim_evidence_links WHERE claim_id=$1")
            .bind(&matching_feature_fact_id)
            .execute(pool)
            .await
            .is_err(),
        "frozen typed membership must protect the sole covered Slice link"
    );
    let removed_proof =
        sqlx::query("DELETE FROM typed_fact_source_coverage WHERE run_id=$1 AND source_set_seq=$2")
            .bind(feature_run_id.as_slice())
            .bind(feature_batch.source_set_seq)
            .execute(pool)
            .await
            .expect("remove typed-fact source proof while retaining generic coverage")
            .rows_affected();
    assert_eq!(removed_proof, 1);
    let mut empty_after_proof_loss = feature_batch.clone();
    empty_after_proof_loss.facts.clear();
    let missing_proof_error = projection
        .finalize_fact_watermark(&empty_after_proof_loss)
        .await
        .expect_err("proof loss cannot refreeze a formerly nonempty source as empty");
    assert!(
        missing_proof_error
            .to_string()
            .contains("exact replay only")
    );
    let ready_with_missing_proof: bool =
        sqlx::query_scalar("SELECT ready FROM lens_projection_run_readiness WHERE run_id=$1")
            .bind(feature_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("read typed-fact readiness with missing source proof");
    assert!(!ready_with_missing_proof);
    let proofless_read = store
        .execute_hybrid_query(
            &fact_request(feature_scope, QueryConsistency::Fast),
            &[],
            None,
        )
        .await
        .expect("read projected Fact with missing completion proof");
    assert_eq!(
        proofless_read.results[0]
            .fact_policy
            .as_ref()
            .expect("proofless Fact evidence")
            .projected_ledger_seq,
        0,
        "a raw complete bit cannot lend freshness after its source proof is lost"
    );

    // Removing the generic row completes the explicit disposable-rebuild
    // transition.  The run remains not read-ready while the identity-tamper
    // regression rebuilds this intentionally unfinalized source.
    let removed_coverage =
        sqlx::query("DELETE FROM lens_projection_coverage WHERE run_id=$1 AND source_set_seq=$2")
            .bind(feature_run_id.as_slice())
            .bind(feature_batch.source_set_seq)
            .execute(pool)
            .await
            .expect("remove one typed-fact source coverage proof")
            .rows_affected();
    assert_eq!(removed_coverage, 1);
    let ready_after_partial_projection_delete: bool =
        sqlx::query_scalar("SELECT ready FROM lens_projection_run_readiness WHERE run_id=$1")
            .bind(feature_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("read typed-fact run readiness after partial deletion");
    assert!(!ready_after_partial_projection_delete);

    let stored_slice_row: StoredEvidenceSlice = sqlx::query_as(
        "SELECT space_id,profile_namespace,entity_id,source_facet,source_set_seq,segmentation_version,segment_metadata,byte_start,byte_end,source_digest,excerpt_digest,projected_ledger_seq \
         FROM evidence_slices WHERE slice_id=$1",
    )
    .bind(&stored_slice)
    .fetch_one(pool)
    .await
    .expect("read typed-fact Evidence Slice fixture");
    let linked_claim_ids: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT claim_id FROM claim_evidence_links WHERE slice_id=$1")
            .bind(&stored_slice)
            .fetch_all(pool)
            .await
            .expect("read typed-fact Evidence Slice links");
    let arbitrary_slice_id = vec![0xe7_u8; 32];
    sqlx::query("DELETE FROM claim_evidence_links WHERE slice_id=$1")
        .bind(&stored_slice)
        .execute(pool)
        .await
        .expect("detach canonical Slice identity");
    sqlx::query("DELETE FROM evidence_slices WHERE slice_id=$1")
        .bind(&stored_slice)
        .execute(pool)
        .await
        .expect("remove canonical Slice identity");
    insert_evidence_slice(pool, &arbitrary_slice_id, &stored_slice_row).await;
    sqlx::query(
        "INSERT INTO claim_evidence_links (claim_id,slice_id) \
         SELECT ids.claim_id,$2 FROM unnest($1::bytea[]) AS ids(claim_id)",
    )
    .bind(&linked_claim_ids)
    .bind(&arbitrary_slice_id)
    .execute(pool)
    .await
    .expect("attach arbitrary Slice identity");
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with arbitrary Slice identity")
                .results
                .is_empty(),
            "Fast and AsOf must recompute the sole linked Evidence Slice identity"
        );
    }
    sqlx::query("DELETE FROM claim_evidence_links WHERE slice_id=$1")
        .bind(&arbitrary_slice_id)
        .execute(pool)
        .await
        .expect("detach arbitrary Slice identity");
    sqlx::query("DELETE FROM evidence_slices WHERE slice_id=$1")
        .bind(&arbitrary_slice_id)
        .execute(pool)
        .await
        .expect("remove arbitrary Slice identity");
    insert_evidence_slice(pool, &stored_slice, &stored_slice_row).await;
    sqlx::query(
        "INSERT INTO claim_evidence_links (claim_id,slice_id) \
         SELECT ids.claim_id,$2 FROM unnest($1::bytea[]) AS ids(claim_id)",
    )
    .bind(&linked_claim_ids)
    .bind(&stored_slice)
    .execute(pool)
    .await
    .expect("restore canonical Slice links");

    sqlx::query("DELETE FROM claim_evidence_links WHERE claim_id=ANY($1)")
        .bind(&feature_fact_ids)
        .execute(pool)
        .await
        .expect("delete typed-fact shared evidence links");
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with deleted shared evidence links")
                .results
                .is_empty(),
            "Fast and AsOf must reject a Claim without its exact shared evidence link"
        );
    }
    projection
        .finalize_fact_watermark(&feature_batch)
        .await
        .expect_err("finalization must reject missing shared evidence links");
    sqlx::query(
        "INSERT INTO claim_evidence_links (claim_id,slice_id) \
         SELECT ids.claim_id,$2 FROM unnest($1::bytea[]) AS ids(claim_id)",
    )
    .bind(&feature_fact_ids)
    .bind(&stored_slice)
    .execute(pool)
    .await
    .expect("restore typed-fact shared evidence links");

    sqlx::query(
        "UPDATE evidence_slices SET excerpt_digest=decode(repeat('ab',32),'hex') \
         WHERE slice_id=$1",
    )
    .bind(&stored_slice)
    .execute(pool)
    .await
    .expect("corrupt typed-fact shared Evidence Slice");
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with corrupted shared Evidence Slice")
                .results
                .is_empty(),
            "Fast and AsOf must reject Claim/Slice evidence mismatches"
        );
    }
    projection
        .finalize_fact_watermark(&feature_batch)
        .await
        .expect_err("finalization must reject corrupted shared Evidence Slices");
    sqlx::query("UPDATE evidence_slices SET excerpt_digest=$1 WHERE slice_id=$2")
        .bind(&feature_excerpt_digest)
        .bind(&stored_slice)
        .execute(pool)
        .await
        .expect("restore typed-fact shared Evidence Slice");
    projection
        .finalize_fact_watermark(&feature_batch)
        .await
        .expect("rebuild the exact typed source proof after disposable projection loss");

    let component_event = replacement_event(
        flow.last().expect("facet template"),
        0x70,
        "component-fact-source",
        "component-fact-source",
        component,
        component_scope,
        "code:component-active",
    );
    let component_receipt = store
        .append_pack_event(&component_event, &manifest)
        .await
        .expect("append component source");
    let component_batch = FactProjectionBatch {
        manifest: manifest.clone(),
        space: feature_batch.space,
        profile: feature_batch.profile.clone(),
        entity: component,
        source_facet: feature_batch.source_facet.clone(),
        source_set_seq: component_receipt.ledger_sequence,
        projected_ledger_seq: component_receipt.ledger_sequence,
        projector_version: feature_batch.projector_version.clone(),
        extraction_version: feature_batch.extraction_version.clone(),
        normalization_version: feature_batch.normalization_version.clone(),
        facts: vec![fact_input("bob", "code:component-active")],
    };
    projection
        .project_fact_batch(&component_batch)
        .await
        .expect("project out-of-scope component facts");

    let component_slice: Vec<u8> = sqlx::query_scalar(
        "SELECT DISTINCT cel.slice_id FROM claim_evidence_links cel \
         JOIN typed_facts tf ON tf.fact_id=cel.claim_id WHERE tf.entity_id=$1",
    )
    .bind(component.as_uuid())
    .fetch_one(pool)
    .await
    .expect("component Evidence Slice");
    sqlx::query("INSERT INTO claim_evidence_links (claim_id,slice_id) VALUES ($1,$2)")
        .bind(&matching_feature_fact_id)
        .bind(&component_slice)
        .execute(pool)
        .await
        .expect("tamper typed-fact evidence links");
    assert!(
        projection.project_fact_batch(&feature_batch).await.is_err(),
        "a replay with an extra evidence link must be rejected"
    );
    for request in [
        fact_request(feature_scope, QueryConsistency::Fast),
        historical_request.clone(),
    ] {
        assert!(
            store
                .execute_hybrid_query(&request, &[], None)
                .await
                .expect("query with extra shared evidence link")
                .results
                .is_empty(),
            "Fast and AsOf must require the exact one-link typed-fact evidence set"
        );
    }
    projection
        .finalize_fact_watermark(&feature_batch)
        .await
        .expect_err("finalization must reject extra shared evidence links");
    sqlx::query("DELETE FROM claim_evidence_links WHERE claim_id=$1 AND slice_id=$2")
        .bind(&matching_feature_fact_id)
        .bind(&component_slice)
        .execute(pool)
        .await
        .expect("restore typed-fact evidence links");

    projection
        .finalize_fact_watermark(&component_batch)
        .await
        .expect_err("compat finalizer must refuse incomplete coverage");

    let in_scope = store
        .execute_hybrid_query(
            &fact_request(feature_scope, QueryConsistency::Fast),
            &[],
            None,
        )
        .await
        .expect("scope-filtered fact query");
    assert_eq!(
        in_scope
            .results
            .iter()
            .map(|result| result.entity_id)
            .collect::<Vec<_>>(),
        vec![feature]
    );
    let out_scope = store
        .execute_hybrid_query(
            &fact_request(component_scope, QueryConsistency::Fast),
            &[],
            None,
        )
        .await
        .expect("other-scope fact query");
    assert_eq!(out_scope.results[0].entity_id, component);
    let mut wrong_profile = fact_request(feature_scope, QueryConsistency::Fast);
    wrong_profile.filters.target_profiles = vec![profile("fiction.reference")];
    assert!(
        store
            .execute_hybrid_query(&wrong_profile, &[], None)
            .await
            .expect("wrong-profile query")
            .results
            .is_empty()
    );

    let mut canonical_only = fact_request(feature_scope, QueryConsistency::Fast);
    canonical_only.filters.canonical_assertions_only = true;
    assert!(
        store
            .execute_hybrid_query(&canonical_only, &[], None)
            .await
            .is_err(),
        "candidate facts cannot satisfy canonical-only evidence"
    );

    sqlx::query(
        "UPDATE typed_facts SET source_digest = decode(repeat('00', 32), 'hex') \
         WHERE entity_id = $1",
    )
    .bind(feature.as_uuid())
    .execute(pool)
    .await
    .expect("tamper source digest");
    assert!(
        store
            .execute_hybrid_query(
                &fact_request(feature_scope, QueryConsistency::Fast),
                &[],
                None,
            )
            .await
            .expect("digest-tampered query")
            .results
            .is_empty()
    );
    sqlx::query("UPDATE typed_facts SET source_digest = $1 WHERE entity_id = $2")
        .bind(feature_receipt.source_digest.as_slice())
        .bind(feature.as_uuid())
        .execute(pool)
        .await
        .expect("restore source digest");
    sqlx::query(
        "UPDATE typed_facts SET excerpt_digest = decode(repeat('11', 32), 'hex') \
         WHERE entity_id = $1",
    )
    .bind(feature.as_uuid())
    .execute(pool)
    .await
    .expect("tamper excerpt digest");
    assert!(
        store
            .execute_hybrid_query(
                &fact_request(feature_scope, QueryConsistency::Fast),
                &[],
                None,
            )
            .await
            .expect("span-tampered query")
            .results
            .is_empty()
    );
    sqlx::query("UPDATE typed_facts SET excerpt_digest = $1 WHERE entity_id = $2")
        .bind(&feature_excerpt_digest)
        .bind(feature.as_uuid())
        .execute(pool)
        .await
        .expect("restore excerpt digest");

    let lag_event = unrelated_scope_event(&flow[1]);
    let lag_receipt = store
        .append_pack_event(&lag_event, &manifest)
        .await
        .expect("append unrelated event");

    let mut later_boundary_replay = feature_batch.clone();
    later_boundary_replay.projected_ledger_seq = lag_receipt.ledger_sequence;
    let mut later_boundary_mutation = later_boundary_replay.clone();
    later_boundary_mutation
        .facts
        .push(fact_input("eve", "code:superseded"));
    let cross_boundary_error = projection
        .project_fact_batch(&later_boundary_mutation)
        .await
        .expect_err("a later-boundary run cannot mutate a covered source output set");
    assert!(
        cross_boundary_error
            .to_string()
            .contains("exact replay only")
    );
    projection
        .project_fact_batch(&later_boundary_replay)
        .await
        .expect("replay identical facts at a later projection boundary");
    let retained_projection_boundary: i64 =
        sqlx::query_scalar("SELECT MIN(projected_ledger_seq) FROM typed_facts WHERE entity_id=$1")
            .bind(feature.as_uuid())
            .fetch_one(pool)
            .await
            .expect("retained typed-fact projection boundary");
    assert_eq!(
        retained_projection_boundary, feature_source_seq,
        "a later replay must retain earlier AsOf eligibility"
    );

    let lagged = store
        .execute_hybrid_query(
            &fact_request(feature_scope, QueryConsistency::Fast),
            &[],
            None,
        )
        .await
        .expect("lagged Fast query");
    let lagged_watermark = &lagged.results[0].minimal_explanation.watermarks;
    assert_eq!(
        lagged_watermark.canonical_ledger_seq,
        lag_receipt.ledger_sequence
    );
    assert_eq!(
        lagged_watermark.projected_ledger_seq, feature_source_seq,
        "Fact freshness must use the completed compatibility Lens run"
    );
    assert!(lagged_watermark.is_stale);

    let later_run = fact_lens_run(&later_boundary_replay);
    let later_sources: Vec<(i64, uuid::Uuid)> = sqlx::query_as(
        "SELECT ledger_sequence,entity_id FROM events WHERE space_id=$1 AND profile_namespace=$2 \
         AND pack_id=$3 AND pack_version=$4 AND ledger_sequence <= $5 \
         AND event_type='entity_state_facet_set' AND entity_id IS NOT NULL \
         AND jsonb_typeof(payload->'value')='string' \
         AND payload->>'facet'='code:lifecycle' ORDER BY ledger_sequence",
    )
    .bind(feature_batch.space.as_uuid())
    .bind(feature_batch.profile.as_str())
    .bind(&feature_batch.manifest.pack_id)
    .bind(feature_batch.manifest.pack_version.to_string())
    .bind(lag_receipt.ledger_sequence)
    .fetch_all(pool)
    .await
    .expect("later compatibility Lens sources");
    for (source_set_seq, source_entity) in later_sources {
        let mut later_source_batch = later_boundary_replay.clone();
        later_source_batch.source_set_seq = source_set_seq;
        later_source_batch.entity = EntityId::from_uuid(source_entity);
        if source_set_seq == component_batch.source_set_seq {
            later_source_batch.facts = component_batch.facts.clone();
        } else if source_set_seq != feature_batch.source_set_seq {
            later_source_batch.facts.clear();
        }
        projection
            .project_fact_batch(&later_source_batch)
            .await
            .expect("replay exact later-boundary source output");
        let _ = projection
            .finalize_fact_watermark(&later_source_batch)
            .await;
    }
    let later_run_complete: bool =
        sqlx::query_scalar("SELECT complete FROM lens_projection_runs WHERE run_id=$1")
            .bind(
                lens_projection_run_id(&later_run)
                    .expect("later run id")
                    .as_slice(),
            )
            .fetch_one(pool)
            .await
            .expect("read completed later typed-fact run");
    assert!(later_run_complete);
    let completed_later = store
        .execute_hybrid_query(
            &fact_request(feature_scope, QueryConsistency::Fast),
            &[],
            None,
        )
        .await
        .expect("Fast query after later Lens completion");
    let completed_later_result = &completed_later.results[0];
    assert_eq!(
        completed_later_result
            .minimal_explanation
            .watermarks
            .projected_ledger_seq,
        lag_receipt.ledger_sequence
    );
    assert_eq!(
        completed_later_result
            .fact_policy
            .as_ref()
            .expect("later Fact evidence")
            .projected_ledger_seq,
        lag_receipt.ledger_sequence,
        "Fact evidence reports the completed Lens run, not the row's earliest boundary"
    );
    assert!(
        !completed_later_result
            .minimal_explanation
            .watermarks
            .is_stale
    );

    let mut bounded_fast = fact_request(scope(0xB0), QueryConsistency::Fast);
    bounded_fast.filters.recursive_scopes = true;
    bounded_fast.budget.max_candidates = 1;
    let bounded_fast_response = store
        .execute_hybrid_query(&bounded_fast, &[], None)
        .await
        .expect("bounded Fast Fact query");
    assert_eq!(bounded_fast_response.results.len(), 1);
    assert!(bounded_fast_response.truncated);
    assert_eq!(
        bounded_fast_response.truncation_reasons,
        vec!["max_candidates"],
        "Fact candidate truncation uses the stable response reason code"
    );
    assert!(matches!(
        bounded_fast_response.consistency,
        ConsistencyOutcome::Fast
    ));
    assert_eq!(
        store
            .execute_hybrid_query(&bounded_fast, &[], None)
            .await
            .expect("repeat bounded Fast Fact query")
            .results,
        bounded_fast_response.results,
        "the bounded SQL prefix must be deterministic"
    );

    let mut bounded_asof = fact_request(
        scope(0xB0),
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence {
                ledger: lag_receipt.ledger_sequence,
            },
        },
    );
    bounded_asof.filters.recursive_scopes = true;
    bounded_asof.budget.max_candidates = 1;
    let bounded_asof_response = store
        .execute_hybrid_query(&bounded_asof, &[], None)
        .await
        .expect("bounded AsOf Fact query");
    assert_eq!(bounded_asof_response.results.len(), 1);
    assert!(bounded_asof_response.truncated);
    assert_eq!(
        bounded_asof_response.truncation_reasons,
        vec!["max_candidates"]
    );
    assert!(matches!(
        bounded_asof_response.consistency,
        ConsistencyOutcome::AsOfResolved { boundary_ledger }
            if boundary_ledger == lag_receipt.ledger_sequence
    ));

    let mut bounded_fresh = bounded_fast.clone();
    bounded_fresh.consistency = QueryConsistency::Fresh { sources: vec![] };
    let bounded_fresh_response = store
        .execute_hybrid_query(&bounded_fresh, &[], None)
        .await
        .expect("bounded Fresh Fact query");
    assert!(bounded_fresh_response.truncated);
    assert_eq!(
        bounded_fresh_response.truncation_reasons,
        vec!["max_candidates"]
    );
    assert!(matches!(
        bounded_fresh_response.consistency,
        ConsistencyOutcome::FreshUnavailable { .. }
    ));

    let fresh = store
        .execute_hybrid_query(
            &fact_request(feature_scope, QueryConsistency::Fresh { sources: vec![] }),
            &[],
            None,
        )
        .await
        .expect("Fresh fact query");
    assert!(matches!(
        fresh.consistency,
        ConsistencyOutcome::FreshUnavailable { .. }
    ));

    let replacement = replacement_event(
        flow.last().expect("facet template"),
        0x71,
        "feature-fact-replacement",
        "feature-fact-replacement",
        feature,
        feature_scope,
        "code:retired",
    );
    store
        .append_pack_event(&replacement, &manifest)
        .await
        .expect("replace feature source facet");
    assert!(
        store
            .execute_hybrid_query(
                &fact_request(feature_scope, QueryConsistency::Fast),
                &[],
                None,
            )
            .await
            .expect("Fast after replacement")
            .results
            .is_empty()
    );
    let historical = store
        .execute_hybrid_query(
            &fact_request(
                feature_scope,
                QueryConsistency::AsOf {
                    boundary: QueryBoundary::LedgerSequence {
                        ledger: feature_source_seq,
                    },
                },
            ),
            &[],
            None,
        )
        .await
        .expect("historical Fact query");
    assert_eq!(historical.results[0].entity_id, feature);
    let historical_evidence = historical.results[0]
        .fact_policy
        .as_ref()
        .expect("historical fact evidence");
    assert_eq!(historical_evidence.confidence, 0.9);
    assert_eq!(historical_evidence.projected_ledger_seq, feature_source_seq);

    let mut bounded_manifest = manifest.clone();
    bounded_manifest
        .fact_inference_policy
        .as_mut()
        .expect("fact policy")
        .max_derived_facts = 1;
    let mut bounded_batch = component_batch.clone();
    bounded_batch.manifest = bounded_manifest;
    bounded_batch.projector_version = "typed-projector-bound-v1".into();
    assert!(projection.project_fact_batch(&bounded_batch).await.is_err());
    let partial_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM typed_facts WHERE projector_version = 'typed-projector-bound-v1'",
    )
    .fetch_one(pool)
    .await
    .expect("bounded projection count");
    assert_eq!(partial_count, 0, "bound rejection must be atomic");

    let canonical_before_rebuild = canonical_counts(pool).await;
    let snapshot_before = fact_snapshot(pool).await;
    let rebuild_generator = typed_fact_generator_version(
        &feature_batch.projector_version,
        &feature_batch.extraction_version,
        &feature_batch.normalization_version,
        &feature_batch
            .manifest
            .fact_inference_policy
            .as_ref()
            .expect("fact policy")
            .policy_version,
    );
    sqlx::query(
        "DELETE FROM projection_watermarks WHERE projection_name IN (\
         SELECT 'lens:' || encode(run_id, 'hex') FROM lens_projection_runs \
         WHERE space_id=$1 AND profile_namespace=$2 AND pack_id=$3 AND pack_version=$4 \
         AND lens_id=$5 AND lens_version=$6 AND generator_version=$7)",
    )
    .bind(feature_batch.space.as_uuid())
    .bind(feature_batch.profile.as_str())
    .bind(&feature_batch.manifest.pack_id)
    .bind(feature_batch.manifest.pack_version.to_string())
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .bind(&rebuild_generator)
    .execute(pool)
    .await
    .expect("delete fact watermarks");
    sqlx::query(
        "DELETE FROM lens_projection_coverage WHERE run_id IN (\
         SELECT run_id FROM lens_projection_runs WHERE space_id=$1 AND profile_namespace=$2 \
         AND pack_id=$3 AND pack_version=$4 AND lens_id=$5 AND lens_version=$6 \
         AND generator_version=$7)",
    )
    .bind(feature_batch.space.as_uuid())
    .bind(feature_batch.profile.as_str())
    .bind(&feature_batch.manifest.pack_id)
    .bind(feature_batch.manifest.pack_version.to_string())
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .bind(&rebuild_generator)
    .execute(pool)
    .await
    .expect("delete fact Lens coverage");
    sqlx::query(
        "DELETE FROM lens_projection_runs WHERE space_id=$1 AND profile_namespace=$2 \
         AND pack_id=$3 AND pack_version=$4 AND lens_id=$5 AND lens_version=$6 \
         AND generator_version=$7",
    )
    .bind(feature_batch.space.as_uuid())
    .bind(feature_batch.profile.as_str())
    .bind(&feature_batch.manifest.pack_id)
    .bind(feature_batch.manifest.pack_version.to_string())
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .bind(&rebuild_generator)
    .execute(pool)
    .await
    .expect("delete fact Lens runs");
    sqlx::query("DELETE FROM typed_facts WHERE projector_version = 'typed-projector-v1'")
        .execute(pool)
        .await
        .expect("delete disposable facts");
    let mut reordered_feature_batch = feature_batch.clone();
    reordered_feature_batch.facts.reverse();
    projection
        .project_fact_batch(&reordered_feature_batch)
        .await
        .expect("rebuild feature facts");
    projection
        .project_fact_batch(&component_batch)
        .await
        .expect("rebuild component facts");
    projection
        .finalize_fact_watermark(&component_batch)
        .await
        .expect_err("compat finalizer must refuse incomplete coverage");
    assert_eq!(fact_snapshot(pool).await, snapshot_before);
    assert_eq!(canonical_counts(pool).await, canonical_before_rebuild);

    test_db.cleanup().await;
}

#[tokio::test]
async fn typed_fact_fanout_bound_is_global_replay_safe_and_concurrent() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());
    let manifest = fact_manifest();
    let flow: Vec<PackEventSubmission> = serde_json::from_str(CODING_FLOW).expect("flow");
    for submission in &flow {
        store
            .append_pack_event(submission, &manifest)
            .await
            .expect("append coding fixture");
    }
    let source_set_seq: i64 =
        sqlx::query_scalar("SELECT ledger_sequence FROM events WHERE event_id = $1")
            .bind(uuid_from_seed(0x11))
            .fetch_one(pool)
            .await
            .expect("feature source sequence");
    let projection = store.typed_fact_projection_store();
    let source_text = "code:superseded";

    let bounded_batch = FactProjectionBatch {
        manifest: manifest.clone(),
        space: SpaceId::from_uuid(uuid_from_seed(0xA0)),
        profile: profile("coding.external.reference"),
        entity: entity(0xC0),
        source_facet: "code:lifecycle".into(),
        source_set_seq,
        projected_ledger_seq: source_set_seq,
        projector_version: "typed-projector-global-bound-v1".into(),
        extraction_version: "typed-extractor-v1".into(),
        normalization_version: "typed-normalizer-v1".into(),
        facts: vec![fact_input("alice", source_text)],
    };
    let bounded_receipt = projection
        .project_fact_batch(&bounded_batch)
        .await
        .expect("first globally bounded typed-fact batch");
    assert_eq!(bounded_receipt.fact_ids.len(), 4);
    let count_after_first: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM claims WHERE generator_version=$1 AND lens_id=$2 AND lens_version=$3",
    )
    .bind(typed_fact_generator_version(
        &bounded_batch.projector_version,
        &bounded_batch.extraction_version,
        &bounded_batch.normalization_version,
        &bounded_batch
            .manifest
            .fact_inference_policy
            .as_ref()
            .expect("fact policy")
            .policy_version,
    ))
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .fetch_one(pool)
    .await
    .expect("count bounded typed facts");
    assert_eq!(count_after_first, 4);
    assert_eq!(
        projection
            .project_fact_batch(&bounded_batch)
            .await
            .expect("exact typed-fact replay")
            .fact_ids,
        bounded_receipt.fact_ids
    );

    let mut overflow = bounded_batch.clone();
    overflow.facts = vec![
        fact_input("bob", source_text),
        fact_input("carol", source_text),
    ];
    let overflow_error = projection
        .project_fact_batch(&overflow)
        .await
        .expect_err("a later typed-fact batch must not bypass the global Slice bound");
    assert!(
        overflow_error
            .to_string()
            .contains("across projection batches")
    );
    let count_after_rejection: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM claims WHERE generator_version=$1 AND lens_id=$2 AND lens_version=$3",
    )
    .bind(typed_fact_generator_version(
        &bounded_batch.projector_version,
        &bounded_batch.extraction_version,
        &bounded_batch.normalization_version,
        &bounded_batch
            .manifest
            .fact_inference_policy
            .as_ref()
            .expect("fact policy")
            .policy_version,
    ))
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .fetch_one(pool)
    .await
    .expect("count typed facts after rejection");
    assert_eq!(count_after_rejection, count_after_first);

    // One baseline expansion consumes four of eight slots. Of two concurrent
    // four-Claim expansions, the advisory-locked global check accepts one.
    let mut concurrent = bounded_batch.clone();
    concurrent.projector_version = "typed-projector-concurrent-bound-v1".into();
    projection
        .project_fact_batch(&concurrent)
        .await
        .expect("concurrent typed-fact baseline");
    let mut left = concurrent.clone();
    left.facts = vec![fact_input("bob", source_text)];
    let mut right = concurrent.clone();
    right.facts = vec![fact_input("carol", source_text)];
    let (left_result, right_result) = tokio::join!(
        projection.project_fact_batch(&left),
        projection.project_fact_batch(&right)
    );
    assert_eq!(
        usize::from(left_result.is_ok()) + usize::from(right_result.is_ok()),
        1,
        "exactly one racing typed-fact batch may consume the remaining Slice slots"
    );

    let concurrent_generator = typed_fact_generator_version(
        &concurrent.projector_version,
        &concurrent.extraction_version,
        &concurrent.normalization_version,
        &concurrent
            .manifest
            .fact_inference_policy
            .as_ref()
            .expect("fact policy")
            .policy_version,
    );
    let concurrent_slice = evidence_slice_id(
        concurrent.space,
        &concurrent.profile,
        concurrent.entity,
        &EvidenceSliceInput {
            source_set_seq,
            source_facet: concurrent.source_facet.clone(),
            segmentation_version: TYPED_FACT_SEGMENTATION_VERSION.into(),
            segment_metadata: serde_json::json!({
                "turn_ordinal": 0,
                "turn_role": "assistant"
            }),
            byte_start: 0,
            byte_end: u32::try_from(source_text.len()).expect("short fixture"),
        },
    );
    let concurrent_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT c.claim_id) FROM claims c \
         JOIN claim_evidence_links cel ON cel.claim_id=c.claim_id \
         WHERE c.space_id=$1 AND c.profile_namespace=$2 AND c.lens_id=$3 \
         AND c.lens_version=$4 AND c.generator_version=$5 AND cel.slice_id=$6",
    )
    .bind(concurrent.space.as_uuid())
    .bind(concurrent.profile.as_str())
    .bind(TYPED_FACT_COMPAT_LENS_ID)
    .bind(TYPED_FACT_COMPAT_LENS_VERSION)
    .bind(concurrent_generator)
    .bind(concurrent_slice.as_slice())
    .fetch_one(pool)
    .await
    .expect("count concurrent typed-fact fan-out");
    assert_eq!(concurrent_count, 8);

    let mut empty_finalize = bounded_batch.clone();
    empty_finalize.facts.clear();
    let empty_error = projection
        .finalize_fact_watermark(&empty_finalize)
        .await
        .expect_err("empty finalization must not hide previously projected source output");
    assert!(empty_error.to_string().contains("exact source output set"));
    let bounded_run_id = lens_projection_run_id(&fact_lens_run(&bounded_batch))
        .expect("bounded compatibility Lens run id");
    let bounded_coverage: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM lens_projection_coverage WHERE run_id=$1")
            .bind(bounded_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("bounded coverage after rejected empty finalization");
    assert_eq!(bounded_coverage, 0, "output-set rejection must be atomic");

    let subset_error = projection
        .finalize_fact_watermark(&concurrent)
        .await
        .expect_err("subset finalization must not hide accumulated source output");
    assert!(subset_error.to_string().contains("exact source output set"));
    let concurrent_run_id = lens_projection_run_id(&fact_lens_run(&concurrent))
        .expect("concurrent compatibility Lens run id");
    let concurrent_coverage_before_exact: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM lens_projection_coverage WHERE run_id=$1")
            .bind(concurrent_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("concurrent coverage after rejected subset finalization");
    assert_eq!(concurrent_coverage_before_exact, 0);

    let accepted_subject = if left_result.is_ok() { "bob" } else { "carol" };
    let mut exact_accumulated = concurrent.clone();
    exact_accumulated
        .facts
        .push(fact_input(accepted_subject, source_text));
    let incomplete = projection
        .finalize_fact_watermark(&exact_accumulated)
        .await
        .expect_err("the exact source output is valid but full run coverage is incomplete");
    assert!(incomplete.to_string().contains("coverage is incomplete"));
    let concurrent_coverage_after_exact: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM lens_projection_coverage WHERE run_id=$1")
            .bind(concurrent_run_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("coverage after exact accumulated finalization");
    assert_eq!(
        concurrent_coverage_after_exact, 1,
        "exact output validation and coverage must commit together even before full-run completion"
    );
    let rejected_subject = if accepted_subject == "bob" {
        "carol"
    } else {
        "bob"
    };
    let mut post_coverage_mutation = concurrent.clone();
    post_coverage_mutation.facts = vec![fact_input(rejected_subject, source_text)];
    let frozen_error = projection
        .project_fact_batch(&post_coverage_mutation)
        .await
        .expect_err("recorded source coverage freezes its exact output set");
    assert!(frozen_error.to_string().contains("exact replay only"));

    test_db.cleanup().await;
}
