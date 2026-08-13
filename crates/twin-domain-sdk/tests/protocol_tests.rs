//! Protocol v1 tests: four checked-in JSON fixtures, manifest compatibility,
//! event submission validation, query envelope validation, migration chains,
//! and Cargo.toml dependency audit.

use twin_core::*;
use twin_domain_sdk::*;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn sid(seed: u8) -> SpaceId {
    SpaceId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

// ---------------------------------------------------------------------------
// Manifest builders
// ---------------------------------------------------------------------------

fn manifest_intent() -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "intent.approved".into(),
        pack_version: "0.1.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec!["intent.approved".into()],
        namespace_prefixes: vec!["intent:".into()],
        entity_types: vec!["intent:request".into(), "intent:requirement".into()],
        event_types: vec!["intent:proposed".into(), "intent:approved".into()],
        relation_types: vec!["intent:implements".into()],
        state_facets: vec!["intent:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![],
        authority_policy: "intent.approved/authority-v1".into(),
        query_policy: "intent.approved/query-default".into(),
        migrations: vec![],
    }
}

fn manifest_structure() -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "structure.external".into(),
        pack_version: "0.1.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec!["structure.external".into()],
        namespace_prefixes: vec!["struct:".into()],
        entity_types: vec!["struct:component".into(), "struct:service".into()],
        event_types: vec!["struct:observed".into()],
        relation_types: vec!["struct:depends_on".into()],
        state_facets: vec!["struct:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![],
        authority_policy: "structure.external/authority-v1".into(),
        query_policy: "structure.external/query-default".into(),
        migrations: vec![],
    }
}

fn manifest_revision() -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "observation.revision".into(),
        pack_version: "0.1.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec!["observation.revision".into()],
        namespace_prefixes: vec!["rev:".into()],
        entity_types: vec!["rev:commit".into(), "rev:change".into()],
        event_types: vec!["rev:observed".into()],
        relation_types: vec!["rev:modifies".into()],
        state_facets: vec!["rev:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![],
        authority_policy: "observation.revision/authority-v1".into(),
        query_policy: "observation.revision/query-default".into(),
        migrations: vec![],
    }
}

fn manifest_verification() -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "verification.deterministic".into(),
        pack_version: "0.1.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec!["verification.deterministic".into()],
        namespace_prefixes: vec!["verify:".into()],
        entity_types: vec!["verify:test".into(), "verify:fixture".into()],
        event_types: vec!["verify:executed".into(), "verify:verified".into()],
        relation_types: vec!["verify:covers".into()],
        state_facets: vec!["verify:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![],
        authority_policy: "verification.deterministic/authority-v1".into(),
        query_policy: "verification.deterministic/query-default".into(),
        migrations: vec![],
    }
}

fn manifest_with_chain() -> PackManifest {
    PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "chain.test".into(),
        pack_version: "0.3.0".parse().expect("valid"),
        kernel_range: ">=0.1.0".parse().expect("valid"),
        profiles: vec!["chain.test".into()],
        namespace_prefixes: vec!["chain:".into()],
        entity_types: vec!["chain:item".into()],
        event_types: vec!["chain:created".into()],
        relation_types: vec!["chain:links".into()],
        state_facets: vec!["chain:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![],
        authority_policy: "chain.test/auth".into(),
        query_policy: "chain.test/query".into(),
        migrations: vec![
            MigrationDeclaration {
                from_version: "0.1.0".parse().expect("valid"),
                to_version: "0.2.0".parse().expect("valid"),
                description: "initial".into(),
                assertions_remain_valid: true,
                indexes_require_rebuild: false,
            },
            MigrationDeclaration {
                from_version: "0.2.0".parse().expect("valid"),
                to_version: "0.3.0".parse().expect("valid"),
                description: "add profiles".into(),
                assertions_remain_valid: true,
                indexes_require_rebuild: false,
            },
        ],
    }
}

