//! Real PostgreSQL contract evidence for the restricted, disposable Claim sink.

use std::str::FromStr;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};
use time::Duration;
use twin_core::{
    EntityId, EventId, IdempotencyKey, KernelEvent, NonBlank, ProfileNamespace, SourceRevision,
    SpaceId,
};
use twin_domain_sdk::{LensDeclaration, LensExecutionKind, PackEventSubmission, PackManifest};
use twin_query::{ClaimEndpoint, LensSelection};
use twin_storage_postgres::{
    ClaimInput, ClaimProjectionBatch, ClaimProjectionSink, EvidenceSliceInput,
    LensProjectionCoverageSink, LensProjectionRunInput, PostgresStore, ReferentInput,
    TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION, TYPED_FACT_COMPAT_LENS_ID,
    TYPED_FACT_COMPAT_LENS_VERSION, TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION, evidence_slice_id,
    migrate, referent_id,
};

const MANIFEST: &str = include_str!("../../../examples/domain-packs/coding-external/manifest.json");
const FLOW: &str = include_str!("../../../examples/domain-packs/coding-external/flow.json");

fn uuid(seed: u8) -> uuid::Uuid {
    uuid::Uuid::from_bytes([seed; 16])
}

fn space() -> SpaceId {
    SpaceId::from_uuid(uuid(0xA0))
}

fn owner() -> EntityId {
    EntityId::from_uuid(uuid(0xC0))
}

fn profile() -> ProfileNamespace {
    ProfileNamespace::new("coding.external.reference").expect("valid profile")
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

async fn db() -> TestDb {
    if let Ok(url) = std::env::var("TEST_DATABASE_URL") {
        let base = PgConnectOptions::from_str(&url).expect("parse TEST_DATABASE_URL");
        let admin_pool = PgPoolOptions::new()
            .connect_with(base.clone())
            .await
            .expect("connect admin pool");
        let schema = format!("twin_claim_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA \"{schema}\""))
            .execute(&admin_pool)
            .await
            .expect("create isolated schema");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(base.options([("search_path", schema.as_str())]))
            .await
            .expect("connect isolated schema");
        migrate(&pool).await.expect("migrate isolated schema");
        TestDb {
            pool,
            admin_pool: Some(admin_pool),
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
            .expect("start postgres container");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("get postgres port");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(&format!(
                "postgres://postgres:postgres@127.0.0.1:{port}/postgres"
            ))
            .await
            .expect("connect postgres container");
        migrate(&pool).await.expect("migrate container");
        TestDb {
            pool,
            admin_pool: None,
            schema: None,
            _container: Some(container),
        }
    }
}

fn manifest() -> PackManifest {
    let mut manifest: PackManifest = serde_json::from_str(MANIFEST).expect("parse manifest");
    manifest.lenses = [
        ("code:one", 1, 1, LensExecutionKind::Deterministic),
        ("code:two", 1, 1, LensExecutionKind::Deterministic),
        ("code:rich", 16, 64, LensExecutionKind::Deterministic),
        ("code:bounded", 1, 8, LensExecutionKind::Deterministic),
    ]
    .into_iter()
    .map(
        |(lens_id, max_claims_per_slice, max_claims_per_batch, execution_kind)| LensDeclaration {
            lens_id: lens_id.into(),
            lens_version: "code:v1".into(),
            input_contract_version: "code:input-v1".into(),
            output_contract_version: "code:output-v1".into(),
            execution_kind,
            source_facets: vec!["code:lifecycle".into()],
            output_predicates: vec!["code:interprets".into()],
            max_claims_per_slice,
            max_claims_per_batch,
        },
    )
    .collect();
    manifest
}

fn slice(source_set_seq: i64, discriminator: u8) -> EvidenceSliceInput {
    EvidenceSliceInput {
        source_set_seq,
        source_facet: "code:lifecycle".into(),
        segmentation_version: format!("segments:v{discriminator}"),
        segment_metadata: serde_json::json!({"ordinal": discriminator}),
        byte_start: 0,
        byte_end: "code:requested".len() as u32,
    }
}

fn non_string_facet_event(template: &PackEventSubmission) -> PackEventSubmission {
    let mut event = template.clone();
    event.envelope.event_id = EventId::from_uuid(uuid(0xD1));
    event.envelope.idempotency_key = IdempotencyKey::new("claim-non-string").expect("key");
    event.envelope.source_revision =
        SourceRevision::new("claim-non-string").expect("source revision");
    event.envelope.occurred_at += Duration::seconds(201);
    event.envelope.event = KernelEvent::EntityStateFacetSet {
        payload_version: 1,
        entity: owner(),
        facet: NonBlank::new("code:lifecycle").expect("facet"),
        value: serde_json::json!({"not": "a string"}),
    };
    event
}

fn lens_run(manifest: PackManifest, boundary: i64) -> LensProjectionRunInput {
    let pack_id = manifest.pack_id.clone();
    let pack_version = manifest.pack_version.to_string();
    LensProjectionRunInput {
        run_id: None,
        manifest,
        space: space(),
        profile: profile(),
        lens: LensSelection {
            pack_id,
            pack_version,
            lens_id: "code:rich".into(),
            lens_version: "code:v1".into(),
        },
        generator_version: "claim-contract-v1".into(),
        canonical_boundary_seq: boundary,
    }
}

async fn eligible_lens_sources(pool: &PgPool, boundary: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT ledger_sequence FROM events WHERE space_id=$1 AND profile_namespace=$2 \
         AND ledger_sequence <= $3 AND event_type='entity_state_facet_set' \
         AND entity_id IS NOT NULL AND jsonb_typeof(payload->'value')='string' \
         AND payload->>'facet'='code:lifecycle' ORDER BY ledger_sequence",
    )
    .bind(space().as_uuid())
    .bind(profile().as_str())
    .bind(boundary)
    .fetch_all(pool)
    .await
    .expect("eligible Lens sources")
}

