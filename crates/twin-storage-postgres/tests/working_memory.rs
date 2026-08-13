use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};
use time::Duration;
use twin_core::{
    EntityId, EventId, IdempotencyKey, KernelEvent, NonBlank, ProfileNamespace, ScopeId,
    SourceRevision, SpaceId,
};
use twin_domain_sdk::{LensDeclaration, LensExecutionKind, PackEventSubmission, PackManifest};
use twin_query::{
    ClaimEndpoint, ClaimSelector, FacetConstraint, HardFilters, LensSelection, QueryBoundary,
    QueryBudget, QueryConsistency, WorkingMemoryRequest,
};
use twin_storage_postgres::{
    ClaimInput, ClaimProjectionBatch, ClaimProjectionSink, EvidenceSliceInput,
    LensProjectionCoverageSink, LensProjectionRunInput, PostgresStore, ReferentInput,
    evidence_slice_id, migrate,
};

const MANIFEST: &str = include_str!("../../../examples/domain-packs/coding-external/manifest.json");
const FLOW: &str = include_str!("../../../examples/domain-packs/coding-external/flow.json");

fn uuid(seed: u8) -> uuid::Uuid {
    uuid::Uuid::from_bytes([seed; 16])
}
fn entity(seed: u8) -> EntityId {
    EntityId::from_uuid(uuid(seed))
}
fn scope(seed: u8) -> ScopeId {
    ScopeId::from_uuid(uuid(seed))
}
fn profile() -> ProfileNamespace {
    ProfileNamespace::new("coding.external.reference").unwrap()
}

struct Db {
    pool: PgPool,
    _container: testcontainers::ContainerAsync<GenericImage>,
}
async fn db() -> Db {
    let container = GenericImage::new("postgres", "17-alpine")
        .with_wait_for(WaitFor::message_on_stderr(
            "database system is ready to accept connections",
        ))
        .with_env_var("POSTGRES_PASSWORD", "postgres")
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(5432.tcp()).await.unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(&format!(
            "postgres://postgres:postgres@127.0.0.1:{port}/postgres"
        ))
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    Db {
        pool,
        _container: container,
    }
}