#[test]
fn typed_fact_vocabulary_and_rules_are_strictly_namespaced() {
    let mut manifest = manifest_intent();
    manifest.fact_predicates = vec!["intent:role".into(), "intent:held_by".into()];
    manifest.fact_inference_policy = Some(FactInferencePolicy {
        policy_version: "intent:rules-v1".into(),
        max_derivation_depth: 2,
        max_derived_facts: 4,
        rules: vec![FactInferenceRule::Inverse {
            rule_id: "intent:inverse-role".into(),
            predicate: "intent:role".into(),
            inverse_predicate: "intent:held_by".into(),
        }],
    });
    assert!(check_manifest_compatibility(&manifest).compatible);
    manifest
        .fact_inference_policy
        .as_mut()
        .expect("policy")
        .rules = vec![FactInferenceRule::Inverse {
        rule_id: "bad".into(),
        predicate: "intent:role".into(),
        inverse_predicate: "intent:missing".into(),
    }];
    assert!(!check_manifest_compatibility(&manifest).compatible);
}

#[test]
fn typed_fact_policy_bounds_and_roles_are_rejected_deterministically() {
    let mut manifest = manifest_intent();
    manifest.fact_predicates = vec!["intent:role".into()];
    manifest.fact_roles = vec!["intent:subject".into(), "intent:subject".into()];
    manifest.fact_inference_policy = Some(FactInferencePolicy {
        policy_version: "not-namespaced".into(),
        max_derivation_depth: FACT_POLICY_HARD_MAX_DERIVATION_DEPTH + 1,
        max_derived_facts: FACT_POLICY_HARD_MAX_DERIVED_FACTS + 1,
        rules: vec![],
    });
    let report = check_manifest_compatibility(&manifest);
    assert!(!report.compatible);
    assert!(report.reasons.iter().any(|reason| matches!(
        reason,
        CompatibilityReason::DuplicateVocabulary { vocabulary_kind, entry }
            if vocabulary_kind == "fact_roles" && entry == "intent:subject"
    )));
    assert!(report.reasons.iter().any(|reason| matches!(
        reason,
        CompatibilityReason::InvalidFactInferencePolicy { .. }
    )));
}

#[test]
fn lens_output_bounds_have_kernel_wide_caps() {
    let mut manifest = manifest_intent();
    manifest.lenses = vec![LensDeclaration {
        lens_id: "intent:lens".into(),
        lens_version: "intent:lens-v1".into(),
        input_contract_version: "intent:lens-input-v1".into(),
        output_contract_version: "intent:lens-output-v1".into(),
        execution_kind: LensExecutionKind::Deterministic,
        source_facets: vec!["intent:status".into()],
        output_predicates: vec!["intent:interprets".into()],
        max_claims_per_slice: LENS_HARD_MAX_CLAIMS_PER_SLICE,
        max_claims_per_batch: LENS_HARD_MAX_CLAIMS_PER_BATCH,
    }];
    assert!(check_manifest_compatibility(&manifest).compatible);

    manifest.lenses[0].max_claims_per_batch = LENS_HARD_MAX_CLAIMS_PER_BATCH + 1;
    assert!(matches!(
        check_manifest_compatibility(&manifest).reasons.as_slice(),
        [CompatibilityReason::InvalidLensDeclaration { .. }]
    ));
}

fn assert_not_compatible(m: &PackManifest) {
    let r = check_manifest_compatibility(m);
    assert!(!r.compatible, "should be incompatible: {:?}", r.reasons);
}

// ---------------------------------------------------------------------------
// JSON fixture tests (include_str! — Rust-only builders do not satisfy this)
// ---------------------------------------------------------------------------

#[test]
fn openspec_approved_intent_fixture() {
    let json = include_str!("fixtures/openspec-approved-intent.json");
    let sub: PackEventSubmission = serde_json::from_str(json).expect("deserialize fixture");
    validate_event_submission(&sub, &manifest_intent()).expect("valid");
    let rt = serde_json::to_string(&sub).expect("serialize");
    let wire: serde_json::Value = serde_json::from_str(&rt).expect("wire JSON");
    assert!(wire["envelope"]["occurred_at"].is_string());
    let back: PackEventSubmission = serde_json::from_str(&rt).expect("re-deserialize");
    assert_eq!(sub, back);
    assert_eq!(sub.envelope.profile.as_str(), "intent.approved");
    assert_eq!(
        sub.envelope.source.as_str(),
        "openspec://define-knowledge-twin-foundation/approved-intent"
    );
    assert_eq!(sub.envelope.producer_id.as_str(), "intent-adapter");
    assert_eq!(sub.envelope.provenance.actor(), "openspec-fixture");
    assert_eq!(sub.envelope.provenance.method(), "approved-contract");
    match &sub.envelope.event {
        KernelEvent::EntityStateFacetSet { facet, value, .. } => {
            assert_eq!(facet.as_str(), "intent:status");
            assert_eq!(value, &serde_json::json!("requested"));
        }
        other => panic!("expected EntityStateFacetSet, got {other:?}"),
    }
}

