//! PostgreSQL-backed Fast-mode hybrid query execution.
//!
//! Phase 4C1: supports Exact, Tag, FTS, External, and Graph lane combinations.
//! Per-result watermarks are the minimum of matched lane projected boundaries
//! against a canonical `MAX(events)` boundary.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use uuid::Uuid;

use twin_core::{EntityId, ProfileNamespace, ScopeId};
use twin_query::{
    ConsistencyOutcome, DetailedExplanation, ExplanationLevel, ExternalCandidate, FusionPolicy,
    GraphPathEvidence, HybridQueryRequest, HybridQueryResponse, LaneKind, LaneRankEvidence,
    LaneRanking, MinimalExplanation, QueryConsistency, QueryResult, SemanticPolicyEvidence,
    WatermarkEvidence, fuse_rankings, validate_external_candidate, validate_request,
};

use crate::error::StorageError;
use crate::semantic_projection::semantic_query_projection_name;
use crate::store::PostgresStore;

// ---------------------------------------------------------------------------
// Source reconciler trait
// ---------------------------------------------------------------------------

/// A source reconciler that can trigger bounded external source refresh.
///
/// Implementations are external adapters that know how to pull or poll a
/// specific source. The trait is `Send + Sync` so it can be shared across
/// async tasks.
#[async_trait::async_trait]
pub trait SourceReconciler: Send + Sync {
    /// Reconcile (refresh) the given source identity.
    ///
    /// Returns `Ok(())` on success or `Err(reason)` with a human-readable
    /// explanation of why reconciliation failed.
    async fn reconcile(&self, source_identity: &str) -> Result<(), String>;
}

// ---------------------------------------------------------------------------
// Internal row types
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct EntityProjection {
    entity_id: Uuid,
    scope_id: Uuid,
    label: String,
    profile_namespace: String,
}

#[derive(sqlx::FromRow)]
struct EntityRegistration {
    entity_id: Uuid,
    label: String,
    event_scope: Uuid,
    event_profile: String,
    source_identity: String,
    source_revision: String,
    provenance_method: String,
}

#[derive(sqlx::FromRow)]
struct GraphEdge {
    subject_id: Uuid,
    object_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct AllWatermarks {
    canonical: i64,
    wm_entities: i64,
    wm_facets: i64,
    wm_search: i64,
    wm_semantic: i64,
    wm_relations: i64,
}

struct EligibleEntity {
    scope_id: Uuid,
    label: String,
    profile: String,
    source_identity: String,
    source_revision: String,
    authority_method: String,
}

// ---------------------------------------------------------------------------
// PostgresStore methods
// -----------------------------------------------------------------------

impl PostgresStore {
    /// Execute a Fast-mode hybrid query.
    ///
    /// Supports Exact, Tag, FTS, External, and Graph lane combinations.
    /// Non-Fast consistency modes are rejected.
    pub async fn execute_fast_hybrid_query(
        &self,
        request: &HybridQueryRequest,
        external_candidates: &[ExternalCandidate],
    ) -> Result<HybridQueryResponse, StorageError> {
        validate_request(request)?;

        let ext_enabled = request.enabled_lanes.contains(&LaneKind::External);
        if !external_candidates.is_empty() && !ext_enabled {
            return Err(StorageError::UnsupportedLane(
                "external candidates require the External lane to be enabled".into(),
            ));
        }

        if request.consistency != QueryConsistency::Fast {
            return Err(StorageError::UnsupportedQueryMode(
                "only Fast consistency mode is currently supported".into(),
            ));
        }

        let timeout = Duration::from_millis(request.budget.max_elapsed_ms as u64);
        tokio::time::timeout(
            timeout,
            self.execute_fast_inner(request, external_candidates),
        )
        .await
        .map_err(|_| StorageError::QueryTimeout(timeout))?
    }

    /// Execute a hybrid query with Fast or Fresh consistency.
    ///
    /// Fast delegates to the existing inner executor. Fresh reconciles
    /// configured sources (if a reconciler is supplied), then runs the
    /// same inner executor. AsOf is not yet supported.
    pub async fn execute_hybrid_query(
        &self,
        request: &HybridQueryRequest,
        external_candidates: &[ExternalCandidate],
        reconciler: Option<&dyn SourceReconciler>,
    ) -> Result<HybridQueryResponse, StorageError> {
        validate_request(request)?;

        let ext_enabled = request.enabled_lanes.contains(&LaneKind::External);
        if !external_candidates.is_empty() && !ext_enabled {
            return Err(StorageError::UnsupportedLane(
                "external candidates require the External lane to be enabled".into(),
            ));
        }

        let timeout = Duration::from_millis(request.budget.max_elapsed_ms as u64);

        match &request.consistency {
            QueryConsistency::Fast => tokio::time::timeout(
                timeout,
                self.execute_fast_inner(request, external_candidates),
            )
            .await
            .map_err(|_| StorageError::QueryTimeout(timeout))?,
            QueryConsistency::Fresh { sources } => tokio::time::timeout(
                timeout,
                self.execute_fresh_inner(request, external_candidates, sources, reconciler),
            )
            .await
            .map_err(|_| StorageError::QueryTimeout(timeout))?,
            QueryConsistency::AsOf { boundary } => tokio::time::timeout(
                timeout,
                crate::hybrid_asof::execute_asof_inner(
                    self,
                    request,
                    external_candidates,
                    boundary,
                ),
            )
            .await
            .map_err(|_| StorageError::QueryTimeout(timeout))?,
        }
    }

