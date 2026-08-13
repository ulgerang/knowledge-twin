//! Request and external-candidate validation.

use std::collections::HashSet;

use crate::error::QueryError;
use crate::types::*;

/// Validate a hybrid query request.
///
/// Checks profiles/scope uniqueness and nonemptiness, lane validity,
/// lane-term requirements, facet namespacing, FTS nonblank, Fresh sources,
/// AsOf ledger, and budget bounds.
pub fn validate_request(req: &HybridQueryRequest) -> Result<(), QueryError> {
    validate_budget(&req.budget)?;
    validate_hard_filters(&req.filters)?;
    validate_type_constraint_budget(&req.filters, &req.budget)?;

    // --- Lanes ---
    if req.enabled_lanes.is_empty() {
        return Err(QueryError::EmptyLanes);
    }
    let mut seen_lanes: HashSet<LaneKind> = HashSet::new();
    for &lane in &req.enabled_lanes {
        if !seen_lanes.insert(lane) {
            return Err(QueryError::DuplicateLane(lane));
        }
    }

    // --- Lane-term requirements ---
    for &lane in &req.enabled_lanes {
        let (ok, requirement) = match lane {
            LaneKind::Exact => (!req.terms.entity_ids.is_empty(), "entity_ids"),
            LaneKind::Tag => (!req.terms.facet_constraints.is_empty(), "facet_constraints"),
            LaneKind::Fts => (
                req.terms
                    .fts_text
                    .as_ref()
                    .is_some_and(|t| !t.trim().is_empty()),
                "fts_text",
            ),
            LaneKind::Semantic => (req.terms.semantic.is_some(), "semantic"),
            LaneKind::Graph => (!req.terms.graph_starts.is_empty(), "graph_starts"),
            LaneKind::External => (true, ""),
            LaneKind::Fact => (req.terms.fact.is_some(), "fact"),
        };
        if !ok {
            return Err(QueryError::LaneMissingTerms { lane, requirement });
        }
    }

    if request_has_fact(req) && req.filters.canonical_assertions_only {
        return Err(QueryError::FactCanonicalOnly);
    }
    if let Some(fact) = &req.terms.fact {
        for (field, value) in [
            ("predicate", fact.predicate.as_str()),
            ("projector_version", fact.projector_version.as_str()),
            ("extraction_version", fact.extraction_version.as_str()),
            ("normalization_version", fact.normalization_version.as_str()),
            ("rule_set_version", fact.rule_set_version.as_str()),
        ] {
            if value.trim().is_empty() || (field == "predicate" && !value.contains(':')) {
                return Err(QueryError::InvalidFactField(field));
            }
        }
        if fact
            .state
            .as_ref()
            .is_some_and(|s| !matches!(s.as_str(), "affirmed" | "negated" | "uncertain"))
        {
            return Err(QueryError::InvalidFactField("state"));
        }
        if let (Some(start), Some(end)) = (fact.event_time_start, fact.event_time_end)
            && start >= end
        {
            return Err(QueryError::InvalidFactField("event_time"));
        }
        if fact.max_derivation_depth > FACT_HARD_MAX_DERIVATION_DEPTH {
            return Err(QueryError::InvalidFactField("max_derivation_depth"));
        }
        if fact
            .role
            .as_ref()
            .is_some_and(|role| role.trim().is_empty() || !role.contains(':'))
        {
            return Err(QueryError::InvalidFactField("role"));
        }
    }

    // --- Pack-owned facet and type constraints ---
    for fc in req.terms.facet_constraints.iter() {
        let name = fc.facet.trim();
        if name.is_empty() || !name.contains(':') {
            return Err(QueryError::InvalidFacetName(fc.facet.clone()));
        }
        if fc.allowed_values.is_empty() {
            return Err(QueryError::EmptyFacetValues(fc.facet.clone()));
        }
    }

    // --- FTS text ---
    if let Some(ref text) = req.terms.fts_text
        && text.trim().is_empty()
    {
        return Err(QueryError::BlankFtsText);
    }

    if let Some(semantic) = &req.terms.semantic {
        for (field, value) in [
            ("model_provider", semantic.model_provider.as_str()),
            ("model_name", semantic.model_name.as_str()),
            ("model_revision", semantic.model_revision.as_str()),
            ("projector_version", semantic.projector_version.as_str()),
            ("memory_unit_policy", semantic.memory_unit_policy.as_str()),
            (
                "entity_aggregation_policy",
                semantic.entity_aggregation_policy.as_str(),
            ),
            ("coverage_policy", semantic.coverage_policy.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(QueryError::BlankSemanticField(field));
            }
        }
        let dimension = semantic.query_vector.len();
        if !(1..=SEMANTIC_VECTOR_HARD_MAX_DIMENSIONS).contains(&dimension) {
            return Err(QueryError::InvalidSemanticDimension {
                actual: dimension,
                max: SEMANTIC_VECTOR_HARD_MAX_DIMENSIONS,
            });
        }
        let mut squared_norm = 0.0_f64;
        for (index, value) in semantic.query_vector.iter().enumerate() {
            if !value.is_finite() {
                return Err(QueryError::NonFiniteSemanticValue { index });
            }
            squared_norm += f64::from(*value) * f64::from(*value);
        }
        if (squared_norm - 1.0).abs() > 0.001 {
            return Err(QueryError::UnnormalizedSemanticVector { squared_norm });
        }
        if semantic.entity_aggregation_policy != "entity-max-unit-v1" {
            return Err(QueryError::UnsupportedSemanticPolicy {
                field: "entity_aggregation_policy",
                value: semantic.entity_aggregation_policy.clone(),
            });
        }
        if semantic.coverage_policy != "distinct-entity-v1" {
            return Err(QueryError::UnsupportedSemanticPolicy {
                field: "coverage_policy",
                value: semantic.coverage_policy.clone(),
            });
        }
    }

    // --- Fresh sources ---
    if let QueryConsistency::Fresh { sources } = &req.consistency {
        let mut seen_sources = HashSet::new();
        for s in sources {
            if s.trim().is_empty() {
                return Err(QueryError::BlankFreshSource);
            }
            if !seen_sources.insert(s.as_str()) {
                return Err(QueryError::DuplicateFreshSource(s.clone()));
            }
        }
        if sources.len() > req.budget.max_reconciliations as usize {
            return Err(QueryError::ReconciliationBudgetExceeded {
                actual: sources.len(),
                max: req.budget.max_reconciliations,
            });
        }
    }

    // --- AsOf ledger ---
    if let QueryConsistency::AsOf {
        boundary: QueryBoundary::LedgerSequence { ledger },
    } = &req.consistency
        && *ledger < 1
    {
        return Err(QueryError::InvalidLedger);
    }

    if let QueryConsistency::AsOf {
        boundary:
            QueryBoundary::SourceRevision {
                source_identity,
                source_revision,
            },
    } = &req.consistency
        && (source_identity.trim().is_empty() || source_revision.trim().is_empty())
    {
        return Err(QueryError::BlankSourceRevisionBoundary);
    }

    Ok(())
}