fn claim(slice_id: [u8; 32], tag: &str) -> ClaimInput {
    ClaimInput {
        subject: ClaimEndpoint::Entity { entity_id: owner() },
        predicate: "code:interprets".into(),
        object: ClaimEndpoint::Literal {
            value: serde_json::json!(tag),
        },
        state: "affirmed".into(),
        confidence: 0.9,
        valid_time_start: None,
        valid_time_end: None,
        derivation_kind: "extracted".into(),
        derivation_depth: 0,
        derivation_metadata: serde_json::json!({"contract": tag}),
        evidence_slice_ids: vec![slice_id],
    }
}

fn batch(
    manifest: PackManifest,
    lens_id: &str,
    source_set_seq: i64,
    slices: Vec<EvidenceSliceInput>,
    referents: Vec<ReferentInput>,
    claims: Vec<ClaimInput>,
) -> ClaimProjectionBatch {
    let pack_id = manifest.pack_id.clone();
    let pack_version = manifest.pack_version.to_string();
    ClaimProjectionBatch {
        manifest,
        space: space(),
        profile: profile(),
        entity: owner(),
        lens: LensSelection {
            pack_id,
            pack_version,
            lens_id: lens_id.into(),
            lens_version: "code:v1".into(),
        },
        execution_kind: LensExecutionKind::Deterministic,
        generator_version: "claim-contract-v1".into(),
        projected_ledger_seq: source_set_seq,
        slices,
        referents,
        claims,
    }
}

async fn projection_counts(pool: &PgPool) -> (i64, i64, i64, i64) {
    (
        sqlx::query_scalar("SELECT COUNT(*) FROM evidence_slices")
            .fetch_one(pool)
            .await
            .expect("count slices"),
        sqlx::query_scalar("SELECT COUNT(*) FROM referents")
            .fetch_one(pool)
            .await
            .expect("count referents"),
        sqlx::query_scalar("SELECT COUNT(*) FROM claims")
            .fetch_one(pool)
            .await
            .expect("count claims"),
        sqlx::query_scalar("SELECT COUNT(*) FROM claim_evidence_links")
            .fetch_one(pool)
            .await
            .expect("count claim links"),
    )
}

async fn lens_projection_counts(pool: &PgPool) -> (i64, i64, i64) {
    (
        sqlx::query_scalar("SELECT COUNT(*) FROM lens_projection_runs")
            .fetch_one(pool)
            .await
            .expect("count Lens runs"),
        sqlx::query_scalar("SELECT COUNT(*) FROM lens_projection_coverage")
            .fetch_one(pool)
            .await
            .expect("count Lens coverage"),
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM projection_watermarks WHERE projection_name LIKE 'lens:%'",
        )
        .fetch_one(pool)
        .await
        .expect("count Lens watermarks"),
    )
}

async fn canonical_counts(pool: &PgPool) -> (i64, i64, i64, i64) {
    (
        sqlx::query_scalar("SELECT COUNT(*) FROM events")
            .fetch_one(pool)
            .await
            .expect("count events"),
        sqlx::query_scalar("SELECT COUNT(*) FROM assertion_lifecycle_history")
            .fetch_one(pool)
            .await
            .expect("count assertions"),
        sqlx::query_scalar("SELECT COUNT(*) FROM relation_lifecycle_history")
            .fetch_one(pool)
            .await
            .expect("count relations"),
        sqlx::query_scalar("SELECT COUNT(*) FROM current_entities")
            .fetch_one(pool)
            .await
            .expect("count entities"),
    )
}

async fn assert_rejected_unchanged(
    sink: &impl ClaimProjectionSink,
    pool: &PgPool,
    invalid: &ClaimProjectionBatch,
) {
    let before = projection_counts(pool).await;
    assert!(sink.project_claim_batch(invalid).await.is_err());
    assert_eq!(projection_counts(pool).await, before);
}

