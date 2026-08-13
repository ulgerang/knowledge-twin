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
use twin_query::LensSelection;
use twin_storage_postgres::{
    LensProjectionCoverageSink, LensProjectionRunInput, PostgresStore, lens_projection_run_id,
    migrate,
};

const CODING_MANIFEST: &str =
    include_str!("../../../examples/domain-packs/coding-external/manifest.json");
const CODING_FLOW: &str = include_str!("../../../examples/domain-packs/coding-external/flow.json");

fn uuid_from_seed(seed: u8) -> uuid::Uuid {
    uuid::Uuid::from_bytes([seed; 16])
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
        let admin_pool = PgPoolOptions::new()
            .connect_with(base.clone())
            .await
            .expect("admin pool");
        let schema = format!("twin_lens_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA \"{schema}\""))
            .execute(&admin_pool)
            .await
            .expect("create schema");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(base.options([("search_path", schema.as_str())]))
            .await
            .expect("test pool");
        migrate(&pool).await.expect("migrate");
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
            .expect("postgres pool");
        migrate(&pool).await.expect("migrate");
        TestDb {
            pool,
            admin_pool: None,
            schema: None,
            _container: Some(container),
        }
    }
}

fn manifest() -> PackManifest {
    let mut manifest: PackManifest = serde_json::from_str(CODING_MANIFEST).expect("manifest");
    manifest.state_facets.push("code:other".into());
    manifest.profiles.push("fiction.reference".into());
    manifest.lenses = vec![LensDeclaration {
        lens_id: "code:coverage".into(),
        lens_version: "code:v1".into(),
        input_contract_version: "code:coverage-input-v1".into(),
        output_contract_version: "code:coverage-output-v1".into(),
        execution_kind: LensExecutionKind::Deterministic,
        source_facets: vec!["code:lifecycle".into()],
        output_predicates: vec!["code:interprets".into()],
        max_claims_per_slice: 4,
        max_claims_per_batch: 16,
    }];
    manifest
}

fn coverage_run(
    manifest: PackManifest,
    generator_version: &str,
    boundary: i64,
) -> LensProjectionRunInput {
    let pack_id = manifest.pack_id.clone();
    let pack_version = manifest.pack_version.to_string();
    LensProjectionRunInput {
        run_id: None,
        manifest,
        space: SpaceId::from_uuid(uuid_from_seed(0xA0)),
        profile: profile("coding.external.reference"),
        lens: LensSelection {
            pack_id,
            pack_version,
            lens_id: "code:coverage".into(),
            lens_version: "code:v1".into(),
        },
        generator_version: generator_version.into(),
        canonical_boundary_seq: boundary,
    }
}

fn facet_event(
    template: &PackEventSubmission,
    seed: u8,
    key: &str,
    facet: &str,
    value: &str,
) -> PackEventSubmission {
    let mut submission = template.clone();
    submission.envelope.event_id = EventId::from_uuid(uuid_from_seed(seed));
    submission.envelope.idempotency_key = IdempotencyKey::new(key).expect("idempotency key");
    submission.envelope.source_revision = SourceRevision::new(key).expect("source revision");
    submission.envelope.occurred_at += Duration::seconds(i64::from(seed));
    submission.envelope.entity = Some(EntityId::from_uuid(uuid_from_seed(0xC0)));
    submission.envelope.event = KernelEvent::EntityStateFacetSet {
        payload_version: 1,
        entity: EntityId::from_uuid(uuid_from_seed(0xC0)),
        facet: NonBlank::new(facet).expect("facet"),
        value: serde_json::json!(value),
    };
    submission
}

