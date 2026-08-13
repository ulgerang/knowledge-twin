//! Comprehensive unit tests for twin-query: serde, validation, fusion, audit.

use twin_core::*;
use twin_query::*;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn eid(seed: u8) -> EntityId {
    EntityId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn sid(seed: u8) -> SpaceId {
    SpaceId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn scid(seed: u8) -> ScopeId {
    ScopeId::from_uuid(uuid::Uuid::from_bytes([seed; 16]))
}

fn prof(s: &str) -> ProfileNamespace {
    ProfileNamespace::new(s).expect("valid")
}

fn valid_request() -> HybridQueryRequest {
    HybridQueryRequest {
        filters: HardFilters {
            target_space: sid(1),
            target_profiles: vec![prof("test.profile")],
            permitted_scope_roots: vec![scid(10)],
            recursive_scopes: true,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        terms: QueryTerms {
            entity_ids: vec![eid(20)],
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

fn semantic_terms() -> SemanticQueryTerms {
    SemanticQueryTerms {
        model_provider: "fastembed".into(),
        model_name: "fixture-model".into(),
        model_revision: "fixture-model@sha256:abc".into(),
        projector_version: "fixture-projector-v1".into(),
        memory_unit_policy: "personal-sentence-v1".into(),
        entity_aggregation_policy: "entity-max-unit-v1".into(),
        coverage_policy: "distinct-entity-v1".into(),
        query_vector: vec![0.6, 0.8],
    }
}

fn valid_working_memory_request() -> WorkingMemoryRequest {
    WorkingMemoryRequest {
        task_key: "working-memory-test".into(),
        filters: HardFilters {
            target_space: sid(1),
            target_profiles: vec![prof("test.profile")],
            permitted_scope_roots: vec![scid(10)],
            recursive_scopes: true,
            type_constraints: vec![],
            canonical_assertions_only: false,
        },
        consistency: QueryConsistency::Fast,
        lenses: vec![LensSelection {
            pack_id: "test.pack".into(),
            pack_version: "1.0.0".into(),
            lens_id: "test:lens".into(),
            lens_version: "test:v1".into(),
        }],
        selector: ClaimSelector {
            predicates: None,
            endpoint: None,
            max_claims: 1,
        },
        budget: QueryBudget::default(),
    }
}

// ---------------------------------------------------------------------------
// Serde roundtrip
// ---------------------------------------------------------------------------

#[test]
fn lane_kind_serde_roundtrip() {
    for lane in [
        LaneKind::Exact,
        LaneKind::Tag,
        LaneKind::Fts,
        LaneKind::Semantic,
        LaneKind::Graph,
        LaneKind::External,
        LaneKind::Fact,
    ] {
        let json = serde_json::to_string(&lane).expect("serialize");
        let back: LaneKind = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(lane, back);
    }
}

#[test]
fn fact_lane_rejects_canonical_only_and_invalid_terms() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Fact];
    req.terms.fact = Some(FactQueryTerms {
        predicate: "test:role".into(),
        subject: None,
        object: None,
        role: None,
        state: Some("affirmed".into()),
        event_time_start: None,
        event_time_end: None,
        max_derivation_depth: 1,
        projector_version: "p1".into(),
        extraction_version: "e1".into(),
        normalization_version: "n1".into(),
        rule_set_version: "r1".into(),
    });
    assert!(validate_request(&req).is_ok());
    req.filters.canonical_assertions_only = true;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::FactCanonicalOnly)
    ));

    req.filters.canonical_assertions_only = false;
    let fact = req.terms.fact.as_mut().expect("fact terms");
    fact.max_derivation_depth = FACT_HARD_MAX_DERIVATION_DEPTH + 1;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::InvalidFactField("max_derivation_depth"))
    ));
    let fact = req.terms.fact.as_mut().expect("fact terms");
    fact.max_derivation_depth = 1;
    fact.role = Some("not-namespaced".into());
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::InvalidFactField("role"))
    ));
}

