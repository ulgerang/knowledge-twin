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

    // --- Profiles ---
    if req.filters.target_profiles.is_empty() {
        return Err(QueryError::EmptyProfiles);
    }
    let mut seen_profiles: HashSet<&str> = HashSet::new();
    for p in &req.filters.target_profiles {
        let s = p.as_str();
        if !seen_profiles.insert(s) {
            return Err(QueryError::DuplicateProfile(s.to_string()));
        }
    }

    // --- Scope roots ---
    if req.filters.permitted_scope_roots.is_empty() {
        return Err(QueryError::EmptyScopeRoots);
    }
    let mut seen_scopes: HashSet<uuid::Uuid> = HashSet::new();
    for s in &req.filters.permitted_scope_roots {
        let u = s.as_uuid();
        if !seen_scopes.insert(u) {
            return Err(QueryError::DuplicateScopeRoot(u.to_string()));
        }
    }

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
        };
        if !ok {
            return Err(QueryError::LaneMissingTerms { lane, requirement });
        }
    }

    // --- Pack-owned facet and type constraints ---
    for fc in req
        .terms
        .facet_constraints
        .iter()
        .chain(&req.filters.type_constraints)
    {
        let name = fc.facet.trim();
        if name.is_empty() || !name.contains(':') {
            return Err(QueryError::InvalidFacetName(fc.facet.clone()));
        }
        if fc.allowed_values.is_empty() {
            return Err(QueryError::EmptyFacetValues(fc.facet.clone()));
        }
    }
    if req.filters.type_constraints.len() > req.budget.max_type_expansions as usize {
        return Err(QueryError::TypeExpansionBudgetExceeded {
            actual: req.filters.type_constraints.len(),
            max: req.budget.max_type_expansions,
        });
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
    let checks: [(&'static str, u32, u32); 8] = [
        (
            "max_elapsed_ms",
            b.max_elapsed_ms,
            BUDGET_HARD_MAX_ELAPSED_MS,
        ),
        ("max_results", b.max_results, BUDGET_HARD_MAX_RESULTS),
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