    async fn execute_fresh_inner(
        &self,
        request: &HybridQueryRequest,
        external_candidates: &[ExternalCandidate],
        sources: &[String],
        reconciler: Option<&dyn SourceReconciler>,
    ) -> Result<HybridQueryResponse, StorageError> {
        // Empty sources succeed without a reconciler.
        if sources.is_empty() {
            let mut resp = self
                .execute_fast_inner(request, external_candidates)
                .await?;
            resp.consistency = ConsistencyOutcome::FreshEstablished {
                reconciled_sources: vec![],
            };
            return Ok(resp);
        }

        // No reconciler configured → cannot claim freshness.
        let Some(reconciler) = reconciler else {
            let mut resp = self
                .execute_fast_inner(request, external_candidates)
                .await?;
            resp.consistency = ConsistencyOutcome::FreshUnavailable {
                reason: "no source reconciler configured".into(),
            };
            return Ok(resp);
        };

        // Reconcile each source in request order; collect first failure.
        let mut reconciled: Vec<String> = Vec::new();
        let mut failure: Option<String> = None;
        for src in sources {
            match reconciler.reconcile(src).await {
                Ok(()) => reconciled.push(src.clone()),
                Err(reason) => {
                    failure = Some(format!("source '{src}': {reason}"));
                    break;
                }
            }
        }

        let mut resp = self
            .execute_fast_inner(request, external_candidates)
            .await?;

        if let Some(reason) = failure {
            resp.consistency = ConsistencyOutcome::FreshUnavailable { reason };
        } else {
            resp.consistency = ConsistencyOutcome::FreshEstablished {
                reconciled_sources: reconciled,
            };
        }

        Ok(resp)
    }

    async fn execute_fast_inner(
        &self,
        request: &HybridQueryRequest,
        external_candidates: &[ExternalCandidate],
    ) -> Result<HybridQueryResponse, StorageError> {
        let space = request.filters.target_space.as_uuid();
        let profiles: Vec<String> = request
            .filters
            .target_profiles
            .iter()
            .map(|p| p.as_str().to_string())
            .collect();
        let roots: Vec<Uuid> = request
            .filters
            .permitted_scope_roots
            .iter()
            .map(|s| s.as_uuid())
            .collect();

        // ---- 1. Resolve allowed scopes ------------------------------------
        let allowed_scopes: Vec<Uuid> = if request.filters.recursive_scopes {
            sqlx::query_scalar(
                "WITH RECURSIVE allowed_scopes AS ( \
                   SELECT scope_id, ARRAY[scope_id]::uuid[] AS path \
                   FROM containment_history \
                   WHERE scope_id = ANY($1) \
                     AND space_id = $2 \
                     AND profile_namespace = ANY($3) \
                     AND valid_to_seq IS NULL \
                   UNION ALL \
                   SELECT ch.scope_id, a.path || ch.scope_id \
                   FROM containment_history ch \
                   JOIN allowed_scopes a ON ch.parent_scope_id = a.scope_id \
                   WHERE ch.space_id = $2 \
                     AND ch.profile_namespace = ANY($3) \
                     AND ch.valid_to_seq IS NULL \
                     AND NOT (ch.scope_id = ANY(a.path)) \
                 ) \
                 SELECT DISTINCT scope_id FROM allowed_scopes",
            )
            .bind(&roots)
            .bind(space)
            .bind(&profiles)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT scope_id FROM containment_history \
                 WHERE scope_id = ANY($1) \
                   AND space_id = $2 \
                   AND profile_namespace = ANY($3) \
                   AND valid_to_seq IS NULL",
            )
            .bind(&roots)
            .bind(space)
            .bind(&profiles)
            .fetch_all(&self.pool)
            .await?
        };

        if allowed_scopes.is_empty() {
            return Ok(empty_response(request));
        }