#[test]
fn working_memory_rejects_malformed_referent_selectors() {
    let mut request = valid_working_memory_request();
    request.selector.endpoint = Some(ClaimEndpoint::Referent {
        referent_id: "not-hex".into(),
    });
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::InvalidClaimSelector("endpoint.referent"))
    ));

    request.selector.endpoint = Some(ClaimEndpoint::Referent {
        referent_id: "ab".repeat(31),
    });
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::InvalidClaimSelector("endpoint.referent"))
    ));

    request.selector.endpoint = Some(ClaimEndpoint::Referent {
        referent_id: "AB".repeat(32),
    });
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::InvalidClaimSelector("endpoint.referent"))
    ));
}

#[test]
fn working_memory_rejects_malformed_concept_selectors() {
    for (namespace, id, version) in [
        ("", "concept", "v1"),
        ("not-namespaced", "concept", "v1"),
        ("test:concept", "", "v1"),
        ("test:concept", "concept", ""),
    ] {
        let mut request = valid_working_memory_request();
        request.selector.endpoint = Some(ClaimEndpoint::Concept {
            namespace: namespace.into(),
            id: id.into(),
            version: version.into(),
        });
        assert!(matches!(
            validate_working_memory_request(&request),
            Err(QueryError::InvalidClaimSelector("endpoint.concept"))
        ));
    }
}

#[test]
fn working_memory_accepts_valid_referent_and_concept_selectors() {
    let mut request = valid_working_memory_request();
    request.selector.endpoint = Some(ClaimEndpoint::Referent {
        referent_id: "ab".repeat(32),
    });
    assert!(validate_working_memory_request(&request).is_ok());

    request.selector.endpoint = Some(ClaimEndpoint::Concept {
        namespace: "test:concept".into(),
        id: "concept".into(),
        version: "v1".into(),
    });
    assert!(validate_working_memory_request(&request).is_ok());
}

#[test]
fn working_memory_accepts_valid_source_revision_asof_and_rejects_blank_boundary() {
    let mut request = valid_working_memory_request();
    request.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::SourceRevision {
            source_identity: "source://test".into(),
            source_revision: "revision-1".into(),
        },
    };
    assert!(validate_working_memory_request(&request).is_ok());

    request.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::SourceRevision {
            source_identity: " ".into(),
            source_revision: "revision-1".into(),
        },
    };
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::BlankSourceRevisionBoundary)
    ));
}

#[test]
fn working_memory_protocol_ceilings_are_enforced_before_execution() {
    let mut request = valid_working_memory_request();
    request.task_key = "x".repeat(WORKING_MEMORY_HARD_MAX_TASK_KEY_BYTES + 1);
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::BlankTaskKey)
    ));

    let mut request = valid_working_memory_request();
    request.lenses = (0..=WORKING_MEMORY_HARD_MAX_LENSES)
        .map(|index| LensSelection {
            pack_id: "test.pack".into(),
            pack_version: "1.0.0".into(),
            lens_id: format!("test:lens-{index}"),
            lens_version: "test:v1".into(),
        })
        .collect();
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::InvalidLensSelections)
    ));

    let mut request = valid_working_memory_request();
    request.selector.max_claims = WORKING_MEMORY_HARD_MAX_CLAIMS + 1;
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::InvalidClaimSelector("max_claims"))
    ));

    let mut request = valid_working_memory_request();
    request.budget.max_candidates = BUDGET_HARD_MAX_CANDIDATES + 1;
    assert!(matches!(
        validate_working_memory_request(&request),
        Err(QueryError::BudgetTooLarge {
            field: "max_candidates",
            ..
        })
    ));
}

#[test]
fn working_memory_view_deserializes_without_truncation_reasons() {
    let value = serde_json::json!({
        "task_key": "legacy",
        "claims": [],
        "completeness": "incomplete",
        "lens_completeness": [],
        "truncated": false
    });
    let view: WorkingMemoryView = serde_json::from_value(value).expect("legacy view");
    assert!(view.truncation_reasons.is_empty());
}