fn manifest() -> PackManifest {
    let mut manifest: PackManifest = serde_json::from_str(MANIFEST).unwrap();
    manifest.state_facets.push("code:other".into());
    manifest.lenses = vec![LensDeclaration {
        lens_id: "code:working-memory".into(),
        lens_version: "code:v1".into(),
        input_contract_version: "code:wm-input-v1".into(),
        output_contract_version: "code:wm-output-v1".into(),
        execution_kind: LensExecutionKind::Deterministic,
        source_facets: vec!["code:lifecycle".into(), "code:other".into()],
        output_predicates: vec!["code:interprets".into()],
        max_claims_per_slice: 8,
        max_claims_per_batch: 16,
    }];
    manifest
}
fn request(
    consistency: QueryConsistency,
    root: ScopeId,
    recursive: bool,
    max_claims: u32,
) -> WorkingMemoryRequest {
    WorkingMemoryRequest {
        task_key: "wm-test".into(),
        filters: HardFilters {
            target_space: SpaceId::from_uuid(uuid(0xA0)),
            target_profiles: vec![profile()],
            permitted_scope_roots: vec![root],
            recursive_scopes: recursive,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        consistency,
        lenses: vec![LensSelection {
            pack_id: "coding.external.reference".into(),
            pack_version: "0.1.0".into(),
            lens_id: "code:working-memory".into(),
            lens_version: "code:v1".into(),
        }],
        selector: ClaimSelector {
            predicates: Some(vec!["code:interprets".into()]),
            endpoint: None,
            max_claims,
        },
        budget: QueryBudget::default(),
    }
}
fn run(manifest: PackManifest, boundary: i64) -> LensProjectionRunInput {
    let pack_id = manifest.pack_id.clone();
    let pack_version = manifest.pack_version.to_string();
    LensProjectionRunInput {
        run_id: None,
        manifest,
        space: SpaceId::from_uuid(uuid(0xA0)),
        profile: profile(),
        lens: LensSelection {
            pack_id,
            pack_version,
            lens_id: "code:working-memory".into(),
            lens_version: "code:v1".into(),
        },
        generator_version: "wm-generator-v1".into(),
        canonical_boundary_seq: boundary,
    }
}
fn other_event(template: &PackEventSubmission) -> PackEventSubmission {
    let mut event = template.clone();
    event.envelope.event_id = EventId::from_uuid(uuid(0x71));
    event.envelope.idempotency_key = IdempotencyKey::new("working-memory-other").unwrap();
    event.envelope.source_revision = SourceRevision::new("working-memory-other").unwrap();
    event.envelope.occurred_at += Duration::seconds(101);
    event.envelope.event = KernelEvent::EntityStateFacetSet {
        payload_version: 1,
        entity: entity(0xC0),
        facet: NonBlank::new("code:other").unwrap(),
        value: serde_json::json!("supporting evidence"),
    };
    event
}
fn referent_facet_event(
    template: &PackEventSubmission,
    seed: u8,
    key: &str,
    facet: &str,
    value: &str,
) -> PackEventSubmission {
    let mut event = template.clone();
    event.envelope.event_id = EventId::from_uuid(uuid(seed));
    event.envelope.idempotency_key = IdempotencyKey::new(key).unwrap();
    event.envelope.source_revision = SourceRevision::new(key).unwrap();
    event.envelope.occurred_at += Duration::seconds(200 + i64::from(seed));
    event.envelope.event = KernelEvent::EntityStateFacetSet {
        payload_version: 1,
        entity: entity(0xC0),
        facet: NonBlank::new(facet).unwrap(),
        value: serde_json::json!(value),
    };
    event
}
async fn coverage(pool: &PgPool, boundary: i64) -> Vec<i64> {
    sqlx::query_scalar("SELECT ledger_sequence FROM events WHERE space_id=$1 AND profile_namespace=$2 AND ledger_sequence <= $3 AND event_type='entity_state_facet_set' AND jsonb_typeof(payload->'value')='string' AND payload->>'facet'=ANY($4) ORDER BY ledger_sequence")
        .bind(uuid(0xA0)).bind("coding.external.reference").bind(boundary).bind(vec!["code:lifecycle", "code:other"]).fetch_all(pool).await.unwrap()
}

#[tokio::test]
async fn working_memory_is_temporal_complete_and_read_only() {
    let db = db().await;
    let store = PostgresStore::new(db.pool.clone());
    let manifest = manifest();
    let flow: Vec<PackEventSubmission> = serde_json::from_str(FLOW).unwrap();
    let mut receipts = Vec::new();
    for event in &flow[..10] {
        receipts.push(store.append_pack_event(event, &manifest).await.unwrap());
    }
    let old = receipts[9].ledger_sequence;
    let supporting = store
        .append_pack_event(&other_event(&flow[9]), &manifest)
        .await
        .unwrap()
        .ledger_sequence;
    for event in &flow[10..] {
        receipts.push(store.append_pack_event(event, &manifest).await.unwrap());
    }
    let final_boundary: i64 = sqlx::query_scalar("SELECT MAX(ledger_sequence) FROM events")
        .fetch_one(&db.pool)
        .await
        .unwrap();

    let first = EvidenceSliceInput {
        source_set_seq: old,
        source_facet: "code:lifecycle".into(),
        segmentation_version: "segments:v1".into(),
        segment_metadata: serde_json::json!({"ordinal":0}),
        byte_start: 0,
        byte_end: "code:requested".len() as u32,
    };
    let second = EvidenceSliceInput {
        source_set_seq: supporting,
        source_facet: "code:other".into(),
        segmentation_version: "segments:v1".into(),
        segment_metadata: serde_json::json!({"ordinal":1}),
        byte_start: 0,
        byte_end: "supporting evidence".len() as u32,
    };
    let first_id = evidence_slice_id(
        SpaceId::from_uuid(uuid(0xA0)),
        &profile(),
        entity(0xC0),
        &first,
    );
    let second_id = evidence_slice_id(
        SpaceId::from_uuid(uuid(0xA0)),
        &profile(),
        entity(0xC0),
        &second,
    );
    let claim_batch = ClaimProjectionBatch {
        manifest: manifest.clone(),
        space: SpaceId::from_uuid(uuid(0xA0)),
        profile: profile(),
        entity: entity(0xC0),
        lens: LensSelection {
            pack_id: manifest.pack_id.clone(),
            pack_version: manifest.pack_version.to_string(),
            lens_id: "code:working-memory".into(),
            lens_version: "code:v1".into(),
        },
        execution_kind: LensExecutionKind::Deterministic,
        generator_version: "wm-generator-v1".into(),
        projected_ledger_seq: supporting,
        slices: vec![first.clone(), second.clone()],
        referents: vec![ReferentInput {
            slice_id: second_id,
            normalized_mention: "component-y".into(),
            candidate_entity_id: Some(entity(0xC1)),
        }],
        claims: vec![
            ClaimInput {
                subject: ClaimEndpoint::Entity {
                    entity_id: entity(0xC0),
                },
                predicate: "code:interprets".into(),
                object: ClaimEndpoint::Literal {
                    value: serde_json::json!("literal"),
                },
                state: "affirmed".into(),
                confidence: 0.9,
                valid_time_start: None,
                valid_time_end: None,
                derivation_kind: "extracted".into(),
                derivation_depth: 0,
                derivation_metadata: serde_json::json!({"kind":"literal"}),
                evidence_slice_ids: vec![first_id, second_id],
            },
            ClaimInput {
                subject: ClaimEndpoint::Entity {
                    entity_id: entity(0xC0),
                },
                predicate: "code:interprets".into(),
                object: ClaimEndpoint::Entity {
                    entity_id: entity(0xC1),
                },
                state: "affirmed".into(),
                confidence: 0.8,
                valid_time_start: None,
                valid_time_end: None,
                derivation_kind: "extracted".into(),
                derivation_depth: 0,
                derivation_metadata: serde_json::json!({"kind":"entity"}),
                evidence_slice_ids: vec![first_id, second_id],
            },
            ClaimInput {
                subject: ClaimEndpoint::Entity {
                    entity_id: entity(0xC0),
                },
                predicate: "code:interprets".into(),
                object: ClaimEndpoint::Referent {
                    referent_id: hex::encode(twin_storage_postgres::referent_id(
                        SpaceId::from_uuid(uuid(0xA0)),
                        &profile(),
                        second_id,
                        "component-y",
                    )),
                },
                state: "affirmed".into(),
                confidence: 0.7,
                valid_time_start: None,
                valid_time_end: None,
                derivation_kind: "extracted".into(),
                derivation_depth: 0,
                derivation_metadata: serde_json::json!({"kind":"referent"}),
                evidence_slice_ids: vec![first_id, second_id],
            },
        ],
    };
    store
        .claim_projection_store()
        .project_claim_batch(&claim_batch)
        .await
        .unwrap();

    let projection = store.lens_projection_store();
    let historical = run(manifest.clone(), supporting);
    projection
        .create_or_replay_lens_run(&historical)
        .await
        .unwrap();

    let mut as_of = request(
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence { ledger: supporting },
        },
        scope(0xB2),
        true,
        1,
    );
    let historical_partial = store.working_memory(&as_of).await.unwrap();
    assert_eq!(historical_partial.completeness, "incomplete");
    assert_eq!(historical_partial.claims.len(), 1);
    assert_eq!(historical_partial.claims[0].evidence.len(), 2);
    assert_eq!(historical_partial.truncation_reasons, vec!["max_claims"]);
    assert!(!historical_partial.lens_completeness[0].complete);
    assert!(historical_partial.lens_completeness[0].is_stale);

    projection
        .record_lens_run_coverage(&historical, &coverage(&db.pool, supporting).await)
        .await
        .unwrap();
    projection.finalize_lens_run(&historical).await.unwrap();
    let historical_view = store.working_memory(&as_of).await.unwrap();
    assert_eq!(historical_view.completeness, "complete");
    assert_eq!(historical_view.claims.len(), 1);
    assert_eq!(
        historical_view.claims[0].profile_namespace,
        profile().as_str()
    );
    assert_eq!(historical_view.claims[0].lens.pack_id, manifest.pack_id);
    assert_eq!(
        historical_view.claims[0].lens.pack_version,
        manifest.pack_version.to_string()
    );
    assert_eq!(
        historical_view.claims[0].projected_ledger_seq, supporting,
        "Claim output exposes its earliest row-level projection boundary"
    );
    assert!(
        historical_view.claims[0]
            .evidence
            .iter()
            .all(|slice| slice.projected_ledger_seq == supporting),
        "every Evidence Slice exposes its earliest row-level projection boundary"
    );
    assert_eq!(
        historical_view.claims[0].evidence.len(),
        2,
        "one Claim groups every slice"
    );
    assert!(
        historical_view.truncated,
        "Claim IDs, not evidence links, consume the limit"
    );
    assert_eq!(historical_view.truncation_reasons, vec!["max_claims"]);

    let marker_spoof_batch = ClaimProjectionBatch {
        manifest: manifest.clone(),
        space: SpaceId::from_uuid(uuid(0xA0)),
        profile: profile(),
        entity: entity(0xC0),
        lens: LensSelection {
            pack_id: manifest.pack_id.clone(),
            pack_version: manifest.pack_version.to_string(),
            lens_id: "code:working-memory".into(),
            lens_version: "code:v1".into(),
        },
        execution_kind: LensExecutionKind::Deterministic,
        generator_version: "wm-generator-v1".into(),
        projected_ledger_seq: supporting,
        slices: vec![second.clone()],
        referents: vec![],
        claims: vec![ClaimInput {
            subject: ClaimEndpoint::Entity {
                entity_id: entity(0xC0),
            },
            predicate: "code:interprets".into(),
            object: ClaimEndpoint::Literal {
                value: serde_json::json!("reserved-marker-spoof"),
            },
            state: "affirmed".into(),
            confidence: 0.6,
            valid_time_start: None,
            valid_time_end: None,
            derivation_kind: "extracted".into(),
            derivation_depth: 0,
            derivation_metadata: serde_json::json!({"typed_fact_compatibility": true}),
            evidence_slice_ids: vec![second_id],
        }],
    };
    let marker_spoof_receipt = store
        .claim_projection_store()
        .project_claim_batch(&marker_spoof_batch)
        .await
        .expect("project generic Claim carrying the reserved marker");
    for consistency in [
        QueryConsistency::Fast,
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence { ledger: supporting },
        },
    ] {
        let mut marker_spoof_request = request(consistency, scope(0xB2), true, 1);
        marker_spoof_request.selector.endpoint = Some(ClaimEndpoint::Literal {
            value: serde_json::json!("reserved-marker-spoof"),
        });
        assert!(
            store
                .working_memory(&marker_spoof_request)
                .await
                .expect("read marker-spoofed generic Claim")
                .claims
                .is_empty(),
            "a generic Lens cannot opt into reserved typed-fact semantics"
        );
    }
    sqlx::query("DELETE FROM claims WHERE claim_id=$1")
        .bind(marker_spoof_receipt.claim_ids[0].as_slice())
        .execute(&db.pool)
        .await
        .expect("remove marker-spoof regression fixture");

    let source_revision_view = store
        .working_memory(&request(
            QueryConsistency::AsOf {
                boundary: QueryBoundary::SourceRevision {
                    source_identity: "openspec://coding-external-reference".into(),
                    source_revision: "working-memory-other".into(),
                },
            },
            scope(0xB2),
            true,
            1,
        ))
        .await
        .expect("resolve Working Memory source revision boundary");
    assert_eq!(
        source_revision_view, historical_view,
        "every public AsOf boundary resolves the same ledger view"
    );

    // A corrupted early candidate must not consume the Claim limit before
    // exact evidence revalidation admits a later valid candidate.
    let ordered_claim_ids: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT claim_id FROM claims WHERE lens_id='code:working-memory' ORDER BY claim_id",
    )
    .fetch_all(&db.pool)
    .await
    .expect("ordered Working Memory Claims");
    assert!(ordered_claim_ids.len() >= 3);
    let first_derivation_metadata: serde_json::Value =
        sqlx::query_scalar("SELECT derivation_metadata FROM claims WHERE claim_id=$1")
            .bind(&ordered_claim_ids[0])
            .fetch_one(&db.pool)
            .await
            .expect("read early Claim identity metadata");
    sqlx::query("UPDATE claims SET derivation_metadata=$1 WHERE claim_id=$2")
        .bind(serde_json::json!({"tampered": true}))
        .bind(&ordered_claim_ids[0])
        .execute(&db.pool)
        .await
        .expect("inject invalid early Claim");
    let mut candidate_limited = as_of.clone();
    candidate_limited.budget.max_candidates = 1;
    let candidate_limited_view = store
        .working_memory(&candidate_limited)
        .await
        .expect("apply Working Memory candidate budget");
    assert!(candidate_limited_view.claims.is_empty());
    assert!(candidate_limited_view.truncated);
    assert_eq!(
        candidate_limited_view.truncation_reasons,
        vec!["max_candidates"],
        "an invalid early row consumes only the visible candidate budget"
    );
    let mut within_candidate_budget = as_of.clone();
    within_candidate_budget.budget.max_candidates = ordered_claim_ids.len() as u32;
    let after_invalid_early = store
        .working_memory(&within_candidate_budget)
        .await
        .expect("skip invalid early Claim");
    assert_eq!(after_invalid_early.claims.len(), 1);
    assert_eq!(
        after_invalid_early.claims[0].claim_id,
        hex::encode(&ordered_claim_ids[1]),
        "a later valid Claim fills the bounded view"
    );
    assert_eq!(after_invalid_early.truncation_reasons, vec!["max_claims"]);
    sqlx::query("UPDATE claims SET derivation_metadata=$1 WHERE claim_id=$2")
        .bind(first_derivation_metadata)
        .bind(&ordered_claim_ids[0])
        .execute(&db.pool)
        .await
        .expect("restore early Claim identity metadata");

    let mut tiny_explanation = as_of.clone();
    tiny_explanation.budget.max_explanation_bytes = 1;
    let explanation_limited = store
        .working_memory(&tiny_explanation)
        .await
        .expect("apply Working Memory explanation budget");
    assert!(explanation_limited.claims.is_empty());
    assert!(explanation_limited.truncated);
    assert_eq!(
        explanation_limited.truncation_reasons,
        vec!["max_claims", "max_explanation_bytes"],
        "budget reasons have deterministic application order"
    );
    assert_eq!(
        store
            .working_memory(&tiny_explanation)
            .await
            .expect("repeat explanation-bounded view"),
        explanation_limited
    );

    let mut later_replay = claim_batch.clone();
    later_replay.projected_ledger_seq = final_boundary;
    store
        .claim_projection_store()
        .project_claim_batch(&later_replay)
        .await
        .expect("replay the same interpretation at a later projection boundary");
    assert_eq!(
        store.working_memory(&as_of).await.unwrap(),
        historical_view,
        "a later identical replay must preserve the earlier AsOf Working Memory view"
    );

    let stale = store
        .working_memory(&request(
            QueryConsistency::AsOf {
                boundary: QueryBoundary::LedgerSequence {
                    ledger: final_boundary,
                },
            },
            scope(0xB2),
            true,
            1,
        ))
        .await
        .unwrap();
    assert_eq!(stale.completeness, "incomplete");
    assert!(
        stale.claims.is_empty(),
        "AsOf excludes replaced source evidence"
    );
    assert!(!stale.lens_completeness[0].complete);
    assert!(stale.lens_completeness[0].is_stale);

    let current = run(manifest.clone(), final_boundary);
    projection
        .create_or_replay_lens_run(&current)
        .await
        .unwrap();
    let partial = store
        .working_memory(&request(QueryConsistency::Fast, scope(0xB2), true, 1))
        .await
        .unwrap();
    assert_eq!(partial.completeness, "incomplete");
    assert!(
        partial.claims.is_empty(),
        "Fast excludes replaced source evidence"
    );

    as_of.selector.endpoint = Some(ClaimEndpoint::Entity {
        entity_id: entity(0xC1),
    });
    let selected = store.working_memory(&as_of).await.unwrap();
    assert_eq!(
        selected.claims.len(),
        1,
        "endpoint selector runs before the Claim limit"
    );
    assert_eq!(
        selected.claims[0].object,
        ClaimEndpoint::Entity {
            entity_id: entity(0xC1),
        },
        "valid Entity endpoints decode from the Claim projection"
    );
    as_of.filters.type_constraints = vec![FacetConstraint {
        facet: "code:lifecycle".into(),
        allowed_values: vec![serde_json::json!("code:requested")],
    }];
    assert!(
        store
            .working_memory(&as_of)
            .await
            .unwrap()
            .claims
            .is_empty(),
        "typed endpoint eligibility is revalidated"
    );
    assert!(
        store
            .working_memory(&request(
                QueryConsistency::AsOf {
                    boundary: QueryBoundary::LedgerSequence { ledger: supporting }
                },
                scope(0xB4),
                false,
                3
            ))
            .await
            .unwrap()
            .claims
            .is_empty(),
        "wrong owner scope is excluded"
    );
    let mut wrong_profile = request(
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence { ledger: supporting },
        },
        scope(0xB2),
        true,
        3,
    );
    wrong_profile.filters.target_profiles =
        vec![ProfileNamespace::new("fiction.reference").unwrap()];
    assert!(
        store
            .working_memory(&wrong_profile)
            .await
            .unwrap()
            .claims
            .is_empty(),
        "wrong profile is excluded"
    );

    let before: (i64, i64, i64, i64, i64) = sqlx::query_as("SELECT (SELECT COUNT(*) FROM events),(SELECT COUNT(*) FROM assertion_lifecycle_history),(SELECT COUNT(*) FROM relation_lifecycle_history),(SELECT COUNT(*) FROM claims),(SELECT COUNT(*) FROM lens_projection_runs)").fetch_one(&db.pool).await.unwrap();
    let once = store
        .working_memory(&request(
            QueryConsistency::AsOf {
                boundary: QueryBoundary::LedgerSequence { ledger: supporting },
            },
            scope(0xB2),
            true,
            3,
        ))
        .await
        .unwrap();
    let twice = store
        .working_memory(&request(
            QueryConsistency::AsOf {
                boundary: QueryBoundary::LedgerSequence { ledger: supporting },
            },
            scope(0xB2),
            true,
            3,
        ))
        .await
        .unwrap();
    assert_eq!(once, twice);
    assert_eq!(before, sqlx::query_as("SELECT (SELECT COUNT(*) FROM events),(SELECT COUNT(*) FROM assertion_lifecycle_history),(SELECT COUNT(*) FROM relation_lifecycle_history),(SELECT COUNT(*) FROM claims),(SELECT COUNT(*) FROM lens_projection_runs)").fetch_one(&db.pool).await.unwrap());

    projection
        .record_lens_run_coverage(&current, &coverage(&db.pool, final_boundary).await)
        .await
        .unwrap();
    projection.finalize_lens_run(&current).await.unwrap();
    let complete = store
        .working_memory(&request(QueryConsistency::Fast, scope(0xB2), true, 3))
        .await
        .unwrap();
    assert_eq!(complete.completeness, "complete");
    assert!(
        complete.claims.is_empty(),
        "a covered zero-output current view is honestly complete"
    );

    // Isolate Referent endpoint time validation from Claim evidence time: the
    // lifecycle evidence stays current while only the Referent's `code:other`
    // backing source is replaced.
    let lifecycle_text = "current referent claim evidence";
    let lifecycle_seq = store
        .append_pack_event(
            &referent_facet_event(
                &flow[9],
                0x73,
                "referent-lifecycle-current",
                "code:lifecycle",
                lifecycle_text,
            ),
            &manifest,
        )
        .await
        .expect("append current Referent Claim evidence")
        .ledger_sequence;
    let referent_text = "referent backing evidence";
    let referent_supporting = store
        .append_pack_event(
            &referent_facet_event(
                &flow[9],
                0x74,
                "referent-backing-v1",
                "code:other",
                referent_text,
            ),
            &manifest,
        )
        .await
        .expect("append Referent backing evidence")
        .ledger_sequence;
    let lifecycle_slice = EvidenceSliceInput {
        source_set_seq: lifecycle_seq,
        source_facet: "code:lifecycle".into(),
        segmentation_version: "segments:referent-v1".into(),
        segment_metadata: serde_json::json!({"ordinal":0}),
        byte_start: 0,
        byte_end: lifecycle_text.len() as u32,
    };
    let referent_slice = EvidenceSliceInput {
        source_set_seq: referent_supporting,
        source_facet: "code:other".into(),
        segmentation_version: "segments:referent-v1".into(),
        segment_metadata: serde_json::json!({"ordinal":1}),
        byte_start: 0,
        byte_end: referent_text.len() as u32,
    };
    let lifecycle_slice_id = evidence_slice_id(
        SpaceId::from_uuid(uuid(0xA0)),
        &profile(),
        entity(0xC0),
        &lifecycle_slice,
    );
    let referent_slice_id = evidence_slice_id(
        SpaceId::from_uuid(uuid(0xA0)),
        &profile(),
        entity(0xC0),
        &referent_slice,
    );
    let referent_id = twin_storage_postgres::referent_id(
        SpaceId::from_uuid(uuid(0xA0)),
        &profile(),
        referent_slice_id,
        "replacement-sensitive-referent",
    );
    let referent_endpoint = ClaimEndpoint::Referent {
        referent_id: hex::encode(referent_id),
    };
    let referent_receipt = store
        .claim_projection_store()
        .project_claim_batch(&ClaimProjectionBatch {
            manifest: manifest.clone(),
            space: SpaceId::from_uuid(uuid(0xA0)),
            profile: profile(),
            entity: entity(0xC0),
            lens: LensSelection {
                pack_id: manifest.pack_id.clone(),
                pack_version: manifest.pack_version.to_string(),
                lens_id: "code:working-memory".into(),
                lens_version: "code:v1".into(),
            },
            execution_kind: LensExecutionKind::Deterministic,
            generator_version: "wm-generator-v1".into(),
            projected_ledger_seq: referent_supporting,
            slices: vec![lifecycle_slice, referent_slice],
            referents: vec![ReferentInput {
                slice_id: referent_slice_id,
                normalized_mention: "replacement-sensitive-referent".into(),
                candidate_entity_id: None,
            }],
            claims: vec![ClaimInput {
                subject: ClaimEndpoint::Entity {
                    entity_id: entity(0xC0),
                },
                predicate: "code:interprets".into(),
                object: referent_endpoint.clone(),
                state: "affirmed".into(),
                confidence: 0.6,
                valid_time_start: None,
                valid_time_end: None,
                derivation_kind: "extracted".into(),
                derivation_depth: 0,
                derivation_metadata: serde_json::json!({"kind":"referent-replacement"}),
                evidence_slice_ids: vec![lifecycle_slice_id],
            }],
        })
        .await
        .expect("project independently supported Referent Claim");
    let referent_supporting_run = run(manifest.clone(), referent_supporting);
    projection
        .create_or_replay_lens_run(&referent_supporting_run)
        .await
        .expect("create Referent supporting run");
    projection
        .record_lens_run_coverage(
            &referent_supporting_run,
            &coverage(&db.pool, referent_supporting).await,
        )
        .await
        .expect("cover Referent supporting run");
    projection
        .finalize_lens_run(&referent_supporting_run)
        .await
        .expect("finalize Referent supporting run");
    let mut referent_as_of_request = request(
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence {
                ledger: referent_supporting,
            },
        },
        scope(0xB2),
        true,
        8,
    );
    referent_as_of_request.selector.endpoint = Some(referent_endpoint.clone());
    let referent_as_of = store
        .working_memory(&referent_as_of_request)
        .await
        .expect("query Referent before replacement");
    assert_eq!(referent_as_of.claims.len(), 1);
    assert_eq!(
        referent_as_of.claims[0].claim_id,
        hex::encode(referent_receipt.claim_ids[0])
    );

    sqlx::query("UPDATE evidence_slices SET segment_metadata=$1 WHERE slice_id=$2")
        .bind(serde_json::json!({"ordinal": 999}))
        .bind(lifecycle_slice_id.as_slice())
        .execute(&db.pool)
        .await
        .expect("tamper generic Evidence Slice identity fields");
    assert!(
        store
            .working_memory(&referent_as_of_request)
            .await
            .expect("revalidate a tampered generic Evidence Slice")
            .claims
            .is_empty(),
        "Working Memory must recompute generic Evidence Slice identity"
    );
    sqlx::query("UPDATE evidence_slices SET segment_metadata=$1 WHERE slice_id=$2")
        .bind(serde_json::json!({"ordinal": 0}))
        .bind(lifecycle_slice_id.as_slice())
        .execute(&db.pool)
        .await
        .expect("restore generic Evidence Slice identity fields");

    sqlx::query("UPDATE referents SET normalized_mention=$1 WHERE referent_id=$2")
        .bind("tampered-referent-mention")
        .bind(referent_id.as_slice())
        .execute(&db.pool)
        .await
        .expect("tamper Referent identity fields");
    assert!(
        store
            .working_memory(&referent_as_of_request)
            .await
            .expect("revalidate a tampered Referent")
            .claims
            .is_empty(),
        "Working Memory must recompute Referent identity"
    );
    sqlx::query("UPDATE referents SET normalized_mention=$1 WHERE referent_id=$2")
        .bind("replacement-sensitive-referent")
        .bind(referent_id.as_slice())
        .execute(&db.pool)
        .await
        .expect("restore Referent identity fields");

    let referent_replacement = store
        .append_pack_event(
            &referent_facet_event(
                &flow[9],
                0x75,
                "referent-backing-v2",
                "code:other",
                "replacement referent backing evidence",
            ),
            &manifest,
        )
        .await
        .expect("replace Referent backing evidence")
        .ledger_sequence;
    let referent_current_run = run(manifest.clone(), referent_replacement);
    projection
        .create_or_replay_lens_run(&referent_current_run)
        .await
        .expect("create Referent replacement run");
    projection
        .record_lens_run_coverage(
            &referent_current_run,
            &coverage(&db.pool, referent_replacement).await,
        )
        .await
        .expect("cover Referent replacement run");
    projection
        .finalize_lens_run(&referent_current_run)
        .await
        .expect("finalize Referent replacement run");
    let current_lifecycle_seq: i64 = sqlx::query_scalar(
        "SELECT set_seq FROM current_state_facets WHERE space_id=$1 AND profile_namespace=$2 \
         AND entity_id=$3 AND facet='code:lifecycle'",
    )
    .bind(uuid(0xA0))
    .bind(profile().as_str())
    .bind(entity(0xC0).as_uuid())
    .fetch_one(&db.pool)
    .await
    .expect("read current lifecycle evidence");
    assert_eq!(current_lifecycle_seq, lifecycle_seq);
    let mut referent_fast_request = request(QueryConsistency::Fast, scope(0xB2), true, 8);
    referent_fast_request.selector.endpoint = Some(referent_endpoint.clone());
    let referent_fast = store
        .working_memory(&referent_fast_request)
        .await
        .expect("query Referent after replacement");
    assert_eq!(referent_fast.completeness, "complete");
    assert!(
        referent_fast.claims.is_empty(),
        "Fast excludes a Claim whose Referent backing slice was replaced"
    );

    // A different Pack may declare the same Lens/version/generator/contracts,
    // but its complete zero-source run cannot admit Claims projected from the
    // original Pack.
    let mut alien_manifest = manifest.clone();
    alien_manifest.pack_id = "aaa.cross-pack".into();
    let alien_run = run(alien_manifest.clone(), referent_supporting);
    projection
        .create_or_replay_lens_run(&alien_run)
        .await
        .expect("create colliding cross-Pack Lens run");
    let alien_receipt = projection
        .finalize_lens_run(&alien_run)
        .await
        .expect("complete zero-source cross-Pack Lens run");
    assert!(alien_receipt.complete);
    assert_eq!(alien_receipt.eligible_source_count, 0);
    let mut cross_pack_request = request(
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence {
                ledger: referent_supporting,
            },
        },
        scope(0xB2),
        true,
        8,
    );
    cross_pack_request.lenses[0].pack_id = alien_manifest.pack_id.clone();
    cross_pack_request.lenses[0].pack_version = alien_manifest.pack_version.to_string();
    cross_pack_request.selector.endpoint = Some(referent_endpoint);
    let cross_pack_view = store
        .working_memory(&cross_pack_request)
        .await
        .expect("select deterministic cross-Pack collision run");
    assert_eq!(
        cross_pack_view.lens_completeness[0].lens.pack_id,
        alien_manifest.pack_id
    );
    assert!(cross_pack_view.lens_completeness[0].complete);
    assert!(
        cross_pack_view.claims.is_empty(),
        "a complete Lens run cannot admit a Claim whose exact source Pack differs"
    );

    let mut both_packs_request = cross_pack_request;
    both_packs_request.lenses.insert(
        0,
        LensSelection {
            pack_id: "coding.external.reference".into(),
            pack_version: "0.1.0".into(),
            lens_id: "code:working-memory".into(),
            lens_version: "code:v1".into(),
        },
    );
    let both_packs_view = store
        .working_memory(&both_packs_request)
        .await
        .expect("keep colliding Pack runs isolated in one Working Memory view");
    assert_eq!(both_packs_view.claims.len(), 1);
    assert_eq!(
        both_packs_view.claims[0].lens.pack_id, "coding.external.reference",
        "post-query validation and response provenance must use the Claim's exact Pack run"
    );

    // A behavior-affecting declaration change under the same names and Pack
    // version receives a new fingerprint and cannot borrow the prior run.
    let mut mutated_manifest = manifest;
    mutated_manifest.lenses[0].max_claims_per_batch = 15;
    let mutated_slice = EvidenceSliceInput {
        source_set_seq: lifecycle_seq,
        source_facet: "code:lifecycle".into(),
        segmentation_version: "segments:mutated-contract-v1".into(),
        segment_metadata: serde_json::json!({"ordinal": 0}),
        byte_start: 0,
        byte_end: lifecycle_text.len() as u32,
    };
    let mutated_slice_id = evidence_slice_id(
        SpaceId::from_uuid(uuid(0xA0)),
        &profile(),
        entity(0xC0),
        &mutated_slice,
    );
    store
        .claim_projection_store()
        .project_claim_batch(&ClaimProjectionBatch {
            manifest: mutated_manifest.clone(),
            space: SpaceId::from_uuid(uuid(0xA0)),
            profile: profile(),
            entity: entity(0xC0),
            lens: LensSelection {
                pack_id: mutated_manifest.pack_id.clone(),
                pack_version: mutated_manifest.pack_version.to_string(),
                lens_id: "code:working-memory".into(),
                lens_version: "code:v1".into(),
            },
            execution_kind: LensExecutionKind::Deterministic,
            generator_version: "wm-generator-v1".into(),
            projected_ledger_seq: referent_supporting,
            slices: vec![mutated_slice],
            referents: vec![],
            claims: vec![ClaimInput {
                subject: ClaimEndpoint::Entity {
                    entity_id: entity(0xC0),
                },
                predicate: "code:interprets".into(),
                object: ClaimEndpoint::Literal {
                    value: serde_json::json!("mutated-contract-only"),
                },
                state: "affirmed".into(),
                confidence: 0.5,
                valid_time_start: None,
                valid_time_end: None,
                derivation_kind: "extracted".into(),
                derivation_depth: 0,
                derivation_metadata: serde_json::json!({"kind": "mutated-contract"}),
                evidence_slice_ids: vec![mutated_slice_id],
            }],
        })
        .await
        .expect("project Claim under a distinct declaration fingerprint");
    let original_contract_view = store
        .working_memory(&request(
            QueryConsistency::AsOf {
                boundary: QueryBoundary::LedgerSequence {
                    ledger: referent_supporting,
                },
            },
            scope(0xB2),
            true,
            8,
        ))
        .await
        .expect("query the original exact Lens declaration run");
    assert_eq!(original_contract_view.claims.len(), 1);
    assert_eq!(
        original_contract_view.claims[0].claim_id,
        hex::encode(referent_receipt.claim_ids[0])
    );
    assert_eq!(
        original_contract_view.claims[0].lens_contract_digest,
        original_contract_view.lens_completeness[0]
            .lens_contract_digest
            .clone()
            .expect("selected run declaration digest")
    );
}
