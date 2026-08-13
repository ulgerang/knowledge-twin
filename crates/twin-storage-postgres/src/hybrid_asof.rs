//! AsOf consistency mode: reconstruct results solely from canonical tables
//! at a historical boundary. Never reads `current_*` or `active_*` projections.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use twin_core::{EntityId, ProfileNamespace, ScopeId};
use twin_query::{
    ConsistencyOutcome, DetailedExplanation, ExplanationLevel, ExternalCandidate,
    FactPolicyEvidence, FusionPolicy, GraphPathEvidence, HybridQueryRequest, HybridQueryResponse,
    LaneKind, LaneRankEvidence, LaneRanking, MinimalExplanation, QueryBoundary, QueryResult,
    SemanticPolicyEvidence, WatermarkEvidence, fuse_rankings,
};

use crate::claim_projection::{EvidenceSliceInput, evidence_slice_id};
use crate::error::StorageError;
use crate::semantic_projection::semantic_query_projection_name;
use crate::store::PostgresStore;
use crate::typed_fact_projection::{
    FactInput, TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION, TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION,
    projected_typed_fact_id, typed_fact_generator_version,
};

#[derive(sqlx::FromRow)]
struct ScopeRow {
    scope_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct EntityReg {
    entity_id: Uuid,
    label: String,
    event_scope: Uuid,
    event_profile: String,
    source_identity: String,
    source_revision: String,
    provenance_method: String,
}

#[derive(sqlx::FromRow)]
struct FacetValue {
    entity_id: Uuid,
    value: serde_json::Value,
}

#[derive(sqlx::FromRow)]
struct GraphEdge {
    subject_id: Uuid,
    object_id: Uuid,
}
#[derive(sqlx::FromRow)]
struct FactCandidate {
    entity_id: Uuid,
    profile_namespace: String,
    pack_id: String,
    pack_version: String,
    fact_id: Vec<u8>,
    subject_value: serde_json::Value,
    object_value: serde_json::Value,
    role: Option<String>,
    fact_state: String,
    event_time_start: Option<time::OffsetDateTime>,
    event_time_end: Option<time::OffsetDateTime>,
    source_digest: Vec<u8>,
    excerpt_digest: Vec<u8>,
    source_text: String,
    byte_start: i32,
    byte_end: i32,
    slice_id: Vec<u8>,
    segmentation_version: String,
    segment_metadata: serde_json::Value,
    confidence: f64,
    fact_projected: i64,
    predicate: String,
    source_facet: String,
    source_set_seq: i64,
    source_identity: String,
    source_revision: String,
    turn_ordinal: i32,
    turn_role: String,
    derivation_kind: String,
    derivation_depth: i32,
    parent_fact_id: Option<Vec<u8>>,
    rule_id: Option<String>,
    projector_version: String,
    extraction_version: String,
    normalization_version: String,
    rule_set_version: String,
    generator_version: String,
    input_contract_version: String,
    output_contract_version: String,
    lens_contract_digest: Vec<u8>,
}

fn exact_typed_fact_identity(space: twin_core::SpaceId, row: &FactCandidate) -> bool {
    let Ok(profile) = ProfileNamespace::new(&row.profile_namespace) else {
        return false;
    };
    let (Ok(turn_ordinal), Ok(byte_start), Ok(byte_end), Ok(derivation_depth)) = (
        u32::try_from(row.turn_ordinal),
        u32::try_from(row.byte_start),
        u32::try_from(row.byte_end),
        u32::try_from(row.derivation_depth),
    ) else {
        return false;
    };
    if row.generator_version
        != typed_fact_generator_version(
            &row.projector_version,
            &row.extraction_version,
            &row.normalization_version,
            &row.rule_set_version,
        )
        || row.input_contract_version != TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION
        || row.output_contract_version != TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION
    {
        return false;
    }
    let Ok(fact_id): Result<[u8; 32], _> = row.fact_id.as_slice().try_into() else {
        return false;
    };
    let Ok(contract_digest): Result<[u8; 32], _> = row.lens_contract_digest.as_slice().try_into()
    else {
        return false;
    };
    let parent = match &row.parent_fact_id {
        Some(parent) => match parent.as_slice().try_into() {
            Ok(parent) => Some(parent),
            Err(_) => return false,
        },
        None => None,
    };
    let slice = EvidenceSliceInput {
        source_set_seq: row.source_set_seq,
        source_facet: row.source_facet.clone(),
        segmentation_version: row.segmentation_version.clone(),
        segment_metadata: row.segment_metadata.clone(),
        byte_start,
        byte_end,
    };
    if evidence_slice_id(space, &profile, EntityId::from_uuid(row.entity_id), &slice).as_slice()
        != row.slice_id.as_slice()
    {
        return false;
    }
    let fact = FactInput {
        subject: row.subject_value.clone(),
        predicate: row.predicate.clone(),
        object: row.object_value.clone(),
        role: row.role.clone(),
        state: row.fact_state.clone(),
        event_time_start: row.event_time_start,
        event_time_end: row.event_time_end,
        turn_ordinal,
        turn_role: row.turn_role.clone(),
        byte_start,
        byte_end,
        confidence: row.confidence,
    };
    projected_typed_fact_id(
        space,
        &profile,
        EntityId::from_uuid(row.entity_id),
        &row.pack_id,
        &row.pack_version,
        &row.source_facet,
        row.source_set_seq,
        &row.projector_version,
        &row.extraction_version,
        &row.normalization_version,
        &row.rule_set_version,
        contract_digest,
        &fact,
        &row.derivation_kind,
        derivation_depth,
        parent.as_ref(),
        row.rule_id.as_deref(),
    ) == fact_id
}

struct Eligible {
    label: String,
    scope_id: Uuid,
    profile: String,
    source_identity: String,
    source_revision: String,
    authority_method: String,
}

pub(crate) async fn execute_asof_inner(
    store: &PostgresStore,
    request: &HybridQueryRequest,
    external_candidates: &[ExternalCandidate],
    boundary: &QueryBoundary,
) -> Result<HybridQueryResponse, StorageError> {
    // Reject External in AsOf — no historical-boundary proof.
    if request.enabled_lanes.contains(&LaneKind::External) || !external_candidates.is_empty() {
        return Err(StorageError::UnsupportedLane(
            "External lane is not supported in AsOf mode".into(),
        ));
    }

    let pool = &store.pool;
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

    // ---- Resolve boundary ledger ----
    let boundary_ledger: i64 = match boundary {
        QueryBoundary::LedgerSequence { ledger } => {
            let max_ledger: i64 =
                sqlx::query_scalar("SELECT COALESCE(MAX(ledger_sequence), 0) FROM events")
                    .fetch_one(pool)
                    .await?;
            if *ledger > max_ledger {
                return Err(StorageError::NotFound(format!(
                    "ledger sequence {ledger} exceeds max event {max_ledger}"
                )));
            }
            *ledger
        }
        QueryBoundary::SourceRevision {
            source_identity,
            source_revision,
        } => {
            let resolved: Option<i64> =
                sqlx::query_scalar(
                    "SELECT MAX(e.ledger_sequence) FROM events e \
                     JOIN sources s ON e.source_id = s.id \
                     JOIN source_revisions sr ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
                     WHERE s.identity = $1 AND sr.revision = $2 \
                       AND e.space_id = $3 AND e.profile_namespace = ANY($4)",
                )
                .bind(source_identity)
                .bind(source_revision)
                .bind(space)
                .bind(&profiles)
                .fetch_one(pool)
                .await?;
            resolved.ok_or_else(|| {
                StorageError::NotFound(format!(
                    "no events for source '{source_identity}' revision '{source_revision}'"
                ))
            })?
        }
    };

    // ---- Resolve allowed scopes from containment_history ----
    let allowed_scopes: Vec<Uuid> = if request.filters.recursive_scopes {
        sqlx::query_scalar(
            "WITH RECURSIVE allowed_tree AS ( \
               SELECT scope_id, ARRAY[scope_id]::uuid[] AS path \
               FROM containment_history \
               WHERE scope_id = ANY($1) AND space_id = $2 AND profile_namespace = ANY($3) \
                 AND valid_from_seq <= $4 AND (valid_to_seq IS NULL OR valid_to_seq > $4) \
               UNION ALL \
               SELECT ch.scope_id, at.path || ch.scope_id \
               FROM containment_history ch \
               JOIN allowed_tree at ON ch.parent_scope_id = at.scope_id \
               WHERE ch.space_id = $2 AND ch.profile_namespace = ANY($3) \
                 AND ch.valid_from_seq <= $4 AND (ch.valid_to_seq IS NULL OR ch.valid_to_seq > $4) \
                 AND NOT (ch.scope_id = ANY(at.path)) \
             ) SELECT DISTINCT scope_id FROM allowed_tree",
        )
        .bind(&roots)
        .bind(space)
        .bind(&profiles)
        .bind(boundary_ledger)
        .fetch_all(pool)
        .await?
    } else {
        let rows: Vec<ScopeRow> = sqlx::query_as(
            "SELECT scope_id FROM containment_history \
             WHERE scope_id = ANY($1) AND space_id = $2 AND profile_namespace = ANY($3) \
               AND valid_from_seq <= $4 AND (valid_to_seq IS NULL OR valid_to_seq > $4)",
        )
        .bind(&roots)
        .bind(space)
        .bind(&profiles)
        .bind(boundary_ledger)
        .fetch_all(pool)
        .await?;
        rows.into_iter().map(|r| r.scope_id).collect()
    };

    if allowed_scopes.is_empty() {
        return Ok(asof_empty(request, boundary_ledger));
    }

    // ---- Eligible entities from canonical events at boundary ----
    let registrations: Vec<EntityReg> = sqlx::query_as(
        "SELECT DISTINCT ON (e.entity_id) \
            e.entity_id, e.payload->>'label' AS label, e.scope_id AS event_scope, \
            e.profile_namespace AS event_profile, \
            s.identity AS source_identity, sr.revision AS source_revision, \
            p.method AS provenance_method \
         FROM events e \
         JOIN sources s ON e.source_id = s.id \
         JOIN source_revisions sr ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
         JOIN provenance p ON e.provenance_id = p.id \
         WHERE e.event_type = 'entity_registered' AND e.space_id = $1 \
           AND e.profile_namespace = ANY($2) AND e.entity_id IS NOT NULL \
           AND e.ledger_sequence <= $3 \
         ORDER BY e.entity_id, e.ledger_sequence DESC",
    )
    .bind(space)
    .bind(&profiles)
    .bind(boundary_ledger)
    .fetch_all(pool)
    .await?;

    let allowed_set: HashSet<Uuid> = allowed_scopes.iter().copied().collect();
    let mut eligible: HashMap<Uuid, Eligible> = HashMap::new();
    for reg in &registrations {
        if allowed_set.contains(&reg.event_scope) {
            eligible.insert(
                reg.entity_id,
                Eligible {
                    label: reg.label.clone(),
                    scope_id: reg.event_scope,
                    profile: reg.event_profile.clone(),
                    source_identity: reg.source_identity.clone(),
                    source_revision: reg.source_revision.clone(),
                    authority_method: reg.provenance_method.clone(),
                },
            );
        }
    }

    if eligible.is_empty() {
        return Ok(asof_empty(request, boundary_ledger));
    }

    let eligible_ids: Vec<Uuid> = eligible.keys().copied().collect();

    // ---- Type constraints (AND; latest facet at boundary) ----
    for tc in &request.filters.type_constraints {
        let facets: Vec<FacetValue> = sqlx::query_as(
            "SELECT DISTINCT ON (e.entity_id, e.payload->>'facet') \
                e.entity_id, e.payload->'value' AS value \
             FROM events e \
             WHERE e.event_type = 'entity_state_facet_set' AND e.space_id = $1 \
               AND e.profile_namespace = ANY($2) AND e.entity_id = ANY($3) \
               AND e.payload->>'facet' = $4 AND e.ledger_sequence <= $5 \
             ORDER BY e.entity_id, e.payload->>'facet', e.ledger_sequence DESC",
        )
        .bind(space)
        .bind(&profiles)
        .bind(&eligible_ids)
        .bind(&tc.facet)
        .bind(boundary_ledger)
        .fetch_all(pool)
        .await?;
        let pass: HashSet<Uuid> = facets
            .into_iter()
            .filter(|fv| tc.allowed_values.contains(&fv.value))
            .map(|fv| fv.entity_id)
            .collect();
        eligible.retain(|id, _| pass.contains(id));
    }

    // ---- Canonical assertions filter ----
    if request.filters.canonical_assertions_only {
        let canonical_ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT subject_id FROM assertion_lifecycle_history \
             WHERE subject_id = ANY($1) AND space_id = $2 AND profile_namespace = ANY($3) \
               AND lifecycle = 'canonical' AND valid_from_seq <= $4 \
               AND (valid_to_seq IS NULL OR valid_to_seq > $4)",
        )
        .bind(&eligible_ids)
        .bind(space)
        .bind(&profiles)
        .bind(boundary_ledger)
        .fetch_all(pool)
        .await?;
        let pass: HashSet<Uuid> = canonical_ids.into_iter().collect();
        eligible.retain(|id, _| pass.contains(id));
    }