/// Validate the reusable hard-filter subset shared by hybrid query and
/// Working Memory.  Keeping this in one place prevents a task view from
/// accidentally accepting a weaker permission/profile/type contract.
pub fn validate_hard_filters(filters: &HardFilters) -> Result<(), QueryError> {
    if filters.target_profiles.is_empty() {
        return Err(QueryError::EmptyProfiles);
    }
    if filters.target_profiles.len() > HARD_FILTER_MAX_TARGET_PROFILES {
        return Err(QueryError::HardFilterCardinalityExceeded {
            field: "target_profiles",
            max: HARD_FILTER_MAX_TARGET_PROFILES,
            actual: filters.target_profiles.len(),
        });
    }
    let mut profiles = HashSet::new();
    for profile in &filters.target_profiles {
        if !profiles.insert(profile.as_str()) {
            return Err(QueryError::DuplicateProfile(profile.as_str().to_owned()));
        }
    }
    if filters.permitted_scope_roots.is_empty() {
        return Err(QueryError::EmptyScopeRoots);
    }
    if filters.permitted_scope_roots.len() > HARD_FILTER_MAX_SCOPE_ROOTS {
        return Err(QueryError::HardFilterCardinalityExceeded {
            field: "permitted_scope_roots",
            max: HARD_FILTER_MAX_SCOPE_ROOTS,
            actual: filters.permitted_scope_roots.len(),
        });
    }
    let mut scopes = HashSet::new();
    for scope in &filters.permitted_scope_roots {
        if !scopes.insert(scope.as_uuid()) {
            return Err(QueryError::DuplicateScopeRoot(scope.as_uuid().to_string()));
        }
    }
    for constraint in &filters.type_constraints {
        if constraint.facet.trim().is_empty() || !constraint.facet.contains(':') {
            return Err(QueryError::InvalidFacetName(constraint.facet.clone()));
        }
        if constraint.allowed_values.is_empty() {
            return Err(QueryError::EmptyFacetValues(constraint.facet.clone()));
        }
    }
    Ok(())
}