#[test]
fn consistency_serde_roundtrip() {
    let modes = vec![
        QueryConsistency::Fast,
        QueryConsistency::Fresh {
            sources: vec!["src1".into()],
        },
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence { ledger: 42 },
        },
        QueryConsistency::AsOf {
            boundary: QueryBoundary::SourceRevision {
                source_identity: "s".into(),
                source_revision: "r".into(),
            },
        },
    ];
    for m in &modes {
        let json = serde_json::to_string(m).expect("serialize");
        let back: QueryConsistency = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(m, &back);
    }
}

#[test]
fn request_serde_roundtrip() {
    let req = valid_request();
    let json = serde_json::to_string(&req).expect("serialize");
    let back: HybridQueryRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(req, back);
}

#[test]
fn budget_serde_roundtrip() {
    let b = QueryBudget::default();
    let json = serde_json::to_string(&b).expect("serialize");
    let back: QueryBudget = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(b, back);

    let mut legacy = serde_json::to_value(&b).expect("budget value");
    legacy
        .as_object_mut()
        .expect("budget object")
        .remove("max_candidates");
    assert_eq!(
        serde_json::from_value::<QueryBudget>(legacy)
            .expect("legacy budget")
            .max_candidates,
        1_000
    );
}

#[test]
fn external_candidate_serde_roundtrip() {
    let c = ExternalCandidate {
        entity_id: eid(1),
        projection_name: "test-proj".into(),
        canonical_watermark: 100,
        projected_watermark: 95,
    };
    let json = serde_json::to_string(&c).expect("serialize");
    let back: ExternalCandidate = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(c, back);
}

#[test]
fn fact_policy_evidence_roundtrip_exposes_candidate_confidence() {
    let evidence = FactPolicyEvidence {
        evidence_authority: "candidate_projection".into(),
        predicate: "test:predicate".into(),
        source_facet: "test:facet".into(),
        source_set_seq: 7,
        source_identity: "test://facet-source".into(),
        source_revision: "facet-revision-v1".into(),
        source_digest: "aa".repeat(32),
        turn_ordinal: 1,
        turn_role: "assistant".into(),
        byte_start: 0,
        byte_end: 4,
        excerpt_digest: "bb".repeat(32),
        confidence: 0.875,
        derivation_kind: "extracted".into(),
        derivation_depth: 0,
        parent_fact_id: None,
        rule_id: None,
        projector_version: "projector-v1".into(),
        extraction_version: "extractor-v1".into(),
        normalization_version: "normalizer-v1".into(),
        rule_set_version: "test:rules-v1".into(),
        lens_contract_digest: "cc".repeat(32),
        projected_ledger_seq: 9,
    };
    let json = serde_json::to_value(&evidence).expect("serialize Fact evidence");
    assert_eq!(json["confidence"], serde_json::json!(0.875));
    assert_eq!(
        json["lens_contract_digest"],
        serde_json::json!("cc".repeat(32))
    );
    assert_eq!(
        serde_json::from_value::<FactPolicyEvidence>(json).expect("deserialize Fact evidence"),
        evidence
    );
}

#[test]
fn fusion_policy_serde_roundtrip() {
    let p = FusionPolicy::default();
    let json = serde_json::to_string(&p).expect("serialize");
    let back: FusionPolicy = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(p, back);
}

// ---------------------------------------------------------------------------
// Budget defaults and bounds
// ---------------------------------------------------------------------------

#[test]
fn budget_defaults_are_conservative() {
    let b = QueryBudget::default();
    assert_eq!(b.max_elapsed_ms, 5_000);
    assert_eq!(b.max_results, 50);
    assert_eq!(b.max_candidates, 1_000);
    assert_eq!(b.max_graph_depth, 3);
    assert_eq!(b.max_graph_nodes, 100);
    assert_eq!(b.max_graph_edges, 200);
    assert_eq!(b.max_type_expansions, 10);
    assert_eq!(b.max_reconciliations, 5);
    assert_eq!(b.max_explanation_bytes, 4_096);
}

#[test]
fn budget_too_small_rejected() {
    let mut req = valid_request();
    req.budget.max_results = 0;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::BudgetTooSmall {
            field: "max_results",
            ..
        })
    ));
}