#[test]
fn gdc_external_structure_fixture() {
    let json = include_str!("fixtures/gdc-external-structure.json");
    let sub: PackEventSubmission = serde_json::from_str(json).expect("deserialize fixture");
    validate_event_submission(&sub, &manifest_structure()).expect("valid");
    let rt = serde_json::to_string(&sub).expect("serialize");
    assert_eq!(
        sub,
        serde_json::from_str::<PackEventSubmission>(&rt).unwrap()
    );
    assert_eq!(sub.envelope.profile.as_str(), "structure.external");
    assert_eq!(
        sub.envelope.source.as_str(),
        "gdc://fixture/external-structure"
    );
    assert_eq!(sub.envelope.provenance.actor(), "gdc-fixture-adapter");
    match &sub.envelope.event {
        KernelEvent::EntityRegistered { label, .. } => {
            assert_eq!(label.as_str(), "AuthService");
        }
        other => panic!("expected EntityRegistered, got {other:?}"),
    }
}

#[test]
fn git_revision_observation_fixture() {
    let json = include_str!("fixtures/git-revision-observation.json");
    let sub: PackEventSubmission = serde_json::from_str(json).expect("deserialize fixture");
    validate_event_submission(&sub, &manifest_revision()).expect("valid");
    let rt = serde_json::to_string(&sub).expect("serialize");
    assert_eq!(
        sub,
        serde_json::from_str::<PackEventSubmission>(&rt).unwrap()
    );
    assert_eq!(sub.envelope.profile.as_str(), "observation.revision");
    assert_eq!(sub.envelope.source.as_str(), "git://fixture/repository");
    assert_eq!(sub.envelope.provenance.method(), "observed-revision");
    match &sub.envelope.event {
        KernelEvent::EntityStateFacetSet { facet, value, .. } => {
            assert_eq!(facet.as_str(), "rev:status");
            assert_eq!(value, &serde_json::json!("observed"));
        }
        other => panic!("expected EntityStateFacetSet, got {other:?}"),
    }
}