async fn eligible_sources(pool: &PgPool, manifest: &PackManifest, boundary: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT ledger_sequence FROM events WHERE space_id=$1 AND profile_namespace=$2 \
         AND ledger_sequence <= $3 AND event_type='entity_state_facet_set' \
         AND entity_id IS NOT NULL AND jsonb_typeof(payload->'value')='string' \
         AND payload->>'facet'='code:lifecycle' AND pack_id=$4 AND pack_version=$5 \
         ORDER BY ledger_sequence",
    )
    .bind(uuid_from_seed(0xA0))
    .bind("coding.external.reference")
    .bind(boundary)
    .bind(&manifest.pack_id)
    .bind(manifest.pack_version.to_string())
    .fetch_all(pool)
    .await
    .expect("eligible sources")
}

#[tokio::test]
async fn lens_coverage_is_complete_only_after_every_eligible_source_is_recorded() {
    let test_db = setup().await;
    let pool = &test_db.pool;
    let store = PostgresStore::new(pool.clone());
    let manifest = manifest();
    let flow: Vec<PackEventSubmission> = serde_json::from_str(CODING_FLOW).expect("flow");
    for submission in &flow {
        store
            .append_pack_event(submission, &manifest)
            .await
            .expect("append fixture");
    }
    let wrong_facet = facet_event(&flow[9], 0x70, "lens-wrong-facet", "code:other", "other");
    let wrong_facet_receipt = store
        .append_pack_event(&wrong_facet, &manifest)
        .await
        .expect("wrong facet");

    let mut other_manifest = manifest.clone();
    other_manifest.pack_id = "coding.other.reference".into();
    other_manifest.pack_version = "9.9.9".parse().expect("other Pack version");
    let mut other_pack_source = facet_event(
        &flow[9],
        0x72,
        "lens-other-pack-source",
        "code:lifecycle",
        "other-pack",
    );
    other_pack_source.pack_ref.pack_id = other_manifest.pack_id.clone();
    other_pack_source.pack_ref.pack_version = other_manifest.pack_version.clone();
    let other_pack_receipt = store
        .append_pack_event(&other_pack_source, &other_manifest)
        .await
        .expect("other Pack source");

    let boundary = other_pack_receipt.ledger_sequence;
    let sources = eligible_sources(pool, &manifest, boundary).await;
    assert!(
        sources.len() > 1,
        "fixture must contain several eligible sources"
    );

    let projection = store.lens_projection_store();
    let complete_run = coverage_run(manifest.clone(), "coverage-generator-v1", boundary);
    let expected_id = lens_projection_run_id(&complete_run).expect("run id");
    let replay = projection
        .create_or_replay_lens_run(&complete_run)
        .await
        .expect("create run");
    assert_eq!(replay.run_id, expected_id);
    assert_eq!(
        replay.eligible_source_count,
        i64::try_from(sources.len()).expect("eligible source count"),
        "another Pack must not inflate this Pack's eligible count"
    );
    assert_eq!(
        replay,
        projection
            .create_or_replay_lens_run(&complete_run)
            .await
            .expect("replay run")
    );
    assert!(!replay.complete);

    let persisted_pack: (String, String) =
        sqlx::query_as("SELECT pack_id, pack_version FROM lens_projection_runs WHERE run_id=$1")
            .bind(expected_id.as_slice())
            .fetch_one(pool)
            .await
            .expect("persisted Lens Pack identity");
    assert_eq!(persisted_pack.0, manifest.pack_id);
    assert_eq!(persisted_pack.1, manifest.pack_version.to_string());

    let other_pack_run = coverage_run(
        other_manifest,
        "coverage-generator-v1",
        other_pack_receipt.ledger_sequence,
    );
    assert_ne!(
        lens_projection_run_id(&other_pack_run).expect("other Pack run id"),
        expected_id,
        "Pack identity must participate in the deterministic Lens run id"
    );

    assert!(
        projection
            .record_lens_run_coverage(&complete_run, &[other_pack_receipt.ledger_sequence])
            .await
            .is_err(),
        "another Pack's otherwise eligible event cannot satisfy coverage"
    );
    assert_eq!(
        projection
            .create_or_replay_lens_run(&complete_run)
            .await
            .expect("replay after rejected other Pack coverage")
            .covered_source_count,
        0,
        "rejected cross-Pack coverage must not change the run"
    );

    let mut conflicting = complete_run.clone();
    conflicting.run_id = Some(expected_id);
    conflicting.generator_version = "coverage-generator-conflict".into();
    assert!(
        projection
            .create_or_replay_lens_run(&conflicting)
            .await
            .is_err()
    );

    let covered = projection
        .record_lens_run_coverage(&complete_run, &sources)
        .await
        .expect("zero-output coverage");
    assert_eq!(covered.covered_source_count, covered.eligible_source_count);
    let complete = projection
        .finalize_lens_run(&complete_run)
        .await
        .expect("complete run");
    assert!(
        complete.complete,
        "zero-output coverage must complete the run"
    );
    let claim_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM claims")
        .fetch_one(pool)
        .await
        .expect("claim count");
    assert_eq!(claim_count, 0, "coverage is independent of emitted Claims");

    let partial_run = coverage_run(manifest.clone(), "coverage-generator-partial", boundary);
    projection
        .create_or_replay_lens_run(&partial_run)
        .await
        .expect("partial run");
    projection
        .record_lens_run_coverage(&partial_run, &sources[..1])
        .await
        .expect("partial coverage");
    let partial = projection
        .finalize_lens_run(&partial_run)
        .await
        .expect("partial finalize");
    assert!(!partial.complete);
    assert!(partial.covered_source_count < partial.eligible_source_count);

    assert!(
        projection
            .record_lens_run_coverage(&complete_run, &[wrong_facet_receipt.ledger_sequence])
            .await
            .is_err()
    );
    let mut wrong_profile_run = coverage_run(manifest.clone(), "coverage-generator-fiction", 0);
    wrong_profile_run.profile = profile("fiction.reference");
    projection
        .create_or_replay_lens_run(&wrong_profile_run)
        .await
        .expect("fiction run");
    let mut cross_profile_conflict = wrong_profile_run.clone();
    cross_profile_conflict.generator_version = "coverage-generator-fiction-conflict".into();
    cross_profile_conflict.manifest.lenses[0].max_claims_per_batch -= 1;
    assert!(
        projection
            .create_or_replay_lens_run(&cross_profile_conflict)
            .await
            .is_err(),
        "a Pack/Lens version cannot acquire a profile-local declaration variant"
    );
    assert!(
        projection
            .record_lens_run_coverage(&wrong_profile_run, &sources[..1])
            .await
            .is_err()
    );

    let later = facet_event(
        &flow[9],
        0x71,
        "lens-later-source",
        "code:lifecycle",
        "later",
    );
    let later_receipt = store
        .append_pack_event(&later, &manifest)
        .await
        .expect("later source");
    assert!(
        projection
            .record_lens_run_coverage(&complete_run, &[later_receipt.ledger_sequence])
            .await
            .is_err()
    );

    let extended_run = coverage_run(
        manifest,
        "coverage-generator-extended",
        later_receipt.ledger_sequence,
    );
    projection
        .create_or_replay_lens_run(&extended_run)
        .await
        .expect("extended run");
    projection
        .record_lens_run_coverage(&extended_run, &sources)
        .await
        .expect("old coverage");
    let missing_later = projection
        .finalize_lens_run(&extended_run)
        .await
        .expect("incomplete extended run");
    assert!(!missing_later.complete);
    assert_eq!(
        missing_later.eligible_source_count,
        missing_later.covered_source_count + 1
    );
    projection
        .record_lens_run_coverage(&extended_run, &[later_receipt.ledger_sequence])
        .await
        .expect("later coverage");
    assert!(
        projection
            .finalize_lens_run(&extended_run)
            .await
            .expect("completed extended run")
            .complete
    );

    test_db.cleanup().await;
}