async fn normalized_projection(pool: &PgPool) -> serde_json::Value {
    sqlx::query_scalar(
        "SELECT jsonb_build_object(\
          'slices', COALESCE((SELECT jsonb_agg(jsonb_build_object('id', encode(slice_id, 'hex'), 'facet', source_facet, 'seq', source_set_seq, 'version', segmentation_version, 'metadata', segment_metadata, 'start', byte_start, 'end', byte_end, 'source_digest', encode(source_digest, 'hex'), 'excerpt_digest', encode(excerpt_digest, 'hex'), 'watermark', projected_ledger_seq) ORDER BY encode(slice_id, 'hex')) FROM evidence_slices), '[]'::jsonb),\
          'referents', COALESCE((SELECT jsonb_agg(jsonb_build_object('id', encode(referent_id, 'hex'), 'slice_id', encode(slice_id, 'hex'), 'mention', normalized_mention, 'candidate', candidate_entity_id) ORDER BY encode(referent_id, 'hex')) FROM referents), '[]'::jsonb),\
          'claims', COALESCE((SELECT jsonb_agg(jsonb_build_object('id', encode(claim_id, 'hex'), 'entity', entity_id, 'subject_kind', subject_kind, 'subject', subject_payload, 'predicate', predicate, 'object_kind', object_kind, 'object', object_payload, 'state', fact_state, 'confidence', confidence, 'metadata', derivation_metadata, 'lens_id', lens_id, 'lens_version', lens_version, 'generator', generator_version, 'watermark', projected_ledger_seq) ORDER BY encode(claim_id, 'hex')) FROM claims), '[]'::jsonb),\
          'links', COALESCE((SELECT jsonb_agg(jsonb_build_object('claim_id', encode(claim_id, 'hex'), 'slice_id', encode(slice_id, 'hex')) ORDER BY encode(claim_id, 'hex'), encode(slice_id, 'hex')) FROM claim_evidence_links), '[]'::jsonb),\
          'lens_runs', COALESCE((SELECT jsonb_agg(jsonb_build_object('id', encode(run_id, 'hex'), 'space', space_id, 'profile', profile_namespace, 'pack_id', pack_id, 'pack_version', pack_version, 'lens_id', lens_id, 'lens_version', lens_version, 'generator', generator_version, 'input', input_contract_version, 'output', output_contract_version, 'facets', declared_source_facets, 'boundary', canonical_boundary_seq, 'complete', complete) ORDER BY encode(run_id, 'hex')) FROM lens_projection_runs), '[]'::jsonb),\
          'lens_coverage', COALESCE((SELECT jsonb_agg(jsonb_build_object('run_id', encode(run_id, 'hex'), 'source_set_seq', source_set_seq) ORDER BY encode(run_id, 'hex'), source_set_seq) FROM lens_projection_coverage), '[]'::jsonb),\
          'lens_watermarks', COALESCE((SELECT jsonb_agg(jsonb_build_object('name', projection_name, 'space', space_id, 'profile', profile_namespace, 'canonical', canonical_ledger_seq, 'projected', projected_ledger_seq) ORDER BY projection_name, space_id, profile_namespace) FROM projection_watermarks WHERE projection_name LIKE 'lens:%'), '[]'::jsonb))",
    )
    .fetch_one(pool)
    .await
    .expect("snapshot projection")
}