#[test]
fn test_deterministic_verification_fixture() {
    let json = include_str!("fixtures/test-deterministic-verification.json");
    let sub: PackEventSubmission = serde_json::from_str(json).expect("deserialize fixture");
    validate_event_submission(&sub, &manifest_verification()).expect("valid");
    let rt = serde_json::to_string(&sub).expect("serialize");
    assert_eq!(
        sub,
        serde_json::from_str::<PackEventSubmission>(&rt).unwrap()
    );
    assert_eq!(sub.envelope.profile.as_str(), "verification.deterministic");
    assert_eq!(
        sub.envelope.source.as_str(),
        "test-report://fixture/unit-suite"
    );
    assert_eq!(
        sub.envelope.provenance.method(),
        "deterministic-verification"
    );
    match &sub.envelope.event {
        KernelEvent::AssertionProposed {
            predicate, object, ..
        } => {
            assert_eq!(predicate.as_str(), "verify:verified");
            assert_eq!(object["result"], "pass");
            assert_eq!(object["test"], "unit-suite");
        }
        other => panic!("expected AssertionProposed, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Manifest compatibility tests
// ---------------------------------------------------------------------------

#[test]
fn all_four_manifests_are_compatible() {
    for m in [
        manifest_intent(),
        manifest_structure(),
        manifest_revision(),
        manifest_verification(),
    ] {
        let r = check_manifest_compatibility(&m);
        assert!(r.compatible, "{}: {:?}", m.pack_id, r.reasons);
    }
}

#[test]
fn valid_migration_chain_accepted() {
    let r = check_manifest_compatibility(&manifest_with_chain());
    assert!(r.compatible, "{:?}", r.reasons);
}

#[test]
fn incompatible_protocol_version_rejected() {
    let mut m = manifest_intent();
    m.protocol_version = 99;
    assert_not_compatible(&m);
}

#[test]
fn incompatible_kernel_version_rejected() {
    let mut m = manifest_intent();
    m.kernel_range = ">=99.0.0".parse().expect("valid");
    assert_not_compatible(&m);
}

#[test]
fn non_namespaced_vocabulary_rejected() {
    let mut m = manifest_intent();
    m.entity_types.push("bare_type".into());
    assert_not_compatible(&m);
}

#[test]
fn duplicate_vocabulary_rejected() {
    let mut m = manifest_intent();
    m.entity_types.push("intent:request".into());
    assert_not_compatible(&m);
}

#[test]
fn blank_pack_id_rejected() {
    let mut m = manifest_intent();
    m.pack_id = "  ".into();
    assert_not_compatible(&m);
}

#[test]
fn blank_authority_policy_rejected() {
    let mut m = manifest_intent();
    m.authority_policy = "".into();
    assert_not_compatible(&m);
}

#[test]
fn blank_query_policy_rejected() {
    let mut m = manifest_intent();
    m.query_policy = "  ".into();
    assert_not_compatible(&m);
}

#[test]
fn blank_profile_rejected() {
    let mut m = manifest_intent();
    m.profiles.push("  ".into());
    assert_not_compatible(&m);
}

#[test]
fn empty_profiles_rejected() {
    let mut m = manifest_intent();
    m.profiles.clear();
    assert_not_compatible(&m);
}

#[test]
fn duplicate_profile_rejected() {
    let mut m = manifest_intent();
    m.profiles.push("intent.approved".into());
    assert_not_compatible(&m);
}

#[test]
fn empty_prefix_rejected() {
    let mut m = manifest_intent();
    m.namespace_prefixes.push(String::new());
    assert_not_compatible(&m);
}

#[test]
fn no_namespace_prefixes_rejected() {
    let mut m = manifest_intent();
    m.namespace_prefixes.clear();
    assert_not_compatible(&m);
}

#[test]
fn invalid_prefix_no_colon_rejected() {
    let mut m = manifest_intent();
    m.namespace_prefixes.push("intent".into());
    assert_not_compatible(&m);
}

#[test]
fn duplicate_prefix_rejected() {
    let mut m = manifest_intent();
    m.namespace_prefixes.push("intent:".into());
    assert_not_compatible(&m);
}

#[test]
fn blank_vocabulary_rejected() {
    let mut m = manifest_intent();
    m.event_types.push("  ".into());
    assert_not_compatible(&m);
}

#[test]
fn blank_migration_description_rejected() {
    let mut m = manifest_with_chain();
    m.migrations[0].description = "  ".into();
    assert_not_compatible(&m);
}

#[test]
fn invalid_migration_order_rejected() {
    let mut m = manifest_intent();
    m.migrations.push(MigrationDeclaration {
        from_version: "0.2.0".parse().expect("valid"),
        to_version: "0.1.0".parse().expect("valid"),
        description: "bad".into(),
        assertions_remain_valid: true,
        indexes_require_rebuild: false,
    });
    assert_not_compatible(&m);
}

#[test]
fn migration_chain_gap_rejected() {
    let mut m = manifest_with_chain();
    m.migrations[1].from_version = "0.1.5".parse().expect("valid");
    assert_not_compatible(&m);
}

#[test]
fn duplicate_migration_from_rejected() {
    let mut m = manifest_with_chain();
    m.migrations[1].from_version = "0.1.0".parse().expect("valid");
    assert_not_compatible(&m);
}

#[test]
fn migration_chain_not_at_pack_version_rejected() {
    let mut m = manifest_with_chain();
    m.pack_version = "0.4.0".parse().expect("valid");
    assert_not_compatible(&m);
}

#[test]
fn compatibility_reason_order_is_deterministic() {
    let mut m = manifest_intent();
    m.protocol_version = 99;
    m.pack_id = "  ".into();
    m.authority_policy.clear();
    m.profiles.clear();
    let first = check_manifest_compatibility(&m);
    let second = check_manifest_compatibility(&m);
    assert_eq!(first.reasons, second.reasons);
    assert!(matches!(
        first.reasons.as_slice(),
        [
            CompatibilityReason::ProtocolVersionMismatch { .. },
            CompatibilityReason::BlankPackId,
            CompatibilityReason::BlankAuthorityPolicy,
            CompatibilityReason::EmptyProfiles,
        ]
    ));
}

// ---------------------------------------------------------------------------
// Event submission validation tests
// ---------------------------------------------------------------------------

fn load_intent() -> PackEventSubmission {
    serde_json::from_str(include_str!("fixtures/openspec-approved-intent.json"))
        .expect("deserialize")
}

#[test]
fn submission_protocol_mismatch_rejected() {
    let mut sub = load_intent();
    sub.protocol_version = 99;
    assert!(matches!(
        validate_event_submission(&sub, &manifest_intent()),
        Err(SdkError::ProtocolVersionMismatch {
            expected: 1,
            actual: 99
        })
    ));
}

#[test]
fn submission_pack_mismatch_rejected() {
    let mut sub = load_intent();
    sub.pack_ref.pack_id = "wrong.pack".into();
    assert!(matches!(
        validate_event_submission(&sub, &manifest_intent()),
        Err(SdkError::PackMismatch { .. })
    ));
}

#[test]
fn submission_undeclared_profile_rejected() {
    let mut sub = load_intent();
    sub.envelope = EventEnvelope {
        profile: ProfileNamespace::new("wrong.profile").expect("valid"),
        ..sub.envelope
    };
    assert!(matches!(
        validate_event_submission(&sub, &manifest_intent()),
        Err(SdkError::UndeclaredProfile { .. })
    ));
}

#[test]
fn submission_unsupported_payload_version_rejected() {
    let mut sub = load_intent();
    sub.envelope = EventEnvelope {
        event: KernelEvent::SpaceRegistered {
            payload_version: 99,
        },
        scope: None,
        entity: None,
        ..sub.envelope
    };
    assert!(matches!(
        validate_event_submission(&sub, &manifest_intent()),
        Err(SdkError::UnsupportedPayloadVersion {
            expected: 1,
            actual: 99
        })
    ));
}

#[test]
fn submission_incompatible_manifest_rejected() {
    let mut m = manifest_intent();
    m.authority_policy = "  ".into();
    let sub = load_intent();
    assert!(matches!(
        validate_event_submission(&sub, &m),
        Err(SdkError::IncompatibleManifest { .. })
    ));
}

// ---------------------------------------------------------------------------
// Query envelope validation tests
// ---------------------------------------------------------------------------

fn valid_query() -> PackQueryEnvelope {
    PackQueryEnvelope {
        protocol_version: PROTOCOL_VERSION,
        pack_ref: PackReference {
            pack_id: "intent.approved".into(),
            pack_version: "0.1.0".parse().expect("valid"),
        },
        request_id: "req-001".into(),
        target_space: sid(1),
        target_profiles: vec!["intent.approved".into()],
        consistency: QueryConsistency::Fresh,
        result_limit: 50,
        payload_version: 1,
        payload: serde_json::json!({"facet": "intent:status"}),
    }
}

#[test]
fn valid_query_accepted() {
    validate_query_envelope(&valid_query(), &manifest_intent()).expect("valid");
}

#[test]
fn query_protocol_mismatch_rejected() {
    let mut q = valid_query();
    q.protocol_version = 99;
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::ProtocolVersionMismatch { .. })
    ));
}