#[test]
fn budget_too_large_rejected() {
    let mut req = valid_request();
    req.budget.max_elapsed_ms = BUDGET_HARD_MAX_ELAPSED_MS + 1;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::BudgetTooLarge {
            field: "max_elapsed_ms",
            ..
        })
    ));
}

// ---------------------------------------------------------------------------
// Validation: profiles / scopes / lanes
// ---------------------------------------------------------------------------

#[test]
fn empty_profiles_rejected() {
    let mut req = valid_request();
    req.filters.target_profiles = vec![];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::EmptyProfiles)
    ));
}

#[test]
fn duplicate_profiles_rejected() {
    let mut req = valid_request();
    req.filters.target_profiles = vec![prof("dup"), prof("dup")];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::DuplicateProfile(_))
    ));
}

#[test]
fn hard_filter_cardinality_is_bounded() {
    let mut req = valid_request();
    req.filters.target_profiles = (0..=HARD_FILTER_MAX_TARGET_PROFILES)
        .map(|index| prof(&format!("profile.{index}")))
        .collect();
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::HardFilterCardinalityExceeded {
            field: "target_profiles",
            ..
        })
    ));

    let mut req = valid_request();
    req.filters.permitted_scope_roots = (0..=HARD_FILTER_MAX_SCOPE_ROOTS)
        .map(|index| {
            ScopeId::from_uuid(uuid::Uuid::from_u128(
                u128::try_from(index).expect("bounded index") + 1,
            ))
        })
        .collect();
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::HardFilterCardinalityExceeded {
            field: "permitted_scope_roots",
            ..
        })
    ));
}

#[test]
fn empty_scope_roots_rejected() {
    let mut req = valid_request();
    req.filters.permitted_scope_roots = vec![];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::EmptyScopeRoots)
    ));
}

#[test]
fn empty_lanes_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::EmptyLanes)
    ));
}

#[test]
fn duplicate_lanes_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Exact, LaneKind::Exact];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::DuplicateLane(LaneKind::Exact))
    ));
}

// ---------------------------------------------------------------------------
// Validation: lane-term requirements
// ---------------------------------------------------------------------------

#[test]
fn exact_lane_without_entity_ids_rejected() {
    let mut req = valid_request();
    req.terms.entity_ids = vec![];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::LaneMissingTerms {
            lane: LaneKind::Exact,
            ..
        })
    ));
}

#[test]
fn tag_lane_without_facets_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Tag];
    req.terms.facet_constraints = vec![];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::LaneMissingTerms {
            lane: LaneKind::Tag,
            ..
        })
    ));
}

#[test]
fn fts_lane_without_text_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Fts];
    req.terms.fts_text = None;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::LaneMissingTerms {
            lane: LaneKind::Fts,
            ..
        })
    ));
}

#[test]
fn fts_lane_with_blank_text_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Fts];
    req.terms.fts_text = Some("   ".into());
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::LaneMissingTerms {
            lane: LaneKind::Fts,
            ..
        })
    ));
}

#[test]
fn semantic_lane_requires_versioned_normalized_terms() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Semantic];
    req.terms.entity_ids.clear();
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::LaneMissingTerms {
            lane: LaneKind::Semantic,
            ..
        })
    ));

    req.terms.semantic = Some(semantic_terms());
    validate_request(&req).expect("valid semantic query");

    req.terms.semantic.as_mut().expect("terms").query_vector = vec![1.0, f32::NAN];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::NonFiniteSemanticValue { index: 1 })
    ));

    req.terms.semantic = Some(semantic_terms());
    req.terms.semantic.as_mut().expect("terms").query_vector = vec![1.0, 1.0];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::UnnormalizedSemanticVector { .. })
    ));
}

#[test]
fn graph_lane_without_starts_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Graph];
    req.terms.graph_starts = vec![];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::LaneMissingTerms {
            lane: LaneKind::Graph,
            ..
        })
    ));
}

// ---------------------------------------------------------------------------
// Validation: facets, fresh, as-of
// ---------------------------------------------------------------------------