    if eligible.is_empty() {
        return Ok(asof_empty(request, boundary_ledger));
    }

    let eligible_ids: Vec<Uuid> = eligible.keys().copied().collect();
    let semantic_projected = if let Some(semantic) = &request.terms.semantic {
        let projection_name = semantic_query_projection_name(semantic);
        let projected: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MIN(COALESCE(pw.projected_ledger_seq, 0)), 0) \
             FROM unnest($1::text[]) AS req(profile_namespace) \
             LEFT JOIN projection_watermarks pw \
               ON pw.projection_name = $2 \
              AND pw.space_id = $3 \
              AND pw.profile_namespace = req.profile_namespace",
        )
        .bind(&profiles)
        .bind(projection_name)
        .bind(space)
        .fetch_one(pool)
        .await?;
        projected.min(boundary_ledger)
    } else {
        boundary_ledger
    };
    // ---- Build lane rankings ----
    let mut rankings: Vec<LaneRanking> = Vec::new();
    let mut fact_evidence: HashMap<Uuid, FactPolicyEvidence> = HashMap::new();
    let mut fact_candidates_truncated = false;

    // Exact
    if request.enabled_lanes.contains(&LaneKind::Exact) {
        let mut ranked: Vec<EntityId> = Vec::new();
        let mut seen: HashSet<Uuid> = HashSet::new();
        for eid in &request.terms.entity_ids {
            let u = eid.as_uuid();
            if eligible.contains_key(&u) && seen.insert(u) {
                ranked.push(*eid);
            }
        }
        rankings.push(LaneRanking {
            lane: LaneKind::Exact,
            rankings: ranked,
        });
    }

    // Tag
    if request.enabled_lanes.contains(&LaneKind::Tag) {
        let mut matches: HashMap<Uuid, u32> = HashMap::new();
        for fc in &request.terms.facet_constraints {
            let facets: Vec<FacetValue> = sqlx::query_as(
                "SELECT DISTINCT ON (e.entity_id, e.payload->>'facet') \
                    e.entity_id, e.payload->'value' AS value \
                 FROM events e \
                 WHERE e.event_type = 'entity_state_facet_set' AND e.space_id = $1 \
                   AND e.profile_namespace = ANY($2) AND e.entity_id = ANY($3) \
                   AND e.payload->>'facet' = $4 AND e.ledger_sequence <= $5 \
                 ORDER BY e.entity_id, e.payload->>'facet', e.ledger_sequence DESC",
            )
            .bind(space)
            .bind(&profiles)
            .bind(&eligible_ids)
            .bind(&fc.facet)
            .bind(boundary_ledger)
            .fetch_all(pool)
            .await?;
            for fv in facets {
                if fc.allowed_values.contains(&fv.value) {
                    *matches.entry(fv.entity_id).or_insert(0) += 1;
                }
            }
        }
        let mut ranked: Vec<Uuid> = matches.keys().copied().collect();
        ranked.sort_by(|a, b| matches[b].cmp(&matches[a]).then_with(|| a.cmp(b)));
        rankings.push(LaneRanking {
            lane: LaneKind::Tag,
            rankings: ranked.into_iter().map(EntityId::from_uuid).collect(),
        });
    }

    // FTS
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
             ), \
             latest_facets AS ( \
               SELECT DISTINCT ON (e.entity_id, e.payload->>'facet') \
                 e.entity_id, e.payload->>'facet' AS facet, e.payload->>'value' AS value \
               FROM events e \
               WHERE e.event_type = 'entity_state_facet_set' AND e.space_id = $2 \
                 AND e.profile_namespace = ANY($3) AND e.entity_id = ANY($4) \
                 AND e.ledger_sequence <= $5 \
               ORDER BY e.entity_id, e.payload->>'facet', e.ledger_sequence DESC \
             ), historical_docs AS ( \
               SELECT e.entity_id, e.payload->>'label' AS body \
               FROM events e WHERE e.event_type = 'entity_registered' AND e.space_id = $2 \
                 AND e.profile_namespace = ANY($3) AND e.entity_id = ANY($4) AND e.ledger_sequence <= $5 \
               UNION ALL \
               SELECT lf.entity_id, lf.facet || ' ' || lf.value AS body \
               FROM latest_facets lf \
               UNION ALL \
               SELECT alh.subject_id AS entity_id, alh.predicate || ' ' || alh.object_value::text AS body \
               FROM assertion_lifecycle_history alh WHERE alh.space_id = $2 \
                 AND alh.profile_namespace = ANY($3) AND alh.subject_id = ANY($4) \
                 AND alh.lifecycle IN ('candidate', 'canonical') \
                 AND alh.valid_from_seq <= $5 AND (alh.valid_to_seq IS NULL OR alh.valid_to_seq > $5) \
             ) \
             SELECT entity_id FROM historical_docs CROSS JOIN q \
             WHERE to_tsvector('simple', body) @@ q.query \
             GROUP BY entity_id \
             ORDER BY MAX(ts_rank_cd(to_tsvector('simple', body), q.query)) DESC, entity_id ASC",
        )
        .bind(text)
        .bind(space)
        .bind(&profiles)
        .bind(&eligible_ids)
        .bind(boundary_ledger)
        .fetch_all(pool)
        .await?;
        rankings.push(LaneRanking {
            lane: LaneKind::Fts,
            rankings: fts_ranked.into_iter().map(EntityId::from_uuid).collect(),
        });
    }

    // Semantic — exact scoring over historical units whose source facet event
    // is the latest canonical value for that facet at the requested boundary.
    if request.enabled_lanes.contains(&LaneKind::Semantic)
        && let Some(semantic) = &request.terms.semantic
    {
        let semantic_ranked: Vec<Uuid> = sqlx::query_scalar(
            "SELECT smu.entity_id \
             FROM semantic_memory_units smu \
             JOIN semantic_memory_embeddings sme ON sme.unit_id = smu.unit_id \
             JOIN events source_event \
               ON source_event.ledger_sequence = smu.source_set_seq \
              AND source_event.event_type = 'entity_state_facet_set' \
              AND source_event.entity_id = smu.entity_id \
              AND source_event.space_id = smu.space_id \
              AND source_event.profile_namespace = smu.profile_namespace \
              AND source_event.payload->>'facet' = smu.source_facet \
             WHERE smu.space_id = $1 \
               AND smu.profile_namespace = ANY($2) \
               AND smu.entity_id = ANY($3) \
               AND smu.source_set_seq <= $4 \
               AND smu.projector_version = $5 \
               AND smu.memory_unit_policy = $6 \
               AND sme.model_provider = $7 \
               AND sme.model_name = $8 \
               AND sme.model_revision = $9 \
               AND sme.dimension = $10 \
               AND cardinality(sme.embedding) = $10 \
               AND sme.normalized \
               AND sme.input_digest = smu.input_digest \
               AND NOT EXISTS ( \
                 SELECT 1 FROM events newer \
                 WHERE newer.event_type = 'entity_state_facet_set' \
                   AND newer.space_id = smu.space_id \
                   AND newer.profile_namespace = smu.profile_namespace \
                   AND newer.entity_id = smu.entity_id \
                   AND newer.payload->>'facet' = smu.source_facet \
                   AND newer.ledger_sequence > smu.source_set_seq \
                   AND newer.ledger_sequence <= $4 \
               ) \
             GROUP BY smu.entity_id \
             ORDER BY MAX(( \
                 SELECT SUM(pair.unit_value::double precision * \
                            pair.query_value::double precision) \
                 FROM unnest(sme.embedding, $11::real[]) \
                   AS pair(unit_value, query_value) \
             )) DESC, smu.entity_id ASC",
        )
        .bind(space)
        .bind(&profiles)
        .bind(&eligible_ids)
        .bind(boundary_ledger)
        .bind(&semantic.projector_version)
        .bind(&semantic.memory_unit_policy)
        .bind(&semantic.model_provider)
        .bind(&semantic.model_name)
        .bind(&semantic.model_revision)
        .bind(semantic.query_vector.len() as i32)
        .bind(&semantic.query_vector)
        .fetch_all(pool)
        .await?;
        rankings.push(LaneRanking {
            lane: LaneKind::Semantic,
            rankings: semantic_ranked
                .into_iter()
                .map(EntityId::from_uuid)
                .collect(),
        });
    }

    // Historical fact evidence uses only facts whose source facet is the
    // latest event for that facet at the resolved boundary.
    if request.enabled_lanes.contains(&LaneKind::Fact)
        && let Some(fact) = &request.terms.fact
    {
        let fact_generator = crate::typed_fact_projection::typed_fact_generator_version(
            &fact.projector_version,
            &fact.extraction_version,
            &fact.normalization_version,
            &fact.rule_set_version,
        );
        let mut rows: Vec<FactCandidate> = sqlx::query_as(
            "SELECT tf.entity_id, tf.profile_namespace, source_event.pack_id, source_event.pack_version, tf.fact_id, tf.subject_value, tf.object_value, tf.role, tf.fact_state, tf.event_time_start, tf.event_time_end, tf.source_digest, tf.excerpt_digest, source_event.payload->>'value' AS source_text, tf.byte_start, tf.byte_end, es.slice_id, es.segmentation_version, es.segment_metadata, tf.confidence, COALESCE((SELECT pw.projected_ledger_seq FROM lens_projection_runs lpr JOIN lens_projection_run_readiness readiness ON readiness.run_id=lpr.run_id AND readiness.ready JOIN lens_projection_coverage lpc ON lpc.run_id=lpr.run_id AND lpc.source_set_seq=tf.source_set_seq JOIN typed_fact_source_membership member ON member.run_id=lpc.run_id AND member.source_set_seq=lpc.source_set_seq AND member.claim_id=tf.fact_id JOIN projection_watermarks pw ON pw.projection_name=('lens:' || encode(lpr.run_id,'hex')) AND pw.space_id=lpr.space_id AND pw.profile_namespace=lpr.profile_namespace WHERE lpr.space_id=tf.space_id AND lpr.profile_namespace=tf.profile_namespace AND lpr.pack_id=source_event.pack_id AND lpr.pack_version=source_event.pack_version AND lpr.lens_contract_digest=tf.lens_contract_digest AND lpr.lens_id=$18 AND lpr.lens_version=$19 AND lpr.generator_version=$17 AND lpr.input_contract_version=$20 AND lpr.output_contract_version=$21 ORDER BY lpr.canonical_boundary_seq DESC,lpr.run_id ASC LIMIT 1),0) AS fact_projected, tf.predicate, tf.source_facet, tf.source_set_seq, fact_source.identity AS source_identity, fact_revision.revision AS source_revision, tf.turn_ordinal, tf.turn_role, tf.derivation_kind, tf.derivation_depth, tf.parent_fact_id, tf.rule_id, tf.projector_version, tf.extraction_version, tf.normalization_version, tf.rule_set_version, typed_claim.generator_version, typed_claim.input_contract_version, typed_claim.output_contract_version, tf.lens_contract_digest \
             FROM typed_facts tf JOIN claims typed_claim ON typed_claim.claim_id=tf.fact_id AND typed_claim.lens_id=$18 AND typed_claim.lens_version=$19 AND typed_claim.generator_version=$17 AND typed_claim.input_contract_version=$20 AND typed_claim.output_contract_version=$21 AND typed_claim.derivation_metadata @> jsonb_build_object('typed_fact_compatibility',true) \
             JOIN events source_event ON source_event.ledger_sequence=tf.source_set_seq AND source_event.space_id=tf.space_id AND source_event.profile_namespace=tf.profile_namespace AND source_event.entity_id=tf.entity_id AND source_event.event_type='entity_state_facet_set' AND source_event.payload->>'facet'=tf.source_facet AND jsonb_typeof(source_event.payload->'value')='string' \
             JOIN claim_evidence_links cel ON cel.claim_id=tf.fact_id \
             JOIN evidence_slices es ON es.slice_id=cel.slice_id AND es.space_id=tf.space_id AND es.profile_namespace=tf.profile_namespace AND es.entity_id=tf.entity_id AND es.source_facet=tf.source_facet AND es.source_set_seq=tf.source_set_seq AND es.segmentation_version=$22 AND es.segment_metadata=jsonb_build_object('turn_ordinal',tf.turn_ordinal,'turn_role',tf.turn_role) AND es.byte_start=tf.byte_start AND es.byte_end=tf.byte_end AND es.source_digest=tf.source_digest AND es.excerpt_digest=tf.excerpt_digest AND es.projected_ledger_seq <= $4 \
             JOIN sources fact_source ON fact_source.id=source_event.source_id \
             JOIN source_revisions fact_revision ON fact_revision.id=source_event.source_revision_id AND fact_revision.source_id=source_event.source_id \
             WHERE tf.space_id=$1 AND tf.profile_namespace=ANY($2) AND tf.entity_id=ANY($3) AND tf.source_set_seq <= $4 AND tf.projected_ledger_seq <= $4 AND tf.predicate=$5 AND ($6::jsonb IS NULL OR tf.subject_value=$6) AND ($7::jsonb IS NULL OR tf.object_value=$7) AND ($8::text IS NULL OR tf.role=$8) AND ($9::text IS NULL OR tf.fact_state=$9) AND tf.derivation_depth <= $10 AND tf.projector_version=$11 AND tf.extraction_version=$12 AND tf.normalization_version=$13 AND tf.rule_set_version=$14 AND ($15::timestamptz IS NULL OR COALESCE(tf.event_time_end, 'infinity'::timestamptz) > $15) AND ($16::timestamptz IS NULL OR COALESCE(tf.event_time_start, '-infinity'::timestamptz) < $16) AND (SELECT COUNT(*) FROM claim_evidence_links exact_links WHERE exact_links.claim_id=tf.fact_id)=1 AND NOT EXISTS (SELECT 1 FROM events newer WHERE newer.event_type='entity_state_facet_set' AND newer.space_id=tf.space_id AND newer.profile_namespace=tf.profile_namespace AND newer.entity_id=tf.entity_id AND newer.payload->>'facet'=tf.source_facet AND newer.ledger_sequence > tf.source_set_seq AND newer.ledger_sequence <= $4) ORDER BY tf.derivation_depth ASC, tf.confidence DESC, tf.fact_id ASC LIMIT $23",
        ).bind(space).bind(&profiles).bind(&eligible_ids).bind(boundary_ledger).bind(&fact.predicate).bind(&fact.subject).bind(&fact.object).bind(&fact.role).bind(&fact.state).bind(fact.max_derivation_depth as i32).bind(&fact.projector_version).bind(&fact.extraction_version).bind(&fact.normalization_version).bind(&fact.rule_set_version).bind(fact.event_time_start).bind(fact.event_time_end).bind(&fact_generator).bind(crate::typed_fact_projection::TYPED_FACT_COMPAT_LENS_ID).bind(crate::typed_fact_projection::TYPED_FACT_COMPAT_LENS_VERSION).bind(crate::typed_fact_projection::TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION).bind(crate::typed_fact_projection::TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION).bind(crate::typed_fact_projection::TYPED_FACT_SEGMENTATION_VERSION).bind(i64::from(request.budget.max_candidates) + 1).fetch_all(pool).await?;
        let candidate_budget = request.budget.max_candidates as usize;
        if rows.len() > candidate_budget {
            rows.truncate(candidate_budget);
            fact_candidates_truncated = true;
        }
        let mut ranked = Vec::new();
        let mut seen = HashSet::new();
        for row in rows {
            let source: [u8; 32] = Sha256::digest(row.source_text.as_bytes()).into();
            let excerpt = row
                .source_text
                .get(row.byte_start as usize..row.byte_end as usize)
                .map(|s| Sha256::digest(s.as_bytes()).to_vec());
            if exact_typed_fact_identity(request.filters.target_space, &row)
                && row.source_digest == source
                && excerpt.as_ref().is_some_and(|d| d == &row.excerpt_digest)
                && eligible.contains_key(&row.entity_id)
                && seen.insert(row.entity_id)
            {
                fact_evidence.insert(
                    row.entity_id,
                    FactPolicyEvidence {
                        evidence_authority: "candidate_projection".into(),
                        predicate: row.predicate,
                        source_facet: row.source_facet,
                        source_set_seq: row.source_set_seq,
                        source_identity: row.source_identity,
                        source_revision: row.source_revision,
                        source_digest: hex::encode(row.source_digest),
                        turn_ordinal: row.turn_ordinal as u32,
                        turn_role: row.turn_role,
                        byte_start: row.byte_start as u32,
                        byte_end: row.byte_end as u32,
                        excerpt_digest: hex::encode(row.excerpt_digest),
                        confidence: row.confidence,
                        derivation_kind: row.derivation_kind,
                        derivation_depth: row.derivation_depth as u32,
                        parent_fact_id: row.parent_fact_id.map(hex::encode),
                        rule_id: row.rule_id,
                        projector_version: row.projector_version,
                        extraction_version: row.extraction_version,
                        normalization_version: row.normalization_version,
                        rule_set_version: row.rule_set_version,
                        lens_contract_digest: hex::encode(row.lens_contract_digest),
                        projected_ledger_seq: row.fact_projected.min(boundary_ledger),
                    },
                );
                ranked.push(EntityId::from_uuid(row.entity_id));
            }
        }
        rankings.push(LaneRanking {
            lane: LaneKind::Fact,
            rankings: ranked,
        });
    }

    // Graph — BFS from canonical relation_lifecycle_history at boundary
    let mut graph_discoveries: HashMap<Uuid, (u32, Vec<Uuid>)> = HashMap::new();
    let mut graph_truncated = false;
    let mut graph_reasons: Vec<String> = Vec::new();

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
                push_reason(&mut graph_reasons, "max_graph_nodes");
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
            let remaining = max_edges.saturating_sub(edge_count);

            let edges: Vec<GraphEdge> = sqlx::query_as(
                "SELECT rlh.subject_id, rlh.object_id \
                 FROM unnest($3::uuid[]) WITH ORDINALITY \
                   AS frontier(subject_id, ordinal) \
                 JOIN relation_lifecycle_history rlh \
                   ON rlh.subject_id = frontier.subject_id \
                 WHERE rlh.space_id = $1 AND rlh.profile_namespace = ANY($2) \
                   AND rlh.object_space_id = $1 \
                   AND rlh.object_profile_namespace = ANY($2) \
                   AND rlh.object_id = ANY($4) \
                   AND rlh.valid_from_seq <= $5 AND (rlh.valid_to_seq IS NULL OR rlh.valid_to_seq > $5) \
                 ORDER BY frontier.ordinal, rlh.predicate, rlh.object_id, rlh.relation_id \
                 LIMIT $6",
            )
            .bind(space)
            .bind(&profiles)
            .bind(&frontier)
            .bind(&eligible_ids)
            .bind(boundary_ledger)
            .bind((remaining + 1) as i64)
            .fetch_all(pool)
            .await?;

            let hit_limit = edges.len() > remaining;
            if hit_limit {
                graph_truncated = true;
                push_reason(&mut graph_reasons, "max_graph_edges");
            }
            let work = &edges[..remaining.min(edges.len())];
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
                    push_reason(&mut graph_reasons, "max_graph_nodes");
                    break;
                }
                visited.insert(obj);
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

            if hit_limit || hit_node_limit {
                break;
            }

            if depth == max_depth && !frontier.is_empty() {
                let visited_ids: Vec<Uuid> = visited.iter().copied().collect();
                let has_deeper_result: Option<i32> = sqlx::query_scalar(
                    "SELECT 1 \
                     FROM unnest($3::uuid[]) WITH ORDINALITY \
                       AS frontier(subject_id, ordinal) \
                     JOIN relation_lifecycle_history rlh \
                       ON rlh.subject_id = frontier.subject_id \
                     WHERE rlh.space_id = $1 AND rlh.profile_namespace = ANY($2) \
                       AND rlh.object_space_id = $1 \
                       AND rlh.object_profile_namespace = ANY($2) \
                       AND rlh.object_id = ANY($4) \
                       AND rlh.valid_from_seq <= $5 \
                       AND (rlh.valid_to_seq IS NULL OR rlh.valid_to_seq > $5) \
                       AND NOT (rlh.object_id = ANY($6)) \
                     ORDER BY frontier.ordinal, rlh.predicate, rlh.object_id, rlh.relation_id \
                     LIMIT 1",
                )
                .bind(space)
                .bind(&profiles)
                .bind(&frontier)
                .bind(&eligible_ids)
                .bind(boundary_ledger)
                .bind(&visited_ids)
                .fetch_optional(pool)
                .await?;
                if has_deeper_result.is_some() {
                    graph_truncated = true;
                    push_reason(&mut graph_reasons, "max_graph_depth");
                }
            }
        }

        rankings.push(LaneRanking {
            lane: LaneKind::Graph,
            rankings: graph_order.into_iter().map(EntityId::from_uuid).collect(),
        });
    }

    // ---- Fuse ----
    let policy = FusionPolicy::default();
    let fused = fuse_rankings(&policy, &rankings)?;

    let fused: Vec<_> = fused
        .into_iter()
        .filter(|f| eligible.contains_key(&f.entity_id.as_uuid()))
        .collect();

    // ---- Build results ----
    let mut results: Vec<QueryResult> = Vec::new();
    let mut truncated = fact_candidates_truncated;
    let mut truncation_reasons: Vec<String> = Vec::new();
    if fact_candidates_truncated {
        truncation_reasons.push("max_candidates".into());
    }

    for f in &fused {
        if results.len() >= request.budget.max_results as usize {
            truncated = true;
            truncation_reasons.push("max_results".into());
            break;
        }
        let e = eligible.get(&f.entity_id.as_uuid()).expect("revalidated");
        let mut projected = boundary_ledger;
        if f.matched_lanes.contains(&LaneKind::Semantic) {
            projected = projected.min(semantic_projected);
        }
        if f.matched_lanes.contains(&LaneKind::Fact)
            && let Some(evidence) = fact_evidence.get(&f.entity_id.as_uuid())
        {
            projected = projected.min(evidence.projected_ledger_seq);
        }
        let minimal = MinimalExplanation {
            matched_lanes: f.matched_lanes.clone(),
            source_identity: e.source_identity.clone(),
            source_revision: e.source_revision.clone(),
            authority_method: e.authority_method.clone(),
            profile: e.profile.clone(),
            watermarks: WatermarkEvidence {
                canonical_ledger_seq: boundary_ledger,
                projected_ledger_seq: projected,
                is_stale: projected < boundary_ledger,
            },
        };
        let detailed = if request.explanation == ExplanationLevel::Detailed {
            let paths: Vec<GraphPathEvidence> = graph_discoveries
                .get(&f.entity_id.as_uuid())
                .map(|(d, p)| {
                    vec![GraphPathEvidence {
                        path: p.iter().map(|u| EntityId::from_uuid(*u)).collect(),
                        depth: *d,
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
                        projected_ledger_seq: semantic_projected,
                    })
            } else {
                None
            },
            fact_policy: f
                .matched_lanes
                .contains(&LaneKind::Fact)
                .then(|| fact_evidence.get(&f.entity_id.as_uuid()).cloned())
                .flatten(),
        });
    }

    truncated |= graph_truncated;
    for r in &graph_reasons {
        if !truncation_reasons.contains(r) {
            truncation_reasons.push(r.clone());
        }
    }

    // Explanation byte budget
    if request.explanation == ExplanationLevel::Detailed {
        let det: Vec<_> = results
            .iter()
            .filter_map(|r| r.detailed_explanation.as_ref())
            .collect();
        let size = serde_json::to_vec(&det)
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

    Ok(HybridQueryResponse {
        results,
        fusion_policy_version: policy.version().to_string(),
        applied_budget: request.budget.clone(),
        truncated,
        truncation_reasons,
        consistency: ConsistencyOutcome::AsOfResolved { boundary_ledger },
    })
}

fn asof_empty(request: &HybridQueryRequest, boundary_ledger: i64) -> HybridQueryResponse {
    HybridQueryResponse {
        results: vec![],
        fusion_policy_version: FusionPolicy::default().version().to_string(),
        applied_budget: request.budget.clone(),
        truncated: false,
        truncation_reasons: vec![],
        consistency: ConsistencyOutcome::AsOfResolved { boundary_ledger },
    }
}

fn push_reason(reasons: &mut Vec<String>, reason: &'static str) {
    if !reasons.iter().any(|existing| existing == reason) {
        reasons.push(reason.into());
    }
}