#[test]
fn query_pack_mismatch_rejected() {
    let mut q = valid_query();
    q.pack_ref.pack_id = "wrong".into();
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::PackMismatch { .. })
    ));
}

#[test]
fn query_incompatible_manifest_rejected() {
    let mut m = manifest_intent();
    m.authority_policy = "  ".into();
    assert!(matches!(
        validate_query_envelope(&valid_query(), &m),
        Err(SdkError::IncompatibleManifest { .. })
    ));
}

#[test]
fn query_blank_request_id_rejected() {
    let mut q = valid_query();
    q.request_id = "  ".into();
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::BlankRequestId)
    ));
}

#[test]
fn query_invalid_payload_version_rejected() {
    let mut q = valid_query();
    q.payload_version = 2;
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::InvalidPayloadVersion {
            expected: 1,
            actual: 2
        })
    ));
}

#[test]
fn query_result_limit_zero_rejected() {
    let mut q = valid_query();
    q.result_limit = 0;
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::InvalidResultLimit { actual: 0, .. })
    ));
}

#[test]
fn query_result_limit_exceeds_max_rejected() {
    let mut q = valid_query();
    q.result_limit = MAX_QUERY_RESULT_LIMIT + 1;
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::InvalidResultLimit { .. })
    ));
}

#[test]
fn query_empty_target_profiles_rejected() {
    let mut q = valid_query();
    q.target_profiles = vec![];
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::EmptyTargetProfiles)
    ));
}