        // ---- 2. Candidate entities from current_entities ------------------
        let candidates: Vec<EntityProjection> = sqlx::query_as(
            "SELECT entity_id, scope_id, label, profile_namespace \
             FROM current_entities \
             WHERE space_id = $1 \
               AND profile_namespace = ANY($2) \
               AND scope_id = ANY($3)",
        )
        .bind(space)
        .bind(&profiles)
        .bind(&allowed_scopes)
        .fetch_all(&self.pool)
        .await?;

        if candidates.is_empty() {
            return Ok(empty_response(request));
        }

        // ---- 3. Revalidate registrations against canonical events ---------
        let entity_ids: Vec<Uuid> = candidates.iter().map(|c| c.entity_id).collect();
        let registrations: Vec<EntityRegistration> = sqlx::query_as(
            "SELECT DISTINCT ON (e.entity_id) \
                e.entity_id, \
                e.payload->>'label' AS label, \
                e.scope_id AS event_scope, \
                e.profile_namespace AS event_profile, \
                s.identity AS source_identity, \
                sr.revision AS source_revision, \
                p.method AS provenance_method \
             FROM events e \
             JOIN sources s ON e.source_id = s.id \
             JOIN source_revisions sr \
               ON e.source_revision_id = sr.id \
              AND e.source_id = sr.source_id \
             JOIN provenance p ON e.provenance_id = p.id \
             WHERE e.event_type = 'entity_registered' \
               AND e.space_id = $1 \
               AND e.profile_namespace = ANY($2) \
               AND e.entity_id = ANY($3) \
             ORDER BY e.entity_id, e.ledger_sequence DESC",
        )
        .bind(space)
        .bind(&profiles)
        .bind(&entity_ids)
        .fetch_all(&self.pool)
        .await?;

        let reg_map: HashMap<Uuid, &EntityRegistration> =
            registrations.iter().map(|r| (r.entity_id, r)).collect();

        let mut eligible: HashMap<Uuid, EligibleEntity> = HashMap::new();
        for ce in &candidates {
            if let Some(reg) = reg_map.get(&ce.entity_id)
                && reg.event_scope == ce.scope_id
                && reg.event_profile == ce.profile_namespace
                && reg.label == ce.label
            {
                eligible.insert(
                    ce.entity_id,
                    EligibleEntity {
                        scope_id: ce.scope_id,
                        label: ce.label.clone(),
                        profile: ce.profile_namespace.clone(),
                        source_identity: reg.source_identity.clone(),
                        source_revision: reg.source_revision.clone(),
                        authority_method: reg.provenance_method.clone(),
                    },
                );
            }
        }

        if eligible.is_empty() {
            return Ok(empty_response(request));
        }

        // ---- 4. Apply type constraints (AND; facet revalidated) ----------
        for tc in &request.filters.type_constraints {
            let eligible_ids: Vec<Uuid> = eligible.keys().copied().collect();
            let facet_values: Vec<(Uuid, serde_json::Value)> = sqlx::query_as(
                "SELECT DISTINCT csf.entity_id, csf.value \
                 FROM current_state_facets csf \
                 JOIN events e ON e.ledger_sequence = csf.set_seq \
                   AND e.event_type = 'entity_state_facet_set' \
                   AND e.entity_id = csf.entity_id \
                   AND e.space_id = csf.space_id \
                   AND e.profile_namespace = csf.profile_namespace \
                   AND e.payload->>'facet' = csf.facet \
                   AND e.payload->'value' = csf.value \
                 WHERE csf.space_id = $1 \
                   AND csf.profile_namespace = ANY($2) \
                   AND csf.entity_id = ANY($3) \
                   AND csf.facet = $4",
            )
            .bind(space)
            .bind(&profiles)
            .bind(&eligible_ids)
            .bind(&tc.facet)
            .fetch_all(&self.pool)
            .await?;
            let with_facet: HashSet<Uuid> = facet_values
                .into_iter()
                .filter_map(|(entity_id, value)| {
                    tc.allowed_values.contains(&value).then_some(entity_id)
                })
                .collect();

            eligible.retain(|id, _| with_facet.contains(id));
        }

        // ---- 5. Apply canonical_assertions_only ---------------------------
        if request.filters.canonical_assertions_only {
            let eligible_ids: Vec<Uuid> = eligible.keys().copied().collect();
            let canonical_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT DISTINCT subject_id \
                 FROM assertion_lifecycle_history \
                 WHERE subject_id = ANY($1) \
                   AND space_id = $2 \
                   AND profile_namespace = ANY($3) \
                   AND lifecycle = 'canonical' \
                   AND valid_to_seq IS NULL",
            )
            .bind(&eligible_ids)
            .bind(space)
            .bind(&profiles)
            .fetch_all(&self.pool)
            .await?;
            let with_canonical: HashSet<Uuid> = canonical_ids.into_iter().collect();