#[tokio::test]
async fn claim_projection_contract_suite() {
    let db = db().await;
    let store = PostgresStore::new(db.pool.clone());
    let sink = store.claim_projection_store();
    let base_manifest = manifest();
    let flow: Vec<PackEventSubmission> = serde_json::from_str(FLOW).expect("parse flow");
    let mut receipts = Vec::new();
    for event in &flow[..11] {
        receipts.push(
            store
                .append_pack_event(event, &base_manifest)
                .await
                .expect("append fixture event"),
        );
    }
    let source_set_seq = receipts[9].ledger_sequence;
    let advanced_projection_seq = receipts[10].ledger_sequence;
    let non_string_seq = store
        .append_pack_event(&non_string_facet_event(&flow[9]), &base_manifest)
        .await
        .expect("append non-string facet event")
        .ledger_sequence;
    let canonical_before = canonical_counts(&db.pool).await;

    // 1. The original regression: two bounded Lenses can share one Slice.
    let shared = slice(source_set_seq, 1);
    let shared_id = evidence_slice_id(space(), &profile(), owner(), &shared);
    let one = batch(
        base_manifest.clone(),
        "code:one",
        source_set_seq,
        vec![shared.clone()],
        vec![],
        vec![claim(shared_id, "one")],
    );
    let two = batch(
        base_manifest.clone(),
        "code:two",
        advanced_projection_seq,
        vec![shared],
        vec![],
        vec![claim(shared_id, "two")],
    );
    let one_receipt = sink.project_claim_batch(&one).await.expect("first lens");
    let mut numeric_slice_replay = one.clone();
    numeric_slice_replay.slices[0].segment_metadata = serde_json::json!({"ordinal": 1.0});
    assert_eq!(
        sink.project_claim_batch(&numeric_slice_replay)
            .await
            .expect("JSONB-equivalent Slice replay")
            .claim_ids,
        one_receipt.claim_ids
    );
    let two_receipt = sink.project_claim_batch(&two).await.expect("second lens");
    assert_ne!(one_receipt.claim_ids, two_receipt.claim_ids);
    assert_eq!(projection_counts(&db.pool).await, (1, 0, 2, 2));
    let shared_watermark: i64 =
        sqlx::query_scalar("SELECT projected_ledger_seq FROM evidence_slices WHERE slice_id=$1")
            .bind(shared_id.as_slice())
            .fetch_one(&db.pool)
            .await
            .expect("read shared Slice watermark");
    assert_eq!(
        shared_watermark, source_set_seq,
        "a later Lens reuse must preserve the Slice's earliest AsOf boundary"
    );
    assert_eq!(canonical_counts(&db.pool).await, canonical_before);

    // 2. Endpoint tags prevent a JSON-shaped Literal from merging with Entity.
    let endpoints_slice = slice(source_set_seq, 2);
    let endpoints_id = evidence_slice_id(space(), &profile(), owner(), &endpoints_slice);
    let mut entity_endpoint = claim(endpoints_id, "entity-endpoint");
    entity_endpoint.object = ClaimEndpoint::Entity { entity_id: owner() };
    entity_endpoint.derivation_metadata = serde_json::json!({"contract": "endpoint"});
    let mut literal_endpoint = entity_endpoint.clone();
    literal_endpoint.object = ClaimEndpoint::Literal {
        value: serde_json::json!({"entity_id": owner().as_uuid()}),
    };
    let endpoint_batch = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![endpoints_slice],
        vec![],
        vec![entity_endpoint, literal_endpoint],
    );
    let endpoint_receipt = sink
        .project_claim_batch(&endpoint_batch)
        .await
        .expect("typed endpoints");
    assert_ne!(endpoint_receipt.claim_ids[0], endpoint_receipt.claim_ids[1]);
    let endpoint_kinds: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT object_kind, object_payload FROM claims WHERE claim_id = ANY($1) ORDER BY object_kind",
    )
    .bind(
        endpoint_receipt
            .claim_ids
            .iter()
            .map(|id| id.to_vec())
            .collect::<Vec<_>>(),
    )
    .fetch_all(&db.pool)
    .await
    .expect("read endpoint tags");
    assert_eq!(endpoint_kinds[0].0, "entity");
    assert_eq!(endpoint_kinds[1].0, "literal");
    assert_eq!(
        endpoint_kinds[1].1,
        serde_json::json!({"entity_id": owner().as_uuid()})
    );

    // 3. Same mention in distinct Slice identities remains ambiguous, not canonical.
    let ambiguity_a = slice(source_set_seq, 3);
    let ambiguity_b = slice(source_set_seq, 4);
    let ambiguity_a_id = evidence_slice_id(space(), &profile(), owner(), &ambiguity_a);
    let ambiguity_b_id = evidence_slice_id(space(), &profile(), owner(), &ambiguity_b);
    let referent_a = ReferentInput {
        slice_id: ambiguity_a_id,
        normalized_mention: "the module".into(),
        candidate_entity_id: None,
    };
    let referent_b = ReferentInput {
        slice_id: ambiguity_b_id,
        normalized_mention: "the module".into(),
        candidate_entity_id: None,
    };
    let referent_a_id = referent_id(space(), &profile(), ambiguity_a_id, "the module");
    let referent_b_id = referent_id(space(), &profile(), ambiguity_b_id, "the module");
    let mut ambiguity_claim_a = claim(ambiguity_a_id, "ambiguity-a");
    ambiguity_claim_a.object = ClaimEndpoint::Referent {
        referent_id: hex::encode(referent_a_id),
    };
    let mut ambiguity_claim_b = claim(ambiguity_b_id, "ambiguity-b");
    ambiguity_claim_b.object = ClaimEndpoint::Referent {
        referent_id: hex::encode(referent_b_id),
    };
    let entities_before_ambiguity = canonical_counts(&db.pool).await.3;
    let ambiguity_batch = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![ambiguity_a, ambiguity_b],
        vec![referent_a, referent_b],
        vec![ambiguity_claim_a, ambiguity_claim_b],
    );
    let ambiguity_receipt = sink
        .project_claim_batch(&ambiguity_batch)
        .await
        .expect("ambiguous referents");
    assert_ne!(
        ambiguity_receipt.referent_ids[0],
        ambiguity_receipt.referent_ids[1]
    );
    let candidates: Vec<Option<uuid::Uuid>> = sqlx::query_scalar(
        "SELECT candidate_entity_id FROM referents WHERE referent_id = ANY($1) ORDER BY referent_id",
    )
    .bind(
        ambiguity_receipt
            .referent_ids
            .iter()
            .map(|id| id.to_vec())
            .collect::<Vec<_>>(),
    )
    .fetch_all(&db.pool)
    .await
    .expect("read ambiguity candidates");
    assert_eq!(candidates, vec![None, None]);
    assert_eq!(
        canonical_counts(&db.pool).await.3,
        entities_before_ambiguity
    );

    let uppercase_slice = slice(source_set_seq, 16);
    let uppercase_slice_id = evidence_slice_id(space(), &profile(), owner(), &uppercase_slice);
    let mut uppercase_referent = claim(uppercase_slice_id, "uppercase-referent");
    uppercase_referent.object = ClaimEndpoint::Referent {
        referent_id: hex::encode_upper(referent_a_id),
    };
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:rich",
            source_set_seq,
            vec![uppercase_slice],
            vec![],
            vec![uppercase_referent],
        ),
    )
    .await;

    // 4. Candidate projection keeps contradiction instead of collapsing it.
    let contradiction_slice = slice(source_set_seq, 5);
    let contradiction_id = evidence_slice_id(space(), &profile(), owner(), &contradiction_slice);
    let affirmed = claim(contradiction_id, "contradiction");
    let mut negated = affirmed.clone();
    negated.state = "negated".into();
    let contradiction_receipt = sink
        .project_claim_batch(&batch(
            base_manifest.clone(),
            "code:rich",
            source_set_seq,
            vec![contradiction_slice],
            vec![],
            vec![affirmed, negated],
        ))
        .await
        .expect("contradictory claims");
    let states: Vec<String> = sqlx::query_scalar(
        "SELECT fact_state FROM claims WHERE claim_id = ANY($1) ORDER BY fact_state",
    )
    .bind(
        contradiction_receipt
            .claim_ids
            .iter()
            .map(|id| id.to_vec())
            .collect::<Vec<_>>(),
    )
    .fetch_all(&db.pool)
    .await
    .expect("read contradiction");
    assert_eq!(states, vec!["affirmed", "negated"]);

    // 5. Stable identity excludes confidence: exact replay is idempotent, drift fails atomically.
    let replay_slice = slice(source_set_seq, 6);
    let replay_id = evidence_slice_id(space(), &profile(), owner(), &replay_slice);
    let replay = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![replay_slice],
        vec![],
        vec![claim(replay_id, "replay")],
    );
    let replay_receipt = sink
        .project_claim_batch(&replay)
        .await
        .expect("initial replay");
    let counts_after_replay = projection_counts(&db.pool).await;
    assert_eq!(
        sink.project_claim_batch(&replay)
            .await
            .expect("exact replay")
            .claim_ids,
        replay_receipt.claim_ids
    );
    assert_eq!(projection_counts(&db.pool).await, counts_after_replay);
    let mut later_replay = replay.clone();
    later_replay.projected_ledger_seq = advanced_projection_seq;
    assert_eq!(
        sink.project_claim_batch(&later_replay)
            .await
            .expect("same Claim at a later projection boundary")
            .claim_ids,
        replay_receipt.claim_ids
    );
    assert_eq!(projection_counts(&db.pool).await, counts_after_replay);
    let replay_watermark: i64 =
        sqlx::query_scalar("SELECT projected_ledger_seq FROM claims WHERE claim_id=$1")
            .bind(replay_receipt.claim_ids[0].as_slice())
            .fetch_one(&db.pool)
            .await
            .expect("read replayed Claim watermark");
    assert_eq!(
        replay_watermark, source_set_seq,
        "an identical later replay must not hide a Claim from an earlier AsOf view"
    );
    let mut changed_confidence = replay.clone();
    changed_confidence.claims[0].confidence = 0.1;
    assert_rejected_unchanged(&sink, &db.pool, &changed_confidence).await;
    let persisted_confidence: f64 =
        sqlx::query_scalar("SELECT confidence FROM claims WHERE claim_id=$1")
            .bind(replay_receipt.claim_ids[0].as_slice())
            .fetch_one(&db.pool)
            .await
            .expect("read stored confidence");
    assert_eq!(persisted_confidence, 0.9);

    let numeric_slice = slice(source_set_seq, 18);
    let numeric_slice_id = evidence_slice_id(space(), &profile(), owner(), &numeric_slice);
    let mut numeric_claim = claim(numeric_slice_id, "numeric-jsonb");
    numeric_claim.object = ClaimEndpoint::Literal {
        value: serde_json::json!({"rank": 1}),
    };
    numeric_claim.derivation_metadata = serde_json::json!({"weight": 1});
    let numeric_batch = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![numeric_slice],
        vec![],
        vec![numeric_claim],
    );
    let numeric_receipt = sink
        .project_claim_batch(&numeric_batch)
        .await
        .expect("integer JSON Claim");
    let numeric_counts = projection_counts(&db.pool).await;
    let mut numeric_equivalent = numeric_batch.clone();
    numeric_equivalent.claims[0].object = ClaimEndpoint::Literal {
        value: serde_json::json!({"rank": 1.0}),
    };
    numeric_equivalent.claims[0].derivation_metadata = serde_json::json!({"weight": 1.0});
    assert_eq!(
        sink.project_claim_batch(&numeric_equivalent)
            .await
            .expect("JSONB-equivalent numeric Claim replay")
            .claim_ids,
        numeric_receipt.claim_ids
    );
    assert_eq!(projection_counts(&db.pool).await, numeric_counts);

    // Stable time identity follows PostgreSQL's UTC microsecond value, not a
    // caller's offset or sub-microsecond representation.
    let temporal_slice = slice(source_set_seq, 19);
    let temporal_slice_id = evidence_slice_id(space(), &profile(), owner(), &temporal_slice);
    let instant =
        time::OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("temporal instant");
    let mut temporal_claim = claim(temporal_slice_id, "temporal-identity");
    temporal_claim.valid_time_start = Some(instant + time::Duration::nanoseconds(999));
    let temporal_batch = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![temporal_slice],
        vec![],
        vec![temporal_claim],
    );
    let temporal_receipt = sink
        .project_claim_batch(&temporal_batch)
        .await
        .expect("initial temporal Claim");
    let temporal_counts = projection_counts(&db.pool).await;
    let mut equivalent_temporal_batch = temporal_batch.clone();
    equivalent_temporal_batch.claims[0].valid_time_start =
        Some(instant.to_offset(time::UtcOffset::from_hms(9, 0, 0).expect("UTC+9")));
    assert_eq!(
        sink.project_claim_batch(&equivalent_temporal_batch)
            .await
            .expect("database-equivalent temporal replay")
            .claim_ids,
        temporal_receipt.claim_ids
    );
    assert_eq!(projection_counts(&db.pool).await, temporal_counts);

    let overlinked_slices: Vec<_> = (20_u8..85)
        .map(|discriminator| slice(source_set_seq, discriminator))
        .collect();
    let overlinked_ids: Vec<[u8; 32]> = overlinked_slices
        .iter()
        .map(|evidence| evidence_slice_id(space(), &profile(), owner(), evidence))
        .collect();
    let mut overlinked_claim = claim(overlinked_ids[0], "overlinked");
    overlinked_claim.evidence_slice_ids = overlinked_ids;
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:rich",
            source_set_seq,
            overlinked_slices,
            vec![],
            vec![overlinked_claim],
        ),
    )
    .await;

    // 6. Evidence identities have set semantics: order cannot create a new Claim
    // or select a different denormalized primary Evidence Slice.
    let evidence_a = slice(source_set_seq, 14);
    let mut evidence_b = slice(source_set_seq, 15);
    evidence_b.byte_start = "code:".len() as u32;
    let evidence_a_id = evidence_slice_id(space(), &profile(), owner(), &evidence_a);
    let evidence_b_id = evidence_slice_id(space(), &profile(), owner(), &evidence_b);
    let mut set_claim = claim(evidence_a_id, "evidence-set");
    set_claim.evidence_slice_ids = vec![evidence_b_id, evidence_a_id];
    let evidence_set_batch = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![evidence_a, evidence_b],
        vec![],
        vec![set_claim],
    );
    let evidence_set_receipt = sink
        .project_claim_batch(&evidence_set_batch)
        .await
        .expect("project unordered evidence set");
    let counts_after_evidence_set = projection_counts(&db.pool).await;
    let mut reordered_evidence_batch = evidence_set_batch.clone();
    reordered_evidence_batch.claims[0]
        .evidence_slice_ids
        .reverse();
    assert_eq!(
        sink.project_claim_batch(&reordered_evidence_batch)
            .await
            .expect("replay reordered evidence set")
            .claim_ids,
        evidence_set_receipt.claim_ids
    );
    assert_eq!(projection_counts(&db.pool).await, counts_after_evidence_set);
    let primary_slice: Vec<u8> = sqlx::query_scalar(
        "SELECT es.slice_id FROM claims c JOIN claim_evidence_links cel ON cel.claim_id=c.claim_id \
         JOIN evidence_slices es ON es.slice_id=cel.slice_id \
         AND es.source_set_seq=c.source_set_seq AND es.source_facet=c.source_facet \
         AND es.source_digest=c.source_digest AND es.byte_start=c.byte_start \
         AND es.byte_end=c.byte_end AND es.excerpt_digest=c.excerpt_digest \
         WHERE c.claim_id=$1",
    )
    .bind(evidence_set_receipt.claim_ids[0].as_slice())
    .fetch_one(&db.pool)
    .await
    .expect("read canonical primary evidence");
    assert_eq!(
        primary_slice,
        [evidence_a_id, evidence_b_id]
            .into_iter()
            .min()
            .expect("evidence")
            .to_vec()
    );

    // 7. Every contract rejection leaves the disposable projection untouched.
    let invalid_slice = slice(source_set_seq, 7);
    let invalid_id = evidence_slice_id(space(), &profile(), owner(), &invalid_slice);
    let valid_template = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![invalid_slice.clone()],
        vec![],
        vec![claim(invalid_id, "invalid-template")],
    );
    let reserved_slice = slice(source_set_seq, 17);
    let reserved_id = evidence_slice_id(space(), &profile(), owner(), &reserved_slice);
    let mut reserved_manifest = base_manifest.clone();
    reserved_manifest.lenses.push(LensDeclaration {
        lens_id: TYPED_FACT_COMPAT_LENS_ID.into(),
        lens_version: TYPED_FACT_COMPAT_LENS_VERSION.into(),
        input_contract_version: TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION.into(),
        output_contract_version: TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION.into(),
        execution_kind: LensExecutionKind::Deterministic,
        source_facets: vec!["code:lifecycle".into()],
        output_predicates: vec!["code:interprets".into()],
        max_claims_per_slice: 8,
        max_claims_per_batch: 8,
    });
    let mut reserved = batch(
        reserved_manifest,
        TYPED_FACT_COMPAT_LENS_ID,
        source_set_seq,
        vec![reserved_slice],
        vec![],
        vec![claim(reserved_id, "reserved-compat-lens")],
    );
    reserved.lens.lens_version = TYPED_FACT_COMPAT_LENS_VERSION.into();
    assert_rejected_unchanged(&sink, &db.pool, &reserved).await;
    let non_string_slice = slice(non_string_seq, 16);
    let non_string_id = evidence_slice_id(space(), &profile(), owner(), &non_string_slice);
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:rich",
            non_string_seq,
            vec![non_string_slice],
            vec![],
            vec![claim(non_string_id, "non-string-source")],
        ),
    )
    .await;
    let mut undeclared_lens = valid_template.clone();
    undeclared_lens.lens.lens_id = "code:missing".into();
    assert_rejected_unchanged(&sink, &db.pool, &undeclared_lens).await;
    let mut undeclared_lens_version = valid_template.clone();
    undeclared_lens_version.lens.lens_version = "code:v2".into();
    assert_rejected_unchanged(&sink, &db.pool, &undeclared_lens_version).await;
    let mut undeclared_profile = valid_template.clone();
    undeclared_profile.profile = ProfileNamespace::new("fiction.reference").expect("profile");
    assert_rejected_unchanged(&sink, &db.pool, &undeclared_profile).await;
    let mut execution_mismatch = valid_template.clone();
    execution_mismatch.execution_kind = LensExecutionKind::ExternalProjection;
    assert_rejected_unchanged(&sink, &db.pool, &execution_mismatch).await;
    let predicate_slice = slice(source_set_seq, 8);
    let predicate_id = evidence_slice_id(space(), &profile(), owner(), &predicate_slice);
    let mut undeclared_predicate = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![predicate_slice],
        vec![],
        vec![claim(predicate_id, "rollback-predicate")],
    );
    undeclared_predicate.claims[0].predicate = "code:undeclared".into();
    assert_rejected_unchanged(&sink, &db.pool, &undeclared_predicate).await;
    let facet_slice = EvidenceSliceInput {
        source_facet: "code:undeclared".into(),
        ..slice(source_set_seq, 9)
    };
    let facet_id = evidence_slice_id(space(), &profile(), owner(), &facet_slice);
    let undeclared_facet = batch(
        base_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![facet_slice],
        vec![],
        vec![claim(facet_id, "rollback-facet")],
    );
    assert_rejected_unchanged(&sink, &db.pool, &undeclared_facet).await;
    let bounded_slice = slice(source_set_seq, 10);
    let bounded_id = evidence_slice_id(space(), &profile(), owner(), &bounded_slice);
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:bounded",
            source_set_seq,
            vec![bounded_slice],
            vec![],
            vec![claim(bounded_id, "bound-a"), claim(bounded_id, "bound-b")],
        ),
    )
    .await;
    let duplicate_slice = slice(source_set_seq, 11);
    let duplicate_id = evidence_slice_id(space(), &profile(), owner(), &duplicate_slice);
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:rich",
            source_set_seq,
            vec![duplicate_slice.clone(), duplicate_slice],
            vec![],
            vec![claim(duplicate_id, "duplicate-slice")],
        ),
    )
    .await;
    let duplicate_ref_slice = slice(source_set_seq, 12);
    let duplicate_ref_id = evidence_slice_id(space(), &profile(), owner(), &duplicate_ref_slice);
    let duplicate_ref = ReferentInput {
        slice_id: duplicate_ref_id,
        normalized_mention: "duplicate".into(),
        candidate_entity_id: None,
    };
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:rich",
            source_set_seq,
            vec![duplicate_ref_slice],
            vec![duplicate_ref.clone(), duplicate_ref],
            vec![claim(duplicate_ref_id, "duplicate-referent")],
        ),
    )
    .await;
    let duplicate_claim_slice = slice(source_set_seq, 13);
    let duplicate_claim_id =
        evidence_slice_id(space(), &profile(), owner(), &duplicate_claim_slice);
    let duplicate_claim = claim(duplicate_claim_id, "duplicate-claim");
    assert_rejected_unchanged(
        &sink,
        &db.pool,
        &batch(
            base_manifest.clone(),
            "code:rich",
            source_set_seq,
            vec![duplicate_claim_slice],
            vec![],
            vec![duplicate_claim.clone(), duplicate_claim],
        ),
    )
    .await;

    // 8. Delete every Claim/Lens projection row, replay exact inputs, and
    // compare normalized state without changing canonical history.
    let lens_projection = store.lens_projection_store();
    let rebuild_run = lens_run(base_manifest.clone(), advanced_projection_seq);
    let rebuild_coverage = eligible_lens_sources(&db.pool, advanced_projection_seq).await;
    lens_projection
        .create_or_replay_lens_run(&rebuild_run)
        .await
        .expect("create rebuild Lens run");
    lens_projection
        .record_lens_run_coverage(&rebuild_run, &rebuild_coverage)
        .await
        .expect("record rebuild Lens coverage");
    assert!(
        lens_projection
            .finalize_lens_run(&rebuild_run)
            .await
            .expect("finalize rebuild Lens run")
            .complete
    );
    let lens_counts_before_rebuild = lens_projection_counts(&db.pool).await;
    assert_eq!(lens_counts_before_rebuild.0, 1);
    assert!(lens_counts_before_rebuild.1 > 0);
    assert_eq!(lens_counts_before_rebuild.2, 1);
    let snapshot = normalized_projection(&db.pool).await;
    let canonical_before_rebuild = canonical_counts(&db.pool).await;
    sqlx::query(
        "DELETE FROM lens_projection_coverage WHERE run_id IN (SELECT run_id FROM lens_projection_runs WHERE space_id=$1 AND profile_namespace=$2)",
    )
    .bind(space().as_uuid())
    .bind(profile().as_str())
    .execute(&db.pool)
    .await
    .expect("delete Lens coverage");
    sqlx::query(
        "DELETE FROM projection_watermarks WHERE projection_name LIKE 'lens:%' AND space_id=$1 AND profile_namespace=$2",
    )
    .bind(space().as_uuid())
    .bind(profile().as_str())
    .execute(&db.pool)
    .await
    .expect("delete Lens watermark");
    sqlx::query("DELETE FROM lens_projection_runs WHERE space_id=$1 AND profile_namespace=$2")
        .bind(space().as_uuid())
        .bind(profile().as_str())
        .execute(&db.pool)
        .await
        .expect("delete Lens runs");
    sqlx::query(
        "DELETE FROM claim_evidence_links WHERE claim_id IN (SELECT claim_id FROM claims WHERE space_id=$1 AND profile_namespace=$2)",
    )
    .bind(space().as_uuid())
    .bind(profile().as_str())
    .execute(&db.pool)
    .await
    .expect("delete claim links");
    sqlx::query("DELETE FROM referents WHERE space_id=$1 AND profile_namespace=$2")
        .bind(space().as_uuid())
        .bind(profile().as_str())
        .execute(&db.pool)
        .await
        .expect("delete referents");
    sqlx::query("DELETE FROM claims WHERE space_id=$1 AND profile_namespace=$2")
        .bind(space().as_uuid())
        .bind(profile().as_str())
        .execute(&db.pool)
        .await
        .expect("delete claims");
    sqlx::query("DELETE FROM evidence_slices WHERE space_id=$1 AND profile_namespace=$2")
        .bind(space().as_uuid())
        .bind(profile().as_str())
        .execute(&db.pool)
        .await
        .expect("delete slices");
    assert_eq!(projection_counts(&db.pool).await, (0, 0, 0, 0));
    assert_eq!(lens_projection_counts(&db.pool).await, (0, 0, 0));
    for fixed in [
        &two,
        &one,
        &endpoint_batch,
        &ambiguity_batch,
        &later_replay,
        &replay,
        &numeric_batch,
        &temporal_batch,
        &reordered_evidence_batch,
        &evidence_set_batch,
    ] {
        sink.project_claim_batch(fixed)
            .await
            .expect("replay fixed batch");
    }
    // Reconstruct the fixed contradiction batch exactly as it was submitted.
    let contradiction_slice = slice(source_set_seq, 5);
    let contradiction_id = evidence_slice_id(space(), &profile(), owner(), &contradiction_slice);
    let affirmed = claim(contradiction_id, "contradiction");
    let mut negated = affirmed.clone();
    negated.state = "negated".into();
    sink.project_claim_batch(&batch(
        base_manifest,
        "code:rich",
        source_set_seq,
        vec![contradiction_slice],
        vec![],
        vec![affirmed, negated],
    ))
    .await
    .expect("replay contradiction batch");
    lens_projection
        .create_or_replay_lens_run(&rebuild_run)
        .await
        .expect("rebuild Lens run");
    lens_projection
        .record_lens_run_coverage(&rebuild_run, &rebuild_coverage)
        .await
        .expect("rebuild Lens coverage");
    lens_projection
        .finalize_lens_run(&rebuild_run)
        .await
        .expect("rebuild Lens watermark");
    assert_eq!(normalized_projection(&db.pool).await, snapshot);
    assert_eq!(
        lens_projection_counts(&db.pool).await,
        lens_counts_before_rebuild
    );
    assert_eq!(canonical_counts(&db.pool).await, canonical_before_rebuild);
    assert_eq!(canonical_counts(&db.pool).await, canonical_before);
    db.cleanup().await;
}