#[test]
fn invalid_facet_name_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Tag];
    req.terms.facet_constraints = vec![FacetConstraint {
        facet: "no-namespace".into(),
        allowed_values: vec![serde_json::json!("x")],
    }];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::InvalidFacetName(_))
    ));
}

#[test]
fn empty_facet_values_rejected() {
    let mut req = valid_request();
    req.enabled_lanes = vec![LaneKind::Tag];
    req.terms.facet_constraints = vec![FacetConstraint {
        facet: "test:tag".into(),
        allowed_values: vec![],
    }];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::EmptyFacetValues(_))
    ));
}

#[test]
fn type_constraints_are_namespaced_and_budgeted() {
    let mut req = valid_request();
    req.filters.type_constraints = vec![FacetConstraint {
        facet: "not-namespaced".into(),
        allowed_values: vec![serde_json::json!("component")],
    }];
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::InvalidFacetName(_))
    ));

    req.filters.type_constraints = vec![
        FacetConstraint {
            facet: "test:type".into(),
            allowed_values: vec![serde_json::json!("a")],
        },
        FacetConstraint {
            facet: "test:kind".into(),
            allowed_values: vec![serde_json::json!("b")],
        },
    ];
    req.budget.max_type_expansions = 1;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::TypeExpansionBudgetExceeded { .. })
    ));
}

#[test]
fn blank_fresh_source_rejected() {
    let mut req = valid_request();
    req.consistency = QueryConsistency::Fresh {
        sources: vec!["  ".into()],
    };
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::BlankFreshSource)
    ));
}

#[test]
fn fresh_sources_are_unique_and_budgeted() {
    let mut req = valid_request();
    req.consistency = QueryConsistency::Fresh {
        sources: vec!["source-a".into(), "source-a".into()],
    };
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::DuplicateFreshSource(_))
    ));

    req.consistency = QueryConsistency::Fresh {
        sources: vec!["source-a".into(), "source-b".into()],
    };
    req.budget.max_reconciliations = 1;
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::ReconciliationBudgetExceeded { .. })
    ));
}

#[test]
fn invalid_ledger_rejected() {
    let mut req = valid_request();
    req.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence { ledger: 0 },
    };
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::InvalidLedger)
    ));
}

#[test]
fn blank_source_revision_boundary_rejected() {
    let mut req = valid_request();
    req.consistency = QueryConsistency::AsOf {
        boundary: QueryBoundary::SourceRevision {
            source_identity: "source".into(),
            source_revision: " ".into(),
        },
    };
    assert!(matches!(
        validate_request(&req),
        Err(QueryError::BlankSourceRevisionBoundary)
    ));
}

// ---------------------------------------------------------------------------
// External candidate
// ---------------------------------------------------------------------------

#[test]
fn external_candidate_stale_helper() {
    let stale = ExternalCandidate {
        entity_id: eid(1),
        projection_name: "p".into(),
        canonical_watermark: 100,
        projected_watermark: 90,
    };
    assert!(stale.is_stale());

    let fresh = ExternalCandidate {
        entity_id: eid(2),
        projection_name: "p".into(),
        canonical_watermark: 100,
        projected_watermark: 100,
    };
    assert!(!fresh.is_stale());
}

#[test]
fn external_candidate_without_lane_rejected() {
    let c = ExternalCandidate {
        entity_id: eid(1),
        projection_name: "p".into(),
        canonical_watermark: 1,
        projected_watermark: 1,
    };
    assert!(matches!(
        validate_external_candidate(&c, false),
        Err(QueryError::ExternalCandidateRejected(_))
    ));
}

#[test]
fn external_candidate_with_lane_accepted() {
    let c = ExternalCandidate {
        entity_id: eid(1),
        projection_name: "p".into(),
        canonical_watermark: 1,
        projected_watermark: 1,
    };
    assert!(validate_external_candidate(&c, true).is_ok());
}