            eligible.retain(|id, _| with_canonical.contains(id));
        }

        if eligible.is_empty() {
            return Ok(empty_response(request));
        }

        // ---- Capture watermark boundaries ---------------------------------
        let semantic_projection = request
            .terms
            .semantic
            .as_ref()
            .map(semantic_query_projection_name)
            .unwrap_or_else(|| "semantic_memory:disabled".to_owned());
        let wm: AllWatermarks = sqlx::query_as(
            "SELECT \
                COALESCE((SELECT MAX(ledger_sequence) FROM events \
                          WHERE space_id = $1 \
                            AND profile_namespace = ANY($2)), 0) AS canonical, \
                COALESCE((SELECT MIN(COALESCE(pw.projected_ledger_seq, 0)) \
                          FROM unnest($2::text[]) AS req(pn) \
                          LEFT JOIN projection_watermarks pw \
                            ON pw.projection_name = 'current_entities' \
                           AND pw.space_id = $1 \
                           AND pw.profile_namespace = req.pn), 0) AS wm_entities, \
                COALESCE((SELECT MIN(COALESCE(pw.projected_ledger_seq, 0)) \
                          FROM unnest($2::text[]) AS req(pn) \
                          LEFT JOIN projection_watermarks pw \
                            ON pw.projection_name = 'current_state_facets' \
                           AND pw.space_id = $1 \
                           AND pw.profile_namespace = req.pn), 0) AS wm_facets, \
                COALESCE((SELECT MIN(COALESCE(pw.projected_ledger_seq, 0)) \
                          FROM unnest($2::text[]) AS req(pn) \
                          LEFT JOIN projection_watermarks pw \
                            ON pw.projection_name = 'search_documents' \
                           AND pw.space_id = $1 \
                           AND pw.profile_namespace = req.pn), 0) AS wm_search, \
                COALESCE((SELECT MIN(COALESCE(pw.projected_ledger_seq, 0)) \
                          FROM unnest($2::text[]) AS req(pn) \
                          LEFT JOIN projection_watermarks pw \
                            ON pw.projection_name = $3 \
                           AND pw.space_id = $1 \
                           AND pw.profile_namespace = req.pn), 0) AS wm_semantic, \
                COALESCE((SELECT MIN(COALESCE(pw.projected_ledger_seq, 0)) \
                          FROM unnest($2::text[]) AS req(pn) \
                          LEFT JOIN projection_watermarks pw \
                            ON pw.projection_name = 'active_relations' \
                           AND pw.space_id = $1 \
                           AND pw.profile_namespace = req.pn), 0) AS wm_relations",
        )
        .bind(space)
        .bind(&profiles)
        .bind(&semantic_projection)
        .fetch_one(&self.pool)
        .await?;

        // ---- 6. Build lane rankings ---------------------------------------
        let eligible_ids: Vec<Uuid> = eligible.keys().copied().collect();
        let mut rankings: Vec<LaneRanking> = Vec::new();
        let mut ext_watermarks: HashMap<Uuid, i64> = HashMap::new();
        let mut graph_discoveries: HashMap<Uuid, (u32, Vec<Uuid>)> = HashMap::new();
        let mut graph_truncated = false;
        let mut graph_truncation_reasons: Vec<String> = Vec::new();

        // 6a. Exact lane — request order ∩ eligible, dedup.
        if request.enabled_lanes.contains(&LaneKind::Exact) {
            let mut exact_ranked: Vec<EntityId> = Vec::new();
            let mut seen: HashSet<Uuid> = HashSet::new();
            for eid in &request.terms.entity_ids {
                let u = eid.as_uuid();
                if eligible.contains_key(&u) && seen.insert(u) {
                    exact_ranked.push(*eid);
                }
            }
            rankings.push(LaneRanking {
                lane: LaneKind::Exact,
                rankings: exact_ranked,
            });
        }