fn validate_type_constraint_budget(
    filters: &HardFilters,
    budget: &QueryBudget,
) -> Result<(), QueryError> {
    if filters.type_constraints.len() > budget.max_type_expansions as usize {
        return Err(QueryError::TypeExpansionBudgetExceeded {
            actual: filters.type_constraints.len(),
            max: budget.max_type_expansions,
        });
    }
    Ok(())
}

/// Validate only the public, storage-free Working Memory contract.
pub fn validate_working_memory_request(
    req: &crate::types::WorkingMemoryRequest,
) -> Result<(), QueryError> {
    validate_budget(&req.budget)?;
    validate_hard_filters(&req.filters)?;
    validate_type_constraint_budget(&req.filters, &req.budget)?;
    if req.task_key.trim().is_empty() {
        return Err(QueryError::BlankTaskKey);
    }
    if req.task_key.len() > WORKING_MEMORY_HARD_MAX_TASK_KEY_BYTES {
        return Err(QueryError::BlankTaskKey);
    }
    if req.filters.canonical_assertions_only {
        return Err(QueryError::WorkingMemoryCanonicalOnly);
    }
    if req.lenses.is_empty()
        || req.lenses.len() > WORKING_MEMORY_HARD_MAX_LENSES
        || req.lenses.iter().any(|l| {
            l.pack_id.trim().is_empty()
                || l.pack_version.trim().is_empty()
                || semver::Version::parse(&l.pack_version).is_err()
                || l.lens_id.trim().is_empty()
                || l.lens_version.trim().is_empty()
                || !l.lens_id.contains(':')
                || !l.lens_version.contains(':')
        })
    {
        return Err(QueryError::InvalidLensSelections);
    }
    let mut selected = HashSet::new();
    if !req
        .lenses
        .iter()
        .all(|l| selected.insert((&l.pack_id, &l.pack_version, &l.lens_id, &l.lens_version)))
    {
        return Err(QueryError::InvalidLensSelections);
    }
    if req.selector.max_claims == 0
        || req.selector.max_claims > req.budget.max_results
        || req.selector.max_claims > WORKING_MEMORY_HARD_MAX_CLAIMS
    {
        return Err(QueryError::InvalidClaimSelector("max_claims"));
    }
    if req.selector.predicates.as_ref().is_some_and(|ps| {
        ps.is_empty() || ps.iter().any(|p| p.trim().is_empty() || !p.contains(':'))
    }) {
        return Err(QueryError::InvalidClaimSelector("predicates"));
    }
    if let Some(endpoint) = &req.selector.endpoint {
        match endpoint {
            crate::types::ClaimEndpoint::Referent { referent_id }
                if hex::decode(referent_id)
                    .map_or(true, |id| id.len() != 32 || hex::encode(id) != *referent_id) =>
            {
                return Err(QueryError::InvalidClaimSelector("endpoint.referent"));
            }
            crate::types::ClaimEndpoint::Concept {
                namespace,
                id,
                version,
            } if namespace.trim().is_empty()
                || !namespace.contains(':')
                || id.trim().is_empty()
                || version.trim().is_empty() =>
            {
                return Err(QueryError::InvalidClaimSelector("endpoint.concept"));
            }
            _ => {}
        }
    }
    match &req.consistency {
        QueryConsistency::Fresh { .. } => {
            return Err(QueryError::InvalidClaimSelector(
                "Fresh consistency is unavailable for Working Memory",
            ));
        }
        QueryConsistency::AsOf {
            boundary:
                QueryBoundary::SourceRevision {
                    source_identity,
                    source_revision,
                },
        } if source_identity.trim().is_empty() || source_revision.trim().is_empty() => {
            return Err(QueryError::BlankSourceRevisionBoundary);
        }
        QueryConsistency::AsOf {
            boundary: QueryBoundary::LedgerSequence { ledger },
        } if *ledger < 1 => return Err(QueryError::InvalidLedger),
        _ => {}
    }
    Ok(())
}