#[test]
fn malformed_external_candidate_rejected() {
    for c in [
        ExternalCandidate {
            entity_id: eid(1),
            projection_name: " ".into(),
            canonical_watermark: 1,
            projected_watermark: 1,
        },
        ExternalCandidate {
            entity_id: eid(1),
            projection_name: "p".into(),
            canonical_watermark: -1,
            projected_watermark: -1,
        },
        ExternalCandidate {
            entity_id: eid(1),
            projection_name: "p".into(),
            canonical_watermark: 1,
            projected_watermark: 2,
        },
    ] {
        assert!(matches!(
            validate_external_candidate(&c, true),
            Err(QueryError::ExternalCandidateRejected(_))
        ));
    }
}

// ---------------------------------------------------------------------------
// Fusion
// ---------------------------------------------------------------------------

#[test]
fn fusion_reproducible() {
    let policy = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 100), (LaneKind::Fts, 50)],
    };
    let rankings = vec![
        LaneRanking {
            lane: LaneKind::Exact,
            rankings: vec![eid(1), eid(2)],
        },
        LaneRanking {
            lane: LaneKind::Fts,
            rankings: vec![eid(2), eid(1)],
        },
    ];

    let r1 = fuse_rankings(&policy, &rankings).expect("fuse");
    let r2 = fuse_rankings(&policy, &rankings).expect("fuse");
    assert_eq!(r1, r2, "fusion must be reproducible");
}

#[test]
fn fusion_dedup_and_matched_lanes() {
    let policy = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 100), (LaneKind::Fts, 50)],
    };
    let rankings = vec![
        LaneRanking {
            lane: LaneKind::Exact,
            rankings: vec![eid(1), eid(2)],
        },
        LaneRanking {
            lane: LaneKind::Fts,
            rankings: vec![eid(1)],
        },
    ];
    let results = fuse_rankings(&policy, &rankings).expect("fuse");

    // eid(1) appears once despite being in both lanes
    let e1 = results.iter().find(|r| r.entity_id == eid(1)).expect("e1");
    assert_eq!(e1.matched_lanes.len(), 2, "matched by both lanes");
    assert_eq!(e1.per_lane.len(), 2);

    let e2 = results.iter().find(|r| r.entity_id == eid(2)).expect("e2");
    assert_eq!(e2.matched_lanes, vec![LaneKind::Exact]);
}

#[test]
fn fusion_weights_affect_order() {
    let rankings = vec![
        LaneRanking {
            lane: LaneKind::Exact,
            rankings: vec![eid(1)],
        },
        LaneRanking {
            lane: LaneKind::Fts,
            rankings: vec![eid(2)],
        },
    ];
    // High Exact weight → eid(1) wins
    let p_high = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 100), (LaneKind::Fts, 10)],
    };
    let r_high = fuse_rankings(&p_high, &rankings).expect("fuse");
    assert_eq!(r_high[0].entity_id, eid(1));

    // High Fts weight → eid(2) wins
    let p_low = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 10), (LaneKind::Fts, 100)],
    };
    let r_low = fuse_rankings(&p_low, &rankings).expect("fuse");
    assert_eq!(r_low[0].entity_id, eid(2));
}

#[test]
fn fusion_tie_break_entity_id_ascending() {
    // Both entities at rank 1 with same weight → same score
    let policy = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 100), (LaneKind::Fts, 100)],
    };
    let rankings = vec![
        LaneRanking {
            lane: LaneKind::Exact,
            rankings: vec![eid(2)],
        },
        LaneRanking {
            lane: LaneKind::Fts,
            rankings: vec![eid(1)],
        },
    ];
    let results = fuse_rankings(&policy, &rankings).expect("fuse");

    assert_eq!(
        results[0].score_micros, results[1].score_micros,
        "same score"
    );
    // Tie broken by EntityId ascending: eid(1) before eid(2)
    assert_eq!(results[0].entity_id, eid(1));
    assert_eq!(results[1].entity_id, eid(2));
}