        // 6b. Tag lane — OR across constraints, rank by match count desc.
        if request.enabled_lanes.contains(&LaneKind::Tag) {
            let mut tag_matches: HashMap<Uuid, u32> = HashMap::new();

            for fc in &request.terms.facet_constraints {
                let facet_values: Vec<(Uuid, serde_json::Value)> = sqlx::query_as(
                    "SELECT DISTINCT csf.entity_id, csf.value \
                     FROM current_state_facets csf \
                     JOIN events e ON e.ledger_sequence = csf.set_seq \
                       AND e.event_type = 'entity_state_facet_set' \
                       AND e.entity_id = csf.entity_id \
                       AND e.space_id = csf.space_id \
                       AND e.profile_namespace = csf.profile_namespace \
                       AND e.payload->>'facet' = csf.facet \
                       AND e.payload->'value' = csf.value \
                     WHERE csf.space_id = $1 \
                       AND csf.profile_namespace = ANY($2) \
                       AND csf.entity_id = ANY($3) \
                       AND csf.facet = $4",
                )
                .bind(space)
                .bind(&profiles)
                .bind(&eligible_ids)
                .bind(&fc.facet)
                .fetch_all(&self.pool)
                .await?;

                for (eid, value) in facet_values {
                    if fc.allowed_values.contains(&value) {
                        *tag_matches.entry(eid).or_insert(0) += 1;
                    }
                }
            }

            let mut tag_ranked: Vec<Uuid> = tag_matches.keys().copied().collect();
            tag_ranked.sort_by(|a, b| tag_matches[b].cmp(&tag_matches[a]).then_with(|| a.cmp(b)));
            rankings.push(LaneRanking {
                lane: LaneKind::Tag,
                rankings: tag_ranked.into_iter().map(EntityId::from_uuid).collect(),
            });
        }

        // 6c. FTS lane — simple tsvector, entity rows only, eligible before rank.
        if request.enabled_lanes.contains(&LaneKind::Fts)
            && let Some(ref text) = request.terms.fts_text
        {
            let fts_ranked: Vec<Uuid> = sqlx::query_scalar(
                "WITH normalized AS ( \
                       SELECT tsvector_to_array(to_tsvector('simple', $1)) AS lexemes \
                     ), q AS ( \
                       SELECT websearch_to_tsquery('simple', COALESCE( \
                         NULLIF(array_to_string(ARRAY( \
                           SELECT lexeme FROM unnest(normalized.lexemes) AS lexeme \
                           WHERE COALESCE(cardinality(ts_lexize('english_stem', lexeme)), 1) > 0 \
                         ), ' OR '), ''), \
                         array_to_string(normalized.lexemes, ' OR ') \
                       )) AS query \
                       FROM normalized \
                     ) \
                     SELECT sd.entity_id \
                     FROM search_documents sd CROSS JOIN q \
                     WHERE sd.space_id = $2 \
                       AND sd.profile_namespace = ANY($3) \
                       AND sd.entity_id IS NOT NULL \
                       AND sd.entity_id = ANY($4) \
                       AND sd.search_tsv @@ q.query \
                     GROUP BY sd.entity_id \
                     ORDER BY MAX(ts_rank_cd(sd.search_tsv, q.query)) DESC, \
                              sd.entity_id ASC",
            )
            .bind(text)
            .bind(space)
            .bind(&profiles)
            .bind(&eligible_ids)
            .fetch_all(&self.pool)
            .await?;
            rankings.push(LaneRanking {
                lane: LaneKind::Fts,
                rankings: fts_ranked.into_iter().map(EntityId::from_uuid).collect(),
            });
        }

        // 6d. Semantic lane — exact cosine over normalized vectors after the
        // PostgreSQL eligibility set and active source facet are resolved.
        if request.enabled_lanes.contains(&LaneKind::Semantic)
            && let Some(semantic) = &request.terms.semantic
        {
            let semantic_ranked: Vec<Uuid> = sqlx::query_scalar(
                "SELECT smu.entity_id \
                 FROM semantic_memory_units smu \
                 JOIN semantic_memory_embeddings sme ON sme.unit_id = smu.unit_id \
                 JOIN current_state_facets csf \
                   ON csf.entity_id = smu.entity_id \
                  AND csf.space_id = smu.space_id \
                  AND csf.profile_namespace = smu.profile_namespace \
                  AND csf.facet = smu.source_facet \
                  AND csf.set_seq = smu.source_set_seq \
                 JOIN events e \
                   ON e.ledger_sequence = smu.source_set_seq \
                  AND e.event_type = 'entity_state_facet_set' \
                  AND e.entity_id = smu.entity_id \
                  AND e.space_id = smu.space_id \
                  AND e.profile_namespace = smu.profile_namespace \
                  AND e.payload->>'facet' = smu.source_facet \
                 WHERE smu.space_id = $1 \
                   AND smu.profile_namespace = ANY($2) \
                   AND smu.entity_id = ANY($3) \
                   AND smu.projector_version = $4 \
                   AND smu.memory_unit_policy = $5 \
                   AND sme.model_provider = $6 \
                   AND sme.model_name = $7 \
                   AND sme.model_revision = $8 \
                   AND sme.dimension = $9 \
                   AND cardinality(sme.embedding) = $9 \
                   AND sme.normalized \
                   AND sme.input_digest = smu.input_digest \
                 GROUP BY smu.entity_id \
                 ORDER BY MAX(( \
                     SELECT SUM(pair.unit_value::double precision * \
                                pair.query_value::double precision) \
                     FROM unnest(sme.embedding, $10::real[]) \
                       AS pair(unit_value, query_value) \
                 )) DESC, smu.entity_id ASC",
            )
            .bind(space)
            .bind(&profiles)
            .bind(&eligible_ids)
            .bind(&semantic.projector_version)
            .bind(&semantic.memory_unit_policy)
            .bind(&semantic.model_provider)
            .bind(&semantic.model_name)
            .bind(&semantic.model_revision)
            .bind(semantic.query_vector.len() as i32)
            .bind(&semantic.query_vector)
            .fetch_all(&self.pool)
            .await?;
            rankings.push(LaneRanking {
                lane: LaneKind::Semantic,
                rankings: semantic_ranked
                    .into_iter()
                    .map(EntityId::from_uuid)
                    .collect(),
            });
        }