fn request_has_fact(req: &HybridQueryRequest) -> bool {
    req.enabled_lanes.contains(&LaneKind::Fact)
}

/// Validate an external candidate.
///
/// Rejects disabled-lane use and malformed projection metadata. Staleness is
/// reported via [`ExternalCandidate::is_stale`]; the storage layer additionally
/// compares the supplied boundary with PostgreSQL before admission.
pub fn validate_external_candidate(
    candidate: &ExternalCandidate,
    external_lane_enabled: bool,
) -> Result<(), QueryError> {
    if !external_lane_enabled {
        return Err(QueryError::ExternalCandidateRejected(
            "external candidate provided but External lane not enabled".into(),
        ));
    }
    if candidate.projection_name.trim().is_empty() {
        return Err(QueryError::ExternalCandidateRejected(
            "projection name must be nonblank".into(),
        ));
    }
    if candidate.canonical_watermark < 0 || candidate.projected_watermark < 0 {
        return Err(QueryError::ExternalCandidateRejected(
            "watermarks must be nonnegative".into(),
        ));
    }
    if candidate.projected_watermark > candidate.canonical_watermark {
        return Err(QueryError::ExternalCandidateRejected(
            "projected watermark cannot exceed canonical watermark".into(),
        ));
    }
    Ok(())
}

fn validate_budget(b: &QueryBudget) -> Result<(), QueryError> {
    let checks: [(&'static str, u32, u32); 9] = [
        (
            "max_elapsed_ms",
            b.max_elapsed_ms,
            BUDGET_HARD_MAX_ELAPSED_MS,
        ),
        ("max_results", b.max_results, BUDGET_HARD_MAX_RESULTS),
        (
            "max_candidates",
            b.max_candidates,
            BUDGET_HARD_MAX_CANDIDATES,
        ),
        (
            "max_graph_depth",
            b.max_graph_depth,
            BUDGET_HARD_MAX_GRAPH_DEPTH,
        ),
        (
            "max_graph_nodes",
            b.max_graph_nodes,
            BUDGET_HARD_MAX_GRAPH_NODES,
        ),
        (
            "max_graph_edges",
            b.max_graph_edges,
            BUDGET_HARD_MAX_GRAPH_EDGES,
        ),
        (
            "max_type_expansions",
            b.max_type_expansions,
            BUDGET_HARD_MAX_TYPE_EXPANSIONS,
        ),
        (
            "max_reconciliations",
            b.max_reconciliations,
            BUDGET_HARD_MAX_RECONCILIATIONS,
        ),
        (
            "max_explanation_bytes",
            b.max_explanation_bytes,
            BUDGET_HARD_MAX_EXPLANATION_BYTES,
        ),
    ];
    for (field, actual, max) in checks {
        if actual < 1 {
            return Err(QueryError::BudgetTooSmall { field, actual });
        }
        if actual > max {
            return Err(QueryError::BudgetTooLarge { field, max, actual });
        }
    }
    Ok(())
}