#[test]
fn fusion_duplicate_lane_rejected() {
    let policy = FusionPolicy::default();
    let rankings = vec![
        LaneRanking {
            lane: LaneKind::Exact,
            rankings: vec![eid(1)],
        },
        LaneRanking {
            lane: LaneKind::Exact,
            rankings: vec![eid(2)],
        },
    ];
    assert!(matches!(
        fuse_rankings(&policy, &rankings),
        Err(QueryError::DuplicateLaneRanking(LaneKind::Exact))
    ));
}

#[test]
fn fusion_duplicate_entity_in_lane_rejected() {
    let policy = FusionPolicy::default();
    let rankings = vec![LaneRanking {
        lane: LaneKind::Exact,
        rankings: vec![eid(1), eid(1)],
    }];
    assert!(matches!(
        fuse_rankings(&policy, &rankings),
        Err(QueryError::DuplicateEntityInLane(_, LaneKind::Exact))
    ));
}

#[test]
fn fusion_score_formula() {
    // Single lane, weight=100, entity at rank 1
    // score = 100 * 1_000_000 / (60 + 1) = 100_000_000 / 61 = 1_639_344
    let policy = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 100)],
    };
    let rankings = vec![LaneRanking {
        lane: LaneKind::Exact,
        rankings: vec![eid(1)],
    }];
    let results = fuse_rankings(&policy, &rankings).expect("fuse");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].score_micros, 1_639_344);
    assert_eq!(results[0].per_lane[0].rank, 1);
    assert_eq!(results[0].per_lane[0].contribution_micros, 1_639_344);
}

// ---------------------------------------------------------------------------
// Detailed evidence optionality
// ---------------------------------------------------------------------------

#[test]
fn fusion_policy_rejects_duplicate_or_zero_weights() {
    let rankings = vec![LaneRanking {
        lane: LaneKind::Exact,
        rankings: vec![eid(1)],
    }];
    let duplicate = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 10), (LaneKind::Exact, 20)],
    };
    assert!(matches!(
        fuse_rankings(&duplicate, &rankings),
        Err(QueryError::DuplicatePolicyWeight(LaneKind::Exact))
    ));

    let zero = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Exact, 0)],
    };
    assert!(matches!(
        fuse_rankings(&zero, &rankings),
        Err(QueryError::ZeroPolicyWeight(LaneKind::Exact))
    ));
}

#[test]
fn detailed_explanation_optional() {
    // Minimal result: no detailed explanation
    let minimal = QueryResult {
        entity_id: eid(1),
        label: "Entity One".into(),
        scope_id: scid(10),
        profile: prof("test.profile"),
        matched_lanes: vec![LaneKind::Exact],
        score_micros: 1000,
        minimal_explanation: MinimalExplanation {
            matched_lanes: vec![LaneKind::Exact],
            source_identity: "s".into(),
            source_revision: "r1".into(),
            authority_method: "deterministic".into(),
            profile: "p".into(),
            watermarks: WatermarkEvidence {
                canonical_ledger_seq: 10,
                projected_ledger_seq: 10,
                is_stale: false,
            },
        },
        detailed_explanation: None,
        semantic_policy: None,
        fact_policy: None,
    };
    let json = serde_json::to_string(&minimal).expect("serialize");
    let back: QueryResult = serde_json::from_str(&json).expect("deserialize");
    assert!(back.detailed_explanation.is_none());
}

// ---------------------------------------------------------------------------
// Dependency audit
// ---------------------------------------------------------------------------

#[test]
fn no_forbidden_dependencies() {
    let cargo_toml = include_str!("../Cargo.toml");
    let forbidden = [
        "sqlx",
        "twin-storage-postgres",
        "tokio",
        "reqwest",
        "hyper",
        "git2",
        "libgit",
        "gdc",
        "sentinel",
    ];
    let lower = cargo_toml.to_lowercase();
    for word in forbidden {
        assert!(
            !lower.contains(word),
            "forbidden dependency keyword '{word}' in twin-query/Cargo.toml"
        );
    }
    assert!(lower.contains("twin-core"), "must depend on twin-core");
    assert!(lower.contains("serde"), "must depend on serde");
    assert!(lower.contains("thiserror"), "must depend on thiserror");
}