        // 6e. External lane — validate, drop stale, stable dedup, ∩ eligible.
        if request.enabled_lanes.contains(&LaneKind::External) {
            let mut ext_order: Vec<Uuid> = Vec::new();
            for ec in external_candidates {
                validate_external_candidate(ec, true)?;
                if ec.is_stale() || ec.projected_watermark < wm.canonical {
                    continue;
                }
                let uid = ec.entity_id.as_uuid();
                if !eligible.contains_key(&uid) {
                    continue;
                }
                if let Some(existing) = ext_watermarks.get_mut(&uid) {
                    *existing = (*existing).min(ec.projected_watermark);
                } else {
                    ext_order.push(uid);
                    ext_watermarks.insert(uid, ec.projected_watermark);
                }
            }
            rankings.push(LaneRanking {
                lane: LaneKind::External,
                rankings: ext_order.into_iter().map(EntityId::from_uuid).collect(),
            });
        }

        // 6f. Graph lane — directed BFS from eligible starts.
        //
        // Starts are never returned solely for depth 0. Both endpoints must
        // be in the pre-resolved eligible set. Each frontier query is
        // bounded by the remaining edge budget plus one. Edges are
        // revalidated against open `relation_lifecycle_history` rows.
        if request.enabled_lanes.contains(&LaneKind::Graph) {
            let max_depth = request.budget.max_graph_depth;
            let max_nodes = request.budget.max_graph_nodes as usize;
            let max_edges = request.budget.max_graph_edges as usize;
            let mut starts: Vec<Uuid> = Vec::new();
            let mut visited: HashSet<Uuid> = HashSet::new();
            let mut traversal_paths: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
            for gs in &request.terms.graph_starts {
                let u = gs.as_uuid();
                if !eligible.contains_key(&u) || visited.contains(&u) {
                    continue;
                }
                if visited.len() == max_nodes {
                    graph_truncated = true;
                    push_reason(&mut graph_truncation_reasons, "max_graph_nodes");
                    continue;
                }
                visited.insert(u);
                starts.push(u);
                traversal_paths.insert(u, vec![u]);
            }

            let mut edge_count: usize = 0;
            let mut frontier: Vec<Uuid> = starts.clone();
            let mut graph_order: Vec<Uuid> = Vec::new();

            for depth in 1..=max_depth {
                if frontier.is_empty() {
                    break;
                }
                let remaining_edges = max_edges.saturating_sub(edge_count);

                // Query with remaining + 1 to detect truncation.
                let query_limit = (remaining_edges + 1) as i64;
                let edges: Vec<GraphEdge> = sqlx::query_as(
                    "SELECT ar.subject_id, ar.object_id \
                     FROM unnest($3::uuid[]) WITH ORDINALITY \
                       AS frontier(subject_id, ordinal) \
                     JOIN active_relations ar \
                       ON ar.subject_id = frontier.subject_id \
                     JOIN relation_lifecycle_history rlh ON \
                       rlh.relation_id = ar.relation_id AND \
                       rlh.space_id = ar.space_id AND \
                       rlh.profile_namespace = ar.profile_namespace AND \
                       rlh.subject_id = ar.subject_id AND \
                       rlh.predicate = ar.predicate AND \
                       rlh.object_id = ar.object_id AND \
                       rlh.object_space_id = ar.object_space_id AND \
                       rlh.object_profile_namespace = ar.object_profile_namespace AND \
                       rlh.valid_to_seq IS NULL \
                     WHERE ar.space_id = $1 \
                       AND ar.profile_namespace = ANY($2) \
                       AND ar.object_space_id = $1 \
                       AND ar.object_profile_namespace = ANY($2) \
                       AND ar.object_id = ANY($4) \
                     ORDER BY frontier.ordinal, ar.predicate, ar.object_id, \
                              ar.relation_id \
                     LIMIT $5",
                )
                .bind(space)
                .bind(&profiles)
                .bind(&frontier)
                .bind(&eligible_ids)
                .bind(query_limit)
                .fetch_all(&self.pool)
                .await?;

                let hit_edge_limit = edges.len() > remaining_edges;
                if hit_edge_limit {
                    graph_truncated = true;
                    push_reason(&mut graph_truncation_reasons, "max_graph_edges");
                }
                let work = &edges[..remaining_edges.min(edges.len())];
                edge_count += work.len();

                let mut next_frontier: Vec<Uuid> = Vec::new();
                let mut hit_node_limit = false;
                for edge in work {
                    let obj = edge.object_id;
                    if visited.contains(&obj) {
                        continue;
                    }
                    if visited.len() == max_nodes {
                        graph_truncated = true;
                        hit_node_limit = true;
                        push_reason(&mut graph_truncation_reasons, "max_graph_nodes");
                        break;
                    }
                    visited.insert(obj);

                    // Build deterministic shortest path.
                    let mut path = traversal_paths
                        .get(&edge.subject_id)
                        .cloned()
                        .unwrap_or_else(|| vec![edge.subject_id]);
                    path.push(obj);

                    traversal_paths.insert(obj, path.clone());
                    graph_discoveries.insert(obj, (depth, path));
                    graph_order.push(obj);
                    next_frontier.push(obj);
                }
                frontier = next_frontier;

                if hit_edge_limit || hit_node_limit {
                    break;
                }

                if depth == max_depth && !frontier.is_empty() {
                    let visited_ids: Vec<Uuid> = visited.iter().copied().collect();
                    let has_deeper_result: Option<i32> = sqlx::query_scalar(
                        "SELECT 1 \
                         FROM unnest($3::uuid[]) WITH ORDINALITY \
                           AS frontier(subject_id, ordinal) \
                         JOIN active_relations ar \
                           ON ar.subject_id = frontier.subject_id \
                         JOIN relation_lifecycle_history rlh ON \
                           rlh.relation_id = ar.relation_id AND \
                           rlh.space_id = ar.space_id AND \
                           rlh.profile_namespace = ar.profile_namespace AND \
                           rlh.subject_id = ar.subject_id AND \
                           rlh.predicate = ar.predicate AND \
                           rlh.object_id = ar.object_id AND \
                           rlh.object_space_id = ar.object_space_id AND \
                           rlh.object_profile_namespace = ar.object_profile_namespace AND \
                           rlh.valid_to_seq IS NULL \
                         WHERE ar.space_id = $1 \
                           AND ar.profile_namespace = ANY($2) \
                           AND ar.object_space_id = $1 \
                           AND ar.object_profile_namespace = ANY($2) \
                           AND ar.object_id = ANY($4) \
                           AND NOT (ar.object_id = ANY($5)) \
                         ORDER BY frontier.ordinal, ar.predicate, ar.object_id, \
                                  ar.relation_id \
                         LIMIT 1",
                    )
                    .bind(space)
                    .bind(&profiles)
                    .bind(&frontier)
                    .bind(&eligible_ids)
                    .bind(&visited_ids)
                    .fetch_optional(&self.pool)
                    .await?;
                    if has_deeper_result.is_some() {
                        graph_truncated = true;
                        push_reason(&mut graph_truncation_reasons, "max_graph_depth");
                    }
                }
            }

            // BFS discovery order is shortest-depth first and preserves start
            // request order plus the canonical edge ordering above.
            rankings.push(LaneRanking {
                lane: LaneKind::Graph,
                rankings: graph_order.into_iter().map(EntityId::from_uuid).collect(),
            });
        }