#[tokio::test]
async fn claim_fanout_bound_is_global_replay_safe_and_concurrent() {
    let db = db().await;
    let store = PostgresStore::new(db.pool.clone());
    let sink = store.claim_projection_store();
    let base_manifest = manifest();
    let flow: Vec<PackEventSubmission> = serde_json::from_str(FLOW).expect("parse flow");
    let mut source_set_seq = 0;
    for (index, event) in flow[..11].iter().enumerate() {
        let receipt = store
            .append_pack_event(event, &base_manifest)
            .await
            .expect("append fixture event");
        if index == 9 {
            source_set_seq = receipt.ledger_sequence;
        }
    }

    // The bound applies across batches, while an exact replay adds no global
    // Slice/Claim association and remains idempotent.
    let sequential_slice = slice(source_set_seq, 90);
    let sequential_slice_id = evidence_slice_id(space(), &profile(), owner(), &sequential_slice);
    let first = batch(
        base_manifest.clone(),
        "code:bounded",
        source_set_seq,
        vec![sequential_slice.clone()],
        vec![],
        vec![claim(sequential_slice_id, "global-first")],
    );
    let first_receipt = sink
        .project_claim_batch(&first)
        .await
        .expect("first globally bounded Claim");
    let after_first = projection_counts(&db.pool).await;
    assert_eq!(
        sink.project_claim_batch(&first)
            .await
            .expect("exact globally bounded replay")
            .claim_ids,
        first_receipt.claim_ids
    );
    assert_eq!(projection_counts(&db.pool).await, after_first);

    let overflow = batch(
        base_manifest.clone(),
        "code:bounded",
        source_set_seq,
        vec![sequential_slice],
        vec![],
        vec![claim(sequential_slice_id, "global-overflow")],
    );
    let overflow_error = sink
        .project_claim_batch(&overflow)
        .await
        .expect_err("a later batch must not bypass the global fan-out bound");
    assert!(
        overflow_error
            .to_string()
            .contains("across projection batches")
    );
    assert_eq!(projection_counts(&db.pool).await, after_first);

    // Start with one of two allowed Claims, then race two distinct additions.
    // Transaction-scoped fan-out locks permit exactly one of the competitors.
    let mut concurrent_manifest = base_manifest;
    concurrent_manifest
        .lenses
        .iter_mut()
        .find(|lens| lens.lens_id == "code:rich")
        .expect("rich Lens")
        .max_claims_per_slice = 2;
    let concurrent_slice = slice(source_set_seq, 91);
    let concurrent_slice_id = evidence_slice_id(space(), &profile(), owner(), &concurrent_slice);
    let baseline = batch(
        concurrent_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![concurrent_slice.clone()],
        vec![],
        vec![claim(concurrent_slice_id, "concurrent-baseline")],
    );
    sink.project_claim_batch(&baseline)
        .await
        .expect("concurrent fan-out baseline");
    let left = batch(
        concurrent_manifest.clone(),
        "code:rich",
        source_set_seq,
        vec![concurrent_slice.clone()],
        vec![],
        vec![claim(concurrent_slice_id, "concurrent-left")],
    );
    let right = batch(
        concurrent_manifest,
        "code:rich",
        source_set_seq,
        vec![concurrent_slice],
        vec![],
        vec![claim(concurrent_slice_id, "concurrent-right")],
    );
    let (left_result, right_result) = tokio::join!(
        sink.project_claim_batch(&left),
        sink.project_claim_batch(&right)
    );
    assert_eq!(
        usize::from(left_result.is_ok()) + usize::from(right_result.is_ok()),
        1,
        "exactly one racing batch may consume the remaining fan-out slot"
    );
    let persisted: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT c.claim_id) FROM claims c \
         JOIN claim_evidence_links cel ON cel.claim_id=c.claim_id \
         WHERE c.space_id=$1 AND c.profile_namespace=$2 AND c.lens_id='code:rich' \
         AND c.lens_version='code:v1' AND c.generator_version='claim-contract-v1' \
         AND cel.slice_id=$3",
    )
    .bind(space().as_uuid())
    .bind(profile().as_str())
    .bind(concurrent_slice_id.as_slice())
    .fetch_one(&db.pool)
    .await
    .expect("count concurrent fan-out");
    assert_eq!(persisted, 2);

    db.cleanup().await;
}