#[test]
fn query_undeclared_target_profile_rejected() {
    let mut q = valid_query();
    q.target_profiles = vec!["unknown.profile".into()];
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::UndeclaredTargetProfile { .. })
    ));
}

#[test]
fn query_duplicate_target_profile_rejected() {
    let mut q = valid_query();
    q.target_profiles = vec!["intent.approved".into(), "intent.approved".into()];
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::DuplicateTargetProfile { .. })
    ));
}

#[test]
fn query_asof_zero_rejected() {
    let mut q = valid_query();
    q.consistency = QueryConsistency::AsOf { ledger_sequence: 0 };
    assert!(matches!(
        validate_query_envelope(&q, &manifest_intent()),
        Err(SdkError::InvalidAsOfLedger { actual: 0 })
    ));
}

#[test]
fn query_asof_valid_accepted() {
    let mut q = valid_query();
    q.consistency = QueryConsistency::AsOf { ledger_sequence: 1 };
    validate_query_envelope(&q, &manifest_intent()).expect("valid AsOf");
}

// ---------------------------------------------------------------------------
// Query round-trip tests
// ---------------------------------------------------------------------------

#[test]
fn query_envelope_round_trip() {
    let q = valid_query();
    let json = serde_json::to_string(&q).expect("serialize");
    assert_eq!(q, serde_json::from_str::<PackQueryEnvelope>(&json).unwrap());
}

#[test]
fn query_consistency_as_of_round_trip() {
    let q = PackQueryEnvelope {
        protocol_version: PROTOCOL_VERSION,
        pack_ref: PackReference {
            pack_id: "structure.external".into(),
            pack_version: "0.1.0".parse().expect("valid"),
        },
        request_id: "req-002".into(),
        target_space: sid(2),
        target_profiles: vec!["structure.external".into()],
        consistency: QueryConsistency::AsOf {
            ledger_sequence: 42,
        },
        result_limit: 10,
        payload_version: 1,
        payload: serde_json::json!({"query": "descendants"}),
    };
    let json = serde_json::to_string(&q).expect("serialize");
    assert_eq!(q, serde_json::from_str::<PackQueryEnvelope>(&json).unwrap());
}

// ---------------------------------------------------------------------------
// Cargo.toml dependency audit
// ---------------------------------------------------------------------------

#[test]
fn no_forbidden_runtime_dependencies() {
    let cargo_toml = include_str!("../Cargo.toml");
    let forbidden = [
        "sqlx",
        "twin-storage-postgres",
        "gdc",
        "sentinel",
        "git2",
        "libgit",
        "openspec",
        "tokio",
        "postgres",
        "reqwest",
        "hyper",
    ];
    let lower = cargo_toml.to_lowercase();
    for word in forbidden {
        assert!(
            !lower.contains(word),
            "forbidden dependency keyword '{word}' in twin-domain-sdk/Cargo.toml"
        );
    }
    assert!(lower.contains("twin-core"));
    assert!(lower.contains("serde"));
    assert!(lower.contains("semver"));
    assert!(lower.contains("thiserror"));
}