        // ---- 7. Fuse ------------------------------------------------------
        let policy = FusionPolicy::default();
        let fused = fuse_rankings(&policy, &rankings)?;

        // ---- 8. Final intersect -------------------------------------------
        let fused: Vec<_> = fused
            .into_iter()
            .filter(|f| eligible.contains_key(&f.entity_id.as_uuid()))
            .collect();

        // ---- 9. Build results with per-entity watermarks ------------------
        let mut results: Vec<QueryResult> = Vec::new();
        let mut truncated = false;
        let mut truncation_reasons: Vec<String> = Vec::new();

        for f in &fused {
            if results.len() >= request.budget.max_results as usize {
                truncated = true;
                truncation_reasons.push("max_results".into());
                break;
            }

            let e = eligible.get(&f.entity_id.as_uuid()).expect("revalidated");

            // Compute combined projected boundary from matched lanes.
            let mut proj_bounds: Vec<i64> = Vec::new();
            for lane in &f.matched_lanes {
                match lane {
                    LaneKind::Exact => proj_bounds.push(wm.wm_entities),
                    LaneKind::Tag => proj_bounds.push(wm.wm_facets),
                    LaneKind::Fts => proj_bounds.push(wm.wm_search),
                    LaneKind::Semantic => proj_bounds.push(wm.wm_semantic),
                    LaneKind::External => {
                        if let Some(&ext_wm) = ext_watermarks.get(&f.entity_id.as_uuid()) {
                            proj_bounds.push(ext_wm);
                        }
                    }
                    LaneKind::Graph => proj_bounds.push(wm.wm_relations),
                }
            }
            let combined_projected = proj_bounds.into_iter().min().unwrap_or(0);

            let watermarks = WatermarkEvidence {
                canonical_ledger_seq: wm.canonical,
                projected_ledger_seq: combined_projected,
                is_stale: combined_projected < wm.canonical,
            };

            let minimal = MinimalExplanation {
                matched_lanes: f.matched_lanes.clone(),
                source_identity: e.source_identity.clone(),
                source_revision: e.source_revision.clone(),
                authority_method: e.authority_method.clone(),
                profile: e.profile.clone(),
                watermarks,
            };

            let detailed = if request.explanation == ExplanationLevel::Detailed {
                let paths: Vec<GraphPathEvidence> = graph_discoveries
                    .get(&f.entity_id.as_uuid())
                    .map(|(depth, path)| {
                        vec![GraphPathEvidence {
                            path: path.iter().map(|u| EntityId::from_uuid(*u)).collect(),
                            depth: *depth,
                        }]
                    })
                    .unwrap_or_default();

                Some(DetailedExplanation {
                    minimal: minimal.clone(),
                    lane_ranks: f
                        .per_lane
                        .iter()
                        .map(|c| LaneRankEvidence {
                            lane: c.lane,
                            rank: c.rank,
                            contribution_micros: c.contribution_micros,
                        })
                        .collect(),
                    score_micros: f.score_micros,
                    fusion_policy_version: policy.version().to_string(),
                    graph_paths: paths,
                })
            } else {
                None
            };

            results.push(QueryResult {
                entity_id: f.entity_id,
                label: e.label.clone(),
                scope_id: ScopeId::from_uuid(e.scope_id),
                profile: ProfileNamespace::new(&e.profile)
                    .map_err(|err| StorageError::Validation(err.to_string()))?,
                matched_lanes: f.matched_lanes.clone(),
                score_micros: f.score_micros,
                minimal_explanation: minimal,
                detailed_explanation: detailed,
                semantic_policy: if f.matched_lanes.contains(&LaneKind::Semantic) {
                    request
                        .terms
                        .semantic
                        .as_ref()
                        .map(|semantic| SemanticPolicyEvidence {
                            model_provider: semantic.model_provider.clone(),
                            model_name: semantic.model_name.clone(),
                            model_revision: semantic.model_revision.clone(),
                            projector_version: semantic.projector_version.clone(),
                            memory_unit_policy: semantic.memory_unit_policy.clone(),
                            entity_aggregation_policy: semantic.entity_aggregation_policy.clone(),
                            coverage_policy: semantic.coverage_policy.clone(),
                            projected_ledger_seq: wm.wm_semantic,
                        })
                } else {
                    None
                },
            });
        }

        // Merge graph truncation.
        truncated |= graph_truncated;
        for r in &graph_truncation_reasons {
            if !truncation_reasons.contains(r) {
                truncation_reasons.push(r.clone());
            }
        }

        // ---- 11. Explanation byte budget ----------------------------------
        if request.explanation == ExplanationLevel::Detailed {
            let detailed: Vec<_> = results
                .iter()
                .filter_map(|result| result.detailed_explanation.as_ref())
                .collect();
            let size = serde_json::to_vec(&detailed)
                .map_err(|e| StorageError::Serialization(e.to_string()))?
                .len();
            if size > request.budget.max_explanation_bytes as usize {
                for r in &mut results {
                    r.detailed_explanation = None;
                }
                truncated = true;
                truncation_reasons.push("max_explanation_bytes".into());
            }
        }

        // ---- 12. Response -------------------------------------------------
        Ok(HybridQueryResponse {
            results,
            fusion_policy_version: policy.version().to_string(),
            applied_budget: request.budget.clone(),
            truncated,
            truncation_reasons,
            consistency: ConsistencyOutcome::Fast,
        })
    }
}

fn empty_response(request: &HybridQueryRequest) -> HybridQueryResponse {
    HybridQueryResponse {
        results: vec![],
        fusion_policy_version: FusionPolicy::default().version().to_string(),
        applied_budget: request.budget.clone(),
        truncated: false,
        truncation_reasons: vec![],
        consistency: ConsistencyOutcome::Fast,
    }
}

fn push_reason(reasons: &mut Vec<String>, reason: &'static str) {
    if !reasons.iter().any(|existing| existing == reason) {
        reasons.push(reason.into());
    }
}
