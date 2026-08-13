//! Read-only assembly of bounded, explicit-Lens Working Memory views.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use twin_query::{
    ClaimEndpoint, LensCompleteness, LensSelection, QueryBoundary, QueryConsistency,
    WorkingMemoryClaim, WorkingMemoryEvidence, WorkingMemoryRequest, WorkingMemoryView,
    validate_working_memory_request,
};
use uuid::Uuid;

use crate::claim_projection::{
    ClaimInput, EvidenceSliceInput, MAX_EVIDENCE_SLICES_PER_CLAIM, evidence_slice_id,
    projected_claim_id, referent_id,
};
use crate::typed_fact_projection::{
    FactInput, TYPED_FACT_COMPAT_LENS_ID, TYPED_FACT_COMPAT_LENS_VERSION,
    TYPED_FACT_SEGMENTATION_VERSION, projected_typed_fact_id,
};
use crate::{PostgresStore, StorageError};

#[derive(sqlx::FromRow)]
struct SelectedRunRow {
    run_id: Vec<u8>,
    pack_id: String,
    pack_version: String,
    generator_version: String,
    input_contract_version: String,
    output_contract_version: String,
    lens_contract_digest: Vec<u8>,
    declared_source_facets: Vec<String>,
    canonical_boundary_seq: i64,
    complete: bool,
    contract_variants: i64,
}

#[derive(Clone)]
struct SelectedRun {
    profile: String,
    pack_id: String,
    pack_version: String,
    lens: LensSelection,
    generator_version: String,
    input_contract_version: String,
    output_contract_version: String,
    contract_digest: Vec<u8>,
    source_facets: Vec<String>,
    boundary: i64,
    query_boundary: i64,
}

type SelectedContractKey = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    Vec<u8>,
);

#[derive(sqlx::FromRow)]
struct ClaimRow {
    claim_id: Vec<u8>,
    profile_namespace: String,
    selected_pack_id: String,
    selected_pack_version: String,
    entity_id: Uuid,
    subject_kind: String,
    subject_payload: serde_json::Value,
    predicate: String,
    object_kind: String,
    object_payload: serde_json::Value,
    role: Option<String>,
    fact_state: String,
    confidence: f64,
    source_set_seq: i64,
    source_facet: String,
    source_digest: Vec<u8>,
    excerpt_digest: Vec<u8>,
    turn_ordinal: i32,
    turn_role: String,
    byte_start: i32,
    byte_end: i32,
    projector_version: String,
    extraction_version: String,
    normalization_version: String,
    rule_set_version: String,
    lens_id: String,
    lens_version: String,
    generator_version: String,
    input_contract_version: String,
    output_contract_version: String,
    lens_contract_digest: Vec<u8>,
    event_time_start: Option<time::OffsetDateTime>,
    event_time_end: Option<time::OffsetDateTime>,
    derivation_kind: String,
    derivation_depth: i32,
    parent_fact_id: Option<Vec<u8>>,
    rule_id: Option<String>,
    derivation_metadata: serde_json::Value,
    projected_ledger_seq: i64,
    evidence_count: i64,
}

#[derive(sqlx::FromRow)]
struct EvidenceRow {
    claim_id: Vec<u8>,
    slice_id: Vec<u8>,
    entity_id: Uuid,
    profile_namespace: String,
    source_facet: String,
    source_set_seq: i64,
    segmentation_version: String,
    segment_metadata: serde_json::Value,
    byte_start: i32,
    byte_end: i32,
    source_digest: Vec<u8>,
    excerpt_digest: Vec<u8>,
    projected_ledger_seq: i64,
    source_text: Option<String>,
    source_is_string: Option<bool>,
    source_identity: Option<String>,
    source_revision: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ReferentEvidenceRow {
    slice_id: Vec<u8>,
    entity_id: Uuid,
    candidate_entity_id: Option<Uuid>,
    normalized_mention: String,
    source_facet: String,
    source_set_seq: i64,
    segmentation_version: String,
    segment_metadata: serde_json::Value,
    byte_start: i32,
    byte_end: i32,
    source_digest: Vec<u8>,
    excerpt_digest: Vec<u8>,
    source_text: Option<String>,
    source_is_string: Option<bool>,
}

fn endpoint(kind: &str, payload: serde_json::Value) -> Option<ClaimEndpoint> {
    match kind {
        "entity" => {
            let object = payload.as_object()?;
            if object.len() != 1 {
                return None;
            }
            let entity_id = object.get("entity_id")?.as_str()?.parse::<Uuid>().ok()?;
            Some(ClaimEndpoint::Entity {
                entity_id: twin_core::EntityId::from_uuid(entity_id),
            })
        }
        "referent" => {
            payload
                .get("referent_id")?
                .as_str()
                .map(|referent_id| ClaimEndpoint::Referent {
                    referent_id: referent_id.to_owned(),
                })
        }
        "concept" => {
            let object = payload.as_object()?;
            if object.len() != 3 {
                return None;
            }
            let namespace = object.get("namespace")?.as_str()?;
            let id = object.get("id")?.as_str()?;
            let version = object.get("version")?.as_str()?;
            if namespace.trim().is_empty()
                || !namespace.contains(':')
                || id.trim().is_empty()
                || version.trim().is_empty()
            {
                return None;
            }
            Some(ClaimEndpoint::Concept {
                namespace: namespace.to_owned(),
                id: id.to_owned(),
                version: version.to_owned(),
            })
        }
        "literal" => Some(ClaimEndpoint::Literal { value: payload }),
        _ => None,
    }
}

fn endpoint_db(endpoint: &ClaimEndpoint) -> (&'static str, serde_json::Value) {
    match endpoint {
        ClaimEndpoint::Entity { entity_id } => (
            "entity",
            serde_json::json!({"entity_id": entity_id.as_uuid()}),
        ),
        ClaimEndpoint::Referent { referent_id } => {
            ("referent", serde_json::json!({"referent_id": referent_id}))
        }
        ClaimEndpoint::Concept {
            namespace,
            id,
            version,
        } => (
            "concept",
            serde_json::json!({"namespace": namespace, "id": id, "version": version}),
        ),
        ClaimEndpoint::Literal { value } => ("literal", value.clone()),
    }
}

/// Classify the reserved typed-fact compatibility Claim only when its Lens
/// identity and internal marker agree in both directions. A reserved Lens
/// without the marker must never fall back to generic Claim identity, and a
/// generic Lens cannot opt into typed-fact semantics by setting the marker.
fn typed_fact_claim_mode(
    lens_id: &str,
    lens_version: &str,
    derivation_metadata: &serde_json::Value,
) -> Option<bool> {
    let reserved =
        lens_id == TYPED_FACT_COMPAT_LENS_ID && lens_version == TYPED_FACT_COMPAT_LENS_VERSION;
    let marked =
        derivation_metadata.get("typed_fact_compatibility") == Some(&serde_json::Value::Bool(true));
    (reserved == marked).then_some(reserved)
}

async fn referent_endpoint_valid(
    connection: &mut PgConnection,
    endpoint: &ClaimEndpoint,
    space: Uuid,
    profile: &str,
    eligible: &HashSet<Uuid>,
    run: &SelectedRun,
    fast: bool,
) -> Result<bool, StorageError> {
    let ClaimEndpoint::Referent {
        referent_id: referent_id_hex,
    } = endpoint
    else {
        return Ok(true);
    };
    let referent_id_bytes = match hex::decode(referent_id_hex) {
        Ok(id) if id.len() == 32 => id,
        _ => return Ok(false),
    };
    if hex::encode(&referent_id_bytes) != *referent_id_hex {
        return Ok(false);
    }
    let row: Option<ReferentEvidenceRow> = sqlx::query_as(
        "SELECT es.slice_id,es.entity_id,r.candidate_entity_id,r.normalized_mention,\
         es.source_facet,es.source_set_seq,es.segmentation_version,es.segment_metadata,\
         es.byte_start,es.byte_end,\
         es.source_digest,es.excerpt_digest,e.payload->>'value' AS source_text,\
         (jsonb_typeof(e.payload->'value')='string') AS source_is_string \
         FROM referents r JOIN evidence_slices es ON es.slice_id=r.slice_id \
           AND es.space_id=r.space_id AND es.profile_namespace=r.profile_namespace \
         JOIN events e ON e.ledger_sequence=es.source_set_seq AND e.space_id=es.space_id \
           AND e.profile_namespace=es.profile_namespace AND e.entity_id=es.entity_id \
           AND e.event_type='entity_state_facet_set' AND e.payload->>'facet'=es.source_facet \
         WHERE r.referent_id=$1 AND r.space_id=$2 AND r.profile_namespace=$3 \
           AND es.projected_ledger_seq <= $4 AND es.source_set_seq <= $4 \
           AND es.source_facet=ANY($5) AND e.pack_id=$8 AND e.pack_version=$9 \
           AND (CASE WHEN $6 THEN EXISTS (\
             SELECT 1 FROM current_state_facets current_facet \
             WHERE current_facet.space_id=es.space_id \
               AND current_facet.profile_namespace=es.profile_namespace \
               AND current_facet.entity_id=es.entity_id \
               AND current_facet.facet=es.source_facet \
               AND current_facet.set_seq=es.source_set_seq\
           ) ELSE NOT EXISTS (\
             SELECT 1 FROM events newer WHERE newer.space_id=es.space_id \
               AND newer.profile_namespace=es.profile_namespace \
               AND newer.entity_id=es.entity_id \
               AND newer.event_type='entity_state_facet_set' \
               AND newer.payload->>'facet'=es.source_facet \
               AND newer.ledger_sequence>es.source_set_seq \
               AND newer.ledger_sequence <= $7\
           ) END)",
    )
    .bind(&referent_id_bytes)
    .bind(space)
    .bind(profile)
    .bind(run.boundary)
    .bind(&run.source_facets)
    .bind(fast)
    .bind(run.query_boundary)
    .bind(&run.pack_id)
    .bind(&run.pack_version)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let Some(text) = row.source_text else {
        return Ok(false);
    };
    let Some(excerpt) = usize::try_from(row.byte_start)
        .ok()
        .zip(usize::try_from(row.byte_end).ok())
        .and_then(|(start, end)| text.get(start..end))
    else {
        return Ok(false);
    };
    let Ok(profile_namespace) = twin_core::ProfileNamespace::new(profile) else {
        return Ok(false);
    };
    let slice = EvidenceSliceInput {
        source_set_seq: row.source_set_seq,
        source_facet: row.source_facet.clone(),
        segmentation_version: row.segmentation_version.clone(),
        segment_metadata: row.segment_metadata.clone(),
        byte_start: u32::try_from(row.byte_start).unwrap_or(u32::MAX),
        byte_end: u32::try_from(row.byte_end).unwrap_or(u32::MAX),
    };
    let expected_slice_id = evidence_slice_id(
        twin_core::SpaceId::from_uuid(space),
        &profile_namespace,
        twin_core::EntityId::from_uuid(row.entity_id),
        &slice,
    );
    let expected_referent_id = referent_id(
        twin_core::SpaceId::from_uuid(space),
        &profile_namespace,
        expected_slice_id,
        &row.normalized_mention,
    );
    Ok(row.source_is_string == Some(true)
        && row.slice_id == expected_slice_id
        && referent_id_bytes == expected_referent_id
        && eligible.contains(&row.entity_id)
        && row
            .candidate_entity_id
            .is_none_or(|candidate| eligible.contains(&candidate))
        && row.source_digest == Sha256::digest(text.as_bytes()).to_vec()
        && row.excerpt_digest == Sha256::digest(excerpt.as_bytes()).to_vec())
}

async fn allowed_scopes(
    connection: &mut PgConnection,
    request: &WorkingMemoryRequest,
    profile: &str,
    boundary: i64,
    fast: bool,
) -> Result<Vec<Uuid>, StorageError> {
    let roots: Vec<Uuid> = request
        .filters
        .permitted_scope_roots
        .iter()
        .map(|scope| scope.as_uuid())
        .collect();
    let space = request.filters.target_space.as_uuid();
    if fast && request.filters.recursive_scopes {
        sqlx::query_scalar(
            "WITH RECURSIVE allowed(scope_id, path) AS ( \
               SELECT scope_id, ARRAY[scope_id]::uuid[] FROM containment_history WHERE scope_id=ANY($1) AND space_id=$2 AND profile_namespace=$3 AND valid_to_seq IS NULL \
               UNION ALL \
               SELECT child.scope_id, parent.path || child.scope_id FROM containment_history child JOIN allowed parent ON child.parent_scope_id=parent.scope_id \
                 WHERE child.space_id=$2 AND child.profile_namespace=$3 AND child.valid_to_seq IS NULL \
                   AND NOT child.scope_id=ANY(parent.path) \
             ) SELECT DISTINCT scope_id FROM allowed",
        )
        .bind(&roots)
        .bind(space)
        .bind(profile)
        .fetch_all(&mut *connection)
        .await
        .map_err(Into::into)
    } else if fast {
        sqlx::query_scalar(
            "SELECT scope_id FROM containment_history WHERE scope_id=ANY($1) AND space_id=$2 AND profile_namespace=$3 AND valid_to_seq IS NULL",
        )
        .bind(&roots)
        .bind(space)
        .bind(profile)
        .fetch_all(&mut *connection)
        .await
        .map_err(Into::into)
    } else if request.filters.recursive_scopes {
        sqlx::query_scalar(
            "WITH RECURSIVE allowed(scope_id, path) AS ( \
               SELECT scope_id, ARRAY[scope_id]::uuid[] FROM containment_history \
                 WHERE scope_id=ANY($1) AND space_id=$2 AND profile_namespace=$3 \
                   AND valid_from_seq <= $4 AND (valid_to_seq IS NULL OR valid_to_seq > $4) \
               UNION ALL \
               SELECT child.scope_id, parent.path || child.scope_id FROM containment_history child \
                 JOIN allowed parent ON child.parent_scope_id=parent.scope_id \
                 WHERE child.space_id=$2 AND child.profile_namespace=$3 \
                   AND child.valid_from_seq <= $4 AND (child.valid_to_seq IS NULL OR child.valid_to_seq > $4) \
                   AND NOT child.scope_id=ANY(parent.path) \
             ) SELECT DISTINCT scope_id FROM allowed",
        )
        .bind(&roots)
        .bind(space)
        .bind(profile)
        .bind(boundary)
        .fetch_all(&mut *connection)
        .await
        .map_err(Into::into)
    } else {
        sqlx::query_scalar(
            "SELECT scope_id FROM containment_history WHERE scope_id=ANY($1) AND space_id=$2 AND profile_namespace=$3 \
             AND valid_from_seq <= $4 AND (valid_to_seq IS NULL OR valid_to_seq > $4)",
        )
        .bind(&roots)
        .bind(space)
        .bind(profile)
        .bind(boundary)
        .fetch_all(&mut *connection)
        .await
        .map_err(Into::into)
    }
}

/// Resolve entity eligibility only from canonical state, rather than trusting
/// a Claim or Lens projection.  This mirrors the Fast/AsOf hybrid hard-filter
/// rules, including exact registration and type-facet revalidation.
async fn eligible_entities(
    connection: &mut PgConnection,
    request: &WorkingMemoryRequest,
    profile: &str,
    boundary: i64,
    fast: bool,
) -> Result<HashSet<Uuid>, StorageError> {
    let scopes = allowed_scopes(connection, request, profile, boundary, fast).await?;
    if scopes.is_empty() {
        return Ok(HashSet::new());
    }
    let space = request.filters.target_space.as_uuid();
    let candidates: Vec<(Uuid, Uuid, String)> = if fast {
        sqlx::query_as(
            "SELECT entity_id,scope_id,label FROM current_entities \
             WHERE space_id=$1 AND profile_namespace=$2 AND scope_id=ANY($3)",
        )
        .bind(space)
        .bind(profile)
        .bind(&scopes)
        .fetch_all(&mut *connection)
        .await?
    } else {
        sqlx::query_as(
            "SELECT DISTINCT ON (entity_id) entity_id,scope_id,payload->>'label' AS label FROM events \
             WHERE event_type='entity_registered' AND space_id=$1 AND profile_namespace=$2 \
               AND ledger_sequence <= $3 ORDER BY entity_id,ledger_sequence DESC",
        )
        .bind(space)
        .bind(profile)
        .bind(boundary)
        .fetch_all(&mut *connection)
        .await?
    };
    let permitted_scopes: HashSet<Uuid> = scopes.into_iter().collect();
    let candidates: Vec<(Uuid, Uuid, String)> = candidates
        .into_iter()
        .filter(|(_, scope, _)| permitted_scopes.contains(scope))
        .collect();
    if candidates.is_empty() {
        return Ok(HashSet::new());
    }
    let ids: Vec<Uuid> = candidates.iter().map(|(id, _, _)| *id).collect();
    let registered: Vec<(Uuid, Uuid, String)> = if fast {
        sqlx::query_as(
            "SELECT DISTINCT ON (entity_id) entity_id,scope_id,payload->>'label' AS label FROM events \
             WHERE event_type='entity_registered' AND space_id=$1 AND profile_namespace=$2 AND entity_id=ANY($3) \
             ORDER BY entity_id,ledger_sequence DESC",
        )
        .bind(space)
        .bind(profile)
        .bind(&ids)
        .fetch_all(&mut *connection)
        .await?
    } else {
        // `candidates` already came from this exact canonical registration
        // query; repeat it deliberately to keep the Fast and AsOf paths
        // symmetrical and prevent projection rows from becoming authority.
        sqlx::query_as(
            "SELECT DISTINCT ON (entity_id) entity_id,scope_id,payload->>'label' AS label FROM events \
             WHERE event_type='entity_registered' AND space_id=$1 AND profile_namespace=$2 AND entity_id=ANY($3) \
               AND ledger_sequence <= $4 ORDER BY entity_id,ledger_sequence DESC",
        )
        .bind(space)
        .bind(profile)
        .bind(&ids)
        .bind(boundary)
        .fetch_all(&mut *connection)
        .await?
    };
    let registration: HashMap<Uuid, (Uuid, String)> = registered
        .into_iter()
        .map(|(id, scope, label)| (id, (scope, label)))
        .collect();
    let mut eligible: HashSet<Uuid> = candidates
        .into_iter()
        .filter_map(|(id, scope, label)| {
            registration
                .get(&id)
                .is_some_and(|registered| registered.0 == scope && registered.1 == label)
                .then_some(id)
        })
        .collect();

    for constraint in &request.filters.type_constraints {
        if eligible.is_empty() {
            break;
        }
        let ids: Vec<Uuid> = eligible.iter().copied().collect();
        let values: Vec<(Uuid, serde_json::Value)> = if fast {
            sqlx::query_as(
                "SELECT csf.entity_id,csf.value FROM current_state_facets csf \
                 JOIN events e ON e.ledger_sequence=csf.set_seq AND e.event_type='entity_state_facet_set' \
                   AND e.space_id=csf.space_id AND e.profile_namespace=csf.profile_namespace \
                   AND e.entity_id=csf.entity_id AND e.payload->>'facet'=csf.facet AND e.payload->'value'=csf.value \
                 WHERE csf.space_id=$1 AND csf.profile_namespace=$2 AND csf.entity_id=ANY($3) AND csf.facet=$4",
            )
            .bind(space)
            .bind(profile)
            .bind(&ids)
            .bind(&constraint.facet)
            .fetch_all(&mut *connection)
            .await?
        } else {
            sqlx::query_as(
                "SELECT DISTINCT ON (entity_id) entity_id,payload->'value' AS value FROM events \
                 WHERE event_type='entity_state_facet_set' AND space_id=$1 AND profile_namespace=$2 \
                   AND entity_id=ANY($3) AND payload->>'facet'=$4 AND ledger_sequence <= $5 \
                 ORDER BY entity_id,ledger_sequence DESC",
            )
            .bind(space)
            .bind(profile)
            .bind(&ids)
            .bind(&constraint.facet)
            .bind(boundary)
            .fetch_all(&mut *connection)
            .await?
        };
        let passing: HashSet<Uuid> = values
            .into_iter()
            .filter_map(|(id, value)| constraint.allowed_values.contains(&value).then_some(id))
            .collect();
        eligible.retain(|id| passing.contains(id));
    }
    Ok(eligible)
}

impl PostgresStore {
    /// Assemble a disposable candidate-only task view.  It never writes task
    /// state, events, assertions, relations, or projection rows.
    pub async fn working_memory(
        &self,
        request: &WorkingMemoryRequest,
    ) -> Result<WorkingMemoryView, StorageError> {
        validate_working_memory_request(request)
            .map_err(|error| StorageError::Validation(error.to_string()))?;
        let timeout = Duration::from_millis(u64::from(request.budget.max_elapsed_ms));
        tokio::time::timeout(timeout, self.working_memory_inner(request))
            .await
            .map_err(|_| StorageError::QueryTimeout(timeout))?
    }

    async fn working_memory_inner(
        &self,
        request: &WorkingMemoryRequest,
    ) -> Result<WorkingMemoryView, StorageError> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *transaction)
            .await?;
        let fast = matches!(request.consistency, QueryConsistency::Fast);
        let requested_boundary = match &request.consistency {
            QueryConsistency::AsOf {
                boundary: QueryBoundary::LedgerSequence { ledger },
            } => {
                let maximum: i64 =
                    sqlx::query_scalar("SELECT COALESCE(MAX(ledger_sequence),0) FROM events")
                        .fetch_one(&mut *transaction)
                        .await?;
                if *ledger > maximum {
                    return Err(StorageError::NotFound(format!(
                        "ledger sequence {ledger} exceeds max event {maximum}"
                    )));
                }
                Some(*ledger)
            }
            QueryConsistency::AsOf {
                boundary:
                    QueryBoundary::SourceRevision {
                        source_identity,
                        source_revision,
                    },
            } => {
                let profiles: Vec<String> = request
                    .filters
                    .target_profiles
                    .iter()
                    .map(|profile| profile.as_str().to_owned())
                    .collect();
                let resolved: Option<i64> = sqlx::query_scalar(
                    "SELECT MAX(e.ledger_sequence) FROM events e \
                     JOIN sources s ON e.source_id=s.id \
                     JOIN source_revisions sr ON e.source_revision_id=sr.id AND e.source_id=sr.source_id \
                     WHERE s.identity=$1 AND sr.revision=$2 AND e.space_id=$3 \
                       AND e.profile_namespace=ANY($4)",
                )
                .bind(source_identity)
                .bind(source_revision)
                .bind(request.filters.target_space.as_uuid())
                .bind(&profiles)
                .fetch_one(&mut *transaction)
                .await?;
                Some(resolved.ok_or_else(|| {
                    StorageError::NotFound(format!(
                        "no events for source '{source_identity}' revision '{source_revision}'"
                    ))
                })?)
            }
            QueryConsistency::Fresh { .. } => {
                return Err(StorageError::Validation(
                    "Fresh consistency is unavailable for Working Memory".into(),
                ));
            }
            QueryConsistency::Fast => None,
        };

        let profiles: Vec<String> = request
            .filters
            .target_profiles
            .iter()
            .map(|profile| profile.as_str().to_owned())
            .collect();
        let mut boundaries = HashMap::new();
        let mut eligible = HashMap::new();
        for profile in &profiles {
            let boundary: i64 = if let Some(requested) = requested_boundary {
                sqlx::query_scalar(
                    "SELECT COALESCE(MAX(ledger_sequence),0) FROM events \
                     WHERE space_id=$1 AND profile_namespace=$2 AND ledger_sequence <= $3",
                )
                .bind(request.filters.target_space.as_uuid())
                .bind(profile)
                .bind(requested)
                .fetch_one(&mut *transaction)
                .await?
            } else {
                sqlx::query_scalar(
                    "SELECT COALESCE(MAX(ledger_sequence),0) FROM events WHERE space_id=$1 AND profile_namespace=$2",
                )
                .bind(request.filters.target_space.as_uuid())
                .bind(profile)
                .fetch_one(&mut *transaction)
                .await?
            };
            boundaries.insert(profile.clone(), boundary);
            eligible.insert(
                profile.clone(),
                eligible_entities(&mut transaction, request, profile, boundary, fast).await?,
            );
        }

        let mut selected_runs = Vec::new();
        let mut completeness = Vec::new();
        for lens in &request.lenses {
            for profile in &profiles {
                let boundary = boundaries[profile];
                let selected: Option<SelectedRunRow> = sqlx::query_as(
                    "SELECT run.run_id,pack_id,pack_version,generator_version,input_contract_version,output_contract_version,lens_contract_digest,declared_source_facets,canonical_boundary_seq,readiness.ready AS complete, \
                       (SELECT COUNT(DISTINCT other.lens_contract_digest) FROM lens_projection_runs other \
                        WHERE other.pack_id=$3 AND other.pack_version=$4 \
                          AND other.lens_id=$5 AND other.lens_version=$6) AS contract_variants \
                     FROM lens_projection_runs run JOIN lens_projection_run_readiness readiness ON readiness.run_id=run.run_id WHERE space_id=$1 AND profile_namespace=$2 \
                       AND pack_id=$3 AND pack_version=$4 AND lens_id=$5 AND lens_version=$6 \
                       AND canonical_boundary_seq <= $7 \
                     ORDER BY canonical_boundary_seq DESC,complete DESC,generator_version ASC,run_id ASC LIMIT 1",
                )
                .bind(request.filters.target_space.as_uuid())
                .bind(profile)
                .bind(&lens.pack_id)
                .bind(&lens.pack_version)
                .bind(&lens.lens_id)
                .bind(&lens.lens_version)
                .bind(boundary)
                .fetch_optional(&mut *transaction)
                .await?;
                if let Some(run) = selected {
                    if run.contract_variants != 1 {
                        return Err(StorageError::Validation(
                            "ambiguous Lens declaration fingerprints for one Pack/Lens version"
                                .into(),
                        ));
                    }
                    let complete = run.complete && run.canonical_boundary_seq == boundary;
                    completeness.push(LensCompleteness {
                        lens: lens.clone(),
                        profile_namespace: profile.clone(),
                        canonical_ledger_seq: boundary,
                        projected_ledger_seq: Some(run.canonical_boundary_seq),
                        lens_contract_digest: Some(hex::encode(&run.lens_contract_digest)),
                        generator_version: Some(run.generator_version.clone()),
                        run_id: Some(hex::encode(&run.run_id)),
                        complete,
                        is_stale: !complete,
                    });
                    selected_runs.push(SelectedRun {
                        profile: profile.clone(),
                        pack_id: run.pack_id,
                        pack_version: run.pack_version,
                        lens: lens.clone(),
                        generator_version: run.generator_version,
                        input_contract_version: run.input_contract_version,
                        output_contract_version: run.output_contract_version,
                        contract_digest: run.lens_contract_digest,
                        source_facets: run.declared_source_facets,
                        boundary: run.canonical_boundary_seq,
                        query_boundary: boundary,
                    });
                } else {
                    completeness.push(LensCompleteness {
                        lens: lens.clone(),
                        profile_namespace: profile.clone(),
                        canonical_ledger_seq: boundary,
                        projected_ledger_seq: None,
                        lens_contract_digest: None,
                        generator_version: None,
                        run_id: None,
                        complete: false,
                        is_stale: true,
                    });
                }
            }
        }

        let (claims, truncation_reasons) =
            if selected_runs.is_empty() || eligible.values().all(HashSet::is_empty) {
                (Vec::new(), Vec::new())
            } else {
                self.select_claims(&mut transaction, request, &selected_runs, &eligible, fast)
                    .await?
            };
        let complete = completeness.iter().all(|item| item.complete);
        let view = WorkingMemoryView {
            task_key: request.task_key.clone(),
            claims,
            completeness: if complete { "complete" } else { "incomplete" }.into(),
            lens_completeness: completeness,
            truncated: !truncation_reasons.is_empty(),
            truncation_reasons,
        };
        transaction.commit().await?;
        Ok(view)
    }

    async fn select_claims(
        &self,
        connection: &mut PgConnection,
        request: &WorkingMemoryRequest,
        selected_runs: &[SelectedRun],
        eligible: &HashMap<String, HashSet<Uuid>>,
        fast: bool,
    ) -> Result<(Vec<WorkingMemoryClaim>, Vec<String>), StorageError> {
        let mut sql = String::from(
            "WITH selected(profile_namespace,pack_id,pack_version,lens_id,lens_version,generator_version,input_contract_version,output_contract_version,lens_contract_digest,boundary,query_boundary,source_facets) AS (VALUES ",
        );
        let mut parameter = 1usize;
        for (index, _) in selected_runs.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            sql.push_str(&format!("(${parameter}::text,${}::text,${}::text,${}::text,${}::text,${}::text,${}::text,${}::text,${}::bytea,${}::bigint,${}::bigint,${}::text[])", parameter + 1, parameter + 2, parameter + 3, parameter + 4, parameter + 5, parameter + 6, parameter + 7, parameter + 8, parameter + 9, parameter + 10, parameter + 11));
            parameter += 12;
        }
        sql.push_str("), eligible(entity_id,profile_namespace) AS (SELECT * FROM unnest(");
        let eligible_rows: Vec<(Uuid, String)> = eligible
            .iter()
            .flat_map(|(profile, ids)| ids.iter().map(move |id| (*id, profile.clone())))
            .collect();
        let eligible_ids: Vec<Uuid> = eligible_rows.iter().map(|(id, _)| *id).collect();
        let eligible_profiles: Vec<String> = eligible_rows
            .iter()
            .map(|(_, profile)| profile.clone())
            .collect();
        sql.push_str(&format!(
            "${parameter}::uuid[],${}::text[]))",
            parameter + 1
        ));
        parameter += 2;
        sql.push_str(" SELECT c.claim_id,c.profile_namespace,sr.pack_id AS selected_pack_id,sr.pack_version AS selected_pack_version,c.entity_id,c.subject_kind,c.subject_payload,c.predicate,c.object_kind,c.object_payload,c.role,c.fact_state,c.confidence,c.source_set_seq,c.source_facet,c.source_digest,c.excerpt_digest,c.turn_ordinal,c.turn_role,c.byte_start,c.byte_end,c.projector_version,c.extraction_version,c.normalization_version,c.rule_set_version,c.lens_id,c.lens_version,c.generator_version,c.input_contract_version,c.output_contract_version,c.lens_contract_digest,c.event_time_start,c.event_time_end,c.derivation_kind,c.derivation_depth,c.parent_fact_id,c.rule_id,c.derivation_metadata,c.projected_ledger_seq,(SELECT COUNT(*) FROM claim_evidence_links link WHERE link.claim_id=c.claim_id) AS evidence_count FROM claims c JOIN selected sr ON sr.profile_namespace=c.profile_namespace AND sr.lens_id=c.lens_id AND sr.lens_version=c.lens_version AND sr.generator_version=c.generator_version AND sr.input_contract_version=c.input_contract_version AND sr.output_contract_version=c.output_contract_version AND sr.lens_contract_digest=c.lens_contract_digest AND c.projected_ledger_seq <= sr.boundary AND c.source_facet=ANY(sr.source_facets) JOIN events claim_source ON claim_source.ledger_sequence=c.source_set_seq AND claim_source.space_id=c.space_id AND claim_source.profile_namespace=c.profile_namespace AND claim_source.entity_id=c.entity_id AND claim_source.event_type='entity_state_facet_set' AND claim_source.payload->>'facet'=c.source_facet AND claim_source.pack_id=sr.pack_id AND claim_source.pack_version=sr.pack_version JOIN eligible owner ON owner.entity_id=c.entity_id AND owner.profile_namespace=c.profile_namespace WHERE c.space_id=");
        sql.push_str(&format!("${parameter}::uuid"));
        parameter += 1;
        sql.push_str(" AND ($");
        sql.push_str(&parameter.to_string());
        sql.push_str("::text[] IS NULL OR c.predicate=ANY($");
        sql.push_str(&parameter.to_string());
        sql.push_str("))");
        parameter += 1;
        sql.push_str(" AND ($");
        sql.push_str(&parameter.to_string());
        sql.push_str("::text IS NULL OR ((c.subject_kind=$");
        sql.push_str(&parameter.to_string());
        sql.push_str(" AND c.subject_payload=$");
        sql.push_str(&(parameter + 1).to_string());
        sql.push_str(") OR (c.object_kind=$");
        sql.push_str(&parameter.to_string());
        sql.push_str(" AND c.object_payload=$");
        sql.push_str(&(parameter + 1).to_string());
        sql.push_str(")))");
        parameter += 2;
        sql.push_str(" AND (c.subject_kind <> 'entity' OR EXISTS (SELECT 1 FROM eligible endpoint WHERE endpoint.profile_namespace=c.profile_namespace AND endpoint.entity_id::text=c.subject_payload->>'entity_id')) AND (c.object_kind <> 'entity' OR EXISTS (SELECT 1 FROM eligible endpoint WHERE endpoint.profile_namespace=c.profile_namespace AND endpoint.entity_id::text=c.object_payload->>'entity_id')) AND (c.subject_kind <> 'referent' OR EXISTS (SELECT 1 FROM referents r WHERE r.space_id=c.space_id AND r.profile_namespace=c.profile_namespace AND encode(r.referent_id,'hex')=c.subject_payload->>'referent_id' AND (r.candidate_entity_id IS NULL OR EXISTS (SELECT 1 FROM eligible endpoint WHERE endpoint.profile_namespace=c.profile_namespace AND endpoint.entity_id=r.candidate_entity_id)))) AND (c.object_kind <> 'referent' OR EXISTS (SELECT 1 FROM referents r WHERE r.space_id=c.space_id AND r.profile_namespace=c.profile_namespace AND encode(r.referent_id,'hex')=c.object_payload->>'referent_id' AND (r.candidate_entity_id IS NULL OR EXISTS (SELECT 1 FROM eligible endpoint WHERE endpoint.profile_namespace=c.profile_namespace AND endpoint.entity_id=r.candidate_entity_id))))");
        sql.push_str(&format!(
            " AND (SELECT COUNT(*) FROM claim_evidence_links bounded_link WHERE bounded_link.claim_id=c.claim_id) BETWEEN 1 AND {MAX_EVIDENCE_SLICES_PER_CLAIM} AND ($"
        ));
        sql.push_str(&parameter.to_string());
        sql.push_str("::bytea IS NULL OR c.claim_id>$");
        sql.push_str(&parameter.to_string());
        sql.push_str(") ORDER BY c.claim_id ASC LIMIT $");
        parameter += 1;
        sql.push_str(&parameter.to_string());

        let selected_endpoint = request.selector.endpoint.as_ref().map(endpoint_db);
        let mut evidence_sql = String::from(
            "WITH selected(profile_namespace,pack_id,pack_version,lens_id,lens_version,generator_version,input_contract_version,output_contract_version,lens_contract_digest,boundary,query_boundary,source_facets) AS (VALUES ",
        );
        let mut evidence_parameter = 1usize;
        for (index, _) in selected_runs.iter().enumerate() {
            if index > 0 {
                evidence_sql.push(',');
            }
            evidence_sql.push_str(&format!("(${evidence_parameter}::text,${}::text,${}::text,${}::text,${}::text,${}::text,${}::text,${}::text,${}::bytea,${}::bigint,${}::bigint,${}::text[])", evidence_parameter + 1, evidence_parameter + 2, evidence_parameter + 3, evidence_parameter + 4, evidence_parameter + 5, evidence_parameter + 6, evidence_parameter + 7, evidence_parameter + 8, evidence_parameter + 9, evidence_parameter + 10, evidence_parameter + 11));
            evidence_parameter += 12;
        }
        evidence_sql.push_str(") SELECT c.claim_id,es.slice_id,es.entity_id,es.profile_namespace,es.source_facet,es.source_set_seq,es.segmentation_version,es.segment_metadata,es.byte_start,es.byte_end,es.source_digest,es.excerpt_digest,es.projected_ledger_seq,e.payload->>'value' AS source_text,(jsonb_typeof(e.payload->'value')='string') AS source_is_string,s.identity AS source_identity,sr.revision AS source_revision FROM claims c JOIN claim_evidence_links cel ON cel.claim_id=c.claim_id JOIN evidence_slices es ON es.slice_id=cel.slice_id AND es.space_id=c.space_id AND es.profile_namespace=c.profile_namespace AND es.entity_id=c.entity_id JOIN selected run ON run.profile_namespace=c.profile_namespace AND run.lens_id=c.lens_id AND run.lens_version=c.lens_version AND run.generator_version=c.generator_version AND run.input_contract_version=c.input_contract_version AND run.output_contract_version=c.output_contract_version AND run.lens_contract_digest=c.lens_contract_digest AND c.projected_ledger_seq <= run.boundary AND es.projected_ledger_seq <= run.boundary AND es.source_facet=ANY(run.source_facets) JOIN events e ON e.ledger_sequence=es.source_set_seq AND e.space_id=es.space_id AND e.profile_namespace=es.profile_namespace AND e.entity_id=es.entity_id AND e.event_type='entity_state_facet_set' AND e.payload->>'facet'=es.source_facet AND e.pack_id=run.pack_id AND e.pack_version=run.pack_version LEFT JOIN sources s ON s.id=e.source_id LEFT JOIN source_revisions sr ON sr.id=e.source_revision_id AND sr.source_id=e.source_id WHERE c.claim_id=ANY($");
        evidence_sql.push_str(&evidence_parameter.to_string());
        evidence_parameter += 1;
        evidence_sql.push_str(") AND es.source_set_seq <= run.boundary AND (CASE WHEN $");
        evidence_sql.push_str(&evidence_parameter.to_string());
        evidence_sql.push_str(" THEN EXISTS (SELECT 1 FROM current_state_facets current_facet WHERE current_facet.space_id=es.space_id AND current_facet.profile_namespace=es.profile_namespace AND current_facet.entity_id=es.entity_id AND current_facet.facet=es.source_facet AND current_facet.set_seq=es.source_set_seq) ELSE NOT EXISTS (SELECT 1 FROM events newer WHERE newer.space_id=es.space_id AND newer.profile_namespace=es.profile_namespace AND newer.entity_id=es.entity_id AND newer.event_type='entity_state_facet_set' AND newer.payload->>'facet'=es.source_facet AND newer.ledger_sequence>es.source_set_seq AND newer.ledger_sequence <= run.query_boundary) END) ORDER BY c.claim_id,es.slice_id");
        let selected_by_contract: HashMap<SelectedContractKey, &SelectedRun> = selected_runs
            .iter()
            .map(|run| {
                (
                    (
                        run.profile.clone(),
                        run.pack_id.clone(),
                        run.pack_version.clone(),
                        run.lens.lens_id.clone(),
                        run.lens.lens_version.clone(),
                        run.generator_version.clone(),
                        run.input_contract_version.clone(),
                        run.output_contract_version.clone(),
                        run.contract_digest.clone(),
                    ),
                    run,
                )
            })
            .collect();
        let mut output = Vec::new();
        let wanted = request.selector.max_claims as usize + 1;
        let candidate_budget = request.budget.max_candidates as usize;
        let mut scanned_candidates = 0usize;
        let mut candidate_budget_truncated = false;
        let mut after_claim_id: Option<Vec<u8>> = None;
        loop {
            let remaining_candidates = candidate_budget.saturating_sub(scanned_candidates);
            if remaining_candidates == 0 {
                candidate_budget_truncated = true;
                break;
            }
            let admitted_page_size = remaining_candidates.min(64);
            // The final page fetches one identity-only sentinel so the result
            // reports max_candidates only when another row actually exists;
            // at most max_candidates rows enter evidence revalidation.
            let page_size =
                admitted_page_size + usize::from(remaining_candidates <= admitted_page_size);
            let mut query = sqlx::query_as::<_, ClaimRow>(&sql);
            for run in selected_runs {
                query = query
                    .bind(&run.profile)
                    .bind(&run.pack_id)
                    .bind(&run.pack_version)
                    .bind(&run.lens.lens_id)
                    .bind(&run.lens.lens_version)
                    .bind(&run.generator_version)
                    .bind(&run.input_contract_version)
                    .bind(&run.output_contract_version)
                    .bind(&run.contract_digest)
                    .bind(run.boundary)
                    .bind(run.query_boundary)
                    .bind(&run.source_facets);
            }
            let mut candidates = query
                .bind(&eligible_ids)
                .bind(&eligible_profiles)
                .bind(request.filters.target_space.as_uuid())
                .bind(request.selector.predicates.as_deref())
                .bind(selected_endpoint.as_ref().map(|(kind, _)| *kind))
                .bind(selected_endpoint.as_ref().map(|(_, payload)| payload))
                .bind(after_claim_id.clone())
                .bind(i64::try_from(page_size).expect("bounded candidate page"))
                .fetch_all(&mut *connection)
                .await?;
            if candidates.is_empty() {
                break;
            }
            let exhausted = candidates.len() < page_size;
            let over_candidate_budget = candidates.len() > admitted_page_size;
            if over_candidate_budget {
                candidates.truncate(admitted_page_size);
                candidate_budget_truncated = true;
            }
            scanned_candidates += candidates.len();
            after_claim_id = candidates.last().map(|claim| claim.claim_id.clone());
            let ids: Vec<Vec<u8>> = candidates
                .iter()
                .map(|claim| claim.claim_id.clone())
                .collect();
            let mut evidence_query = sqlx::query_as::<_, EvidenceRow>(&evidence_sql);
            for run in selected_runs {
                evidence_query = evidence_query
                    .bind(&run.profile)
                    .bind(&run.pack_id)
                    .bind(&run.pack_version)
                    .bind(&run.lens.lens_id)
                    .bind(&run.lens.lens_version)
                    .bind(&run.generator_version)
                    .bind(&run.input_contract_version)
                    .bind(&run.output_contract_version)
                    .bind(&run.contract_digest)
                    .bind(run.boundary)
                    .bind(run.query_boundary)
                    .bind(&run.source_facets);
            }
            let evidence = evidence_query
                .bind(&ids)
                .bind(fast)
                .fetch_all(&mut *connection)
                .await?;
            let mut grouped: BTreeMap<Vec<u8>, Vec<EvidenceRow>> = BTreeMap::new();
            for row in evidence {
                grouped.entry(row.claim_id.clone()).or_default().push(row);
            }

            for claim in candidates {
                let Some(subject) = endpoint(&claim.subject_kind, claim.subject_payload.clone())
                else {
                    continue;
                };
                let Some(object) = endpoint(&claim.object_kind, claim.object_payload.clone())
                else {
                    continue;
                };
                if !eligible
                    .get(&claim.profile_namespace)
                    .is_some_and(|ids| ids.contains(&claim.entity_id))
                {
                    continue;
                }
                let key = (
                    claim.profile_namespace.clone(),
                    claim.selected_pack_id.clone(),
                    claim.selected_pack_version.clone(),
                    claim.lens_id.clone(),
                    claim.lens_version.clone(),
                    claim.generator_version.clone(),
                    claim.input_contract_version.clone(),
                    claim.output_contract_version.clone(),
                    claim.lens_contract_digest.clone(),
                );
                let Some(run) = selected_by_contract.get(&key) else {
                    continue;
                };
                let endpoint_space = request.filters.target_space.as_uuid();
                let endpoint_eligible = &eligible[&claim.profile_namespace];
                if !referent_endpoint_valid(
                    connection,
                    &subject,
                    endpoint_space,
                    &claim.profile_namespace,
                    endpoint_eligible,
                    run,
                    fast,
                )
                .await?
                    || !referent_endpoint_valid(
                        connection,
                        &object,
                        endpoint_space,
                        &claim.profile_namespace,
                        endpoint_eligible,
                        run,
                        fast,
                    )
                    .await?
                {
                    continue;
                }
                let Some(rows) = grouped.remove(&claim.claim_id) else {
                    continue;
                };
                if rows.len() != usize::try_from(claim.evidence_count).unwrap_or(usize::MAX) {
                    continue;
                }
                let mut response_evidence = Vec::new();
                let mut evidence_ids = Vec::new();
                let mut claim_source = None;
                let mut valid = claim.claim_id.len() == 32 && claim.derivation_depth >= 0;
                for (index, row) in rows.into_iter().enumerate() {
                    let Some(text) = row.source_text else {
                        valid = false;
                        break;
                    };
                    let Some(identity) = row.source_identity else {
                        valid = false;
                        break;
                    };
                    let Some(revision) = row.source_revision else {
                        valid = false;
                        break;
                    };
                    let start = usize::try_from(row.byte_start).ok();
                    let end = usize::try_from(row.byte_end).ok();
                    let Some(excerpt) =
                        start.zip(end).and_then(|(start, end)| text.get(start..end))
                    else {
                        valid = false;
                        break;
                    };
                    let source_digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
                    let (Ok(byte_start), Ok(byte_end)) =
                        (u32::try_from(row.byte_start), u32::try_from(row.byte_end))
                    else {
                        valid = false;
                        break;
                    };
                    let slice = EvidenceSliceInput {
                        source_set_seq: row.source_set_seq,
                        source_facet: row.source_facet.clone(),
                        segmentation_version: row.segmentation_version.clone(),
                        segment_metadata: row.segment_metadata.clone(),
                        byte_start,
                        byte_end,
                    };
                    let Ok(profile_namespace) =
                        twin_core::ProfileNamespace::new(&row.profile_namespace)
                    else {
                        valid = false;
                        break;
                    };
                    let expected_slice_id = evidence_slice_id(
                        request.filters.target_space,
                        &profile_namespace,
                        twin_core::EntityId::from_uuid(row.entity_id),
                        &slice,
                    );
                    if row.source_is_string != Some(true)
                        || row.slice_id != expected_slice_id
                        || row.source_digest != source_digest
                        || row.excerpt_digest != Sha256::digest(excerpt.as_bytes()).to_vec()
                        || !eligible
                            .get(&row.profile_namespace)
                            .is_some_and(|ids| ids.contains(&row.entity_id))
                        || !run.source_facets.contains(&row.source_facet)
                    {
                        valid = false;
                        break;
                    }
                    evidence_ids.push(expected_slice_id);
                    if index == 0
                        && row.source_facet == claim.source_facet
                        && row.source_set_seq == claim.source_set_seq
                        && row.source_digest == claim.source_digest
                        && row.excerpt_digest == claim.excerpt_digest
                    {
                        claim_source = Some((identity.clone(), revision.clone()));
                    } else if index == 0 {
                        valid = false;
                        break;
                    }
                    response_evidence.push(WorkingMemoryEvidence {
                        slice_id: hex::encode(expected_slice_id),
                        projected_ledger_seq: row.projected_ledger_seq,
                        source_facet: row.source_facet,
                        source_set_seq: row.source_set_seq,
                        segmentation_version: row.segmentation_version,
                        segment_metadata: row.segment_metadata,
                        byte_start,
                        byte_end,
                        source_digest: hex::encode(source_digest),
                        excerpt_digest: hex::encode(Sha256::digest(excerpt.as_bytes())),
                        source_identity: identity,
                        source_revision: revision,
                    });
                }
                let Some((source_identity, source_revision)) = claim_source else {
                    continue;
                };
                if !valid {
                    continue;
                }
                let lens_selection = LensSelection {
                    pack_id: run.pack_id.clone(),
                    pack_version: run.pack_version.clone(),
                    lens_id: claim.lens_id.clone(),
                    lens_version: claim.lens_version.clone(),
                };
                let Some(restricted_typed_fact) = typed_fact_claim_mode(
                    &claim.lens_id,
                    &claim.lens_version,
                    &claim.derivation_metadata,
                ) else {
                    continue;
                };
                let Ok(profile_namespace) =
                    twin_core::ProfileNamespace::new(&claim.profile_namespace)
                else {
                    continue;
                };
                let Ok(contract_digest): Result<[u8; 32], _> =
                    claim.lens_contract_digest.as_slice().try_into()
                else {
                    continue;
                };
                let expected_claim_id = if restricted_typed_fact {
                    if evidence_ids.len() != 1 || response_evidence.len() != 1 {
                        continue;
                    }
                    let (
                        ClaimEndpoint::Literal {
                            value: fact_subject,
                        },
                        ClaimEndpoint::Literal { value: fact_object },
                    ) = (&subject, &object)
                    else {
                        continue;
                    };
                    let (Ok(turn_ordinal), Ok(byte_start), Ok(byte_end)) = (
                        u32::try_from(claim.turn_ordinal),
                        u32::try_from(claim.byte_start),
                        u32::try_from(claim.byte_end),
                    ) else {
                        continue;
                    };
                    let Ok(derivation_depth) = u32::try_from(claim.derivation_depth) else {
                        continue;
                    };
                    let typed_slice = EvidenceSliceInput {
                        source_set_seq: claim.source_set_seq,
                        source_facet: claim.source_facet.clone(),
                        segmentation_version: TYPED_FACT_SEGMENTATION_VERSION.into(),
                        segment_metadata: serde_json::json!({
                            "turn_ordinal": turn_ordinal,
                            "turn_role": claim.turn_role.clone(),
                        }),
                        byte_start,
                        byte_end,
                    };
                    if evidence_slice_id(
                        request.filters.target_space,
                        &profile_namespace,
                        twin_core::EntityId::from_uuid(claim.entity_id),
                        &typed_slice,
                    ) != evidence_ids[0]
                    {
                        continue;
                    }
                    let fact = FactInput {
                        subject: fact_subject.clone(),
                        predicate: claim.predicate.clone(),
                        object: fact_object.clone(),
                        role: claim.role.clone(),
                        state: claim.fact_state.clone(),
                        event_time_start: claim.event_time_start,
                        event_time_end: claim.event_time_end,
                        turn_ordinal,
                        turn_role: claim.turn_role.clone(),
                        byte_start,
                        byte_end,
                        confidence: claim.confidence,
                    };
                    let parent = match &claim.parent_fact_id {
                        Some(parent) => match parent.as_slice().try_into() {
                            Ok(parent) => Some(parent),
                            Err(_) => continue,
                        },
                        None => None,
                    };
                    projected_typed_fact_id(
                        request.filters.target_space,
                        &profile_namespace,
                        twin_core::EntityId::from_uuid(claim.entity_id),
                        &run.pack_id,
                        &run.pack_version,
                        &claim.source_facet,
                        claim.source_set_seq,
                        &claim.projector_version,
                        &claim.extraction_version,
                        &claim.normalization_version,
                        &claim.rule_set_version,
                        contract_digest,
                        &fact,
                        &claim.derivation_kind,
                        derivation_depth,
                        parent.as_ref(),
                        claim.rule_id.as_deref(),
                    )
                } else {
                    let identity = ClaimInput {
                        subject: subject.clone(),
                        predicate: claim.predicate.clone(),
                        object: object.clone(),
                        state: claim.fact_state.clone(),
                        confidence: claim.confidence,
                        valid_time_start: claim.event_time_start,
                        valid_time_end: claim.event_time_end,
                        derivation_kind: claim.derivation_kind.clone(),
                        derivation_depth: u32::try_from(claim.derivation_depth)
                            .expect("validated nonnegative derivation depth"),
                        derivation_metadata: claim.derivation_metadata.clone(),
                        evidence_slice_ids: evidence_ids,
                    };
                    projected_claim_id(
                        request.filters.target_space,
                        &profile_namespace,
                        twin_core::EntityId::from_uuid(claim.entity_id),
                        &lens_selection,
                        contract_digest,
                        &claim.generator_version,
                        &identity,
                    )
                };
                if claim.claim_id != expected_claim_id {
                    continue;
                }
                output.push(WorkingMemoryClaim {
                    claim_id: hex::encode(claim.claim_id),
                    entity_id: twin_core::EntityId::from_uuid(claim.entity_id),
                    profile_namespace: claim.profile_namespace.clone(),
                    subject,
                    predicate: claim.predicate,
                    object,
                    state: claim.fact_state,
                    confidence: claim.confidence,
                    lens: lens_selection,
                    evidence_authority: "candidate_projection".into(),
                    projected_ledger_seq: claim.projected_ledger_seq,
                    source_set_seq: claim.source_set_seq,
                    source_digest: hex::encode(claim.source_digest),
                    excerpt_digest: hex::encode(claim.excerpt_digest),
                    evidence: response_evidence,
                    source: twin_query::SourceEvidence {
                        source_identity,
                        source_revision,
                        last_event_seq: claim.source_set_seq,
                    },
                    generator_version: claim.generator_version,
                    input_contract_version: claim.input_contract_version,
                    output_contract_version: claim.output_contract_version,
                    lens_contract_digest: hex::encode(claim.lens_contract_digest),
                    valid_time_start: claim.event_time_start,
                    valid_time_end: claim.event_time_end,
                    derivation_kind: claim.derivation_kind,
                    derivation_depth: claim.derivation_depth as u32,
                });
                if output.len() >= wanted {
                    break;
                }
            }
            if output.len() >= wanted || exhausted || over_candidate_budget {
                break;
            }
        }

        let mut truncation_reasons = Vec::new();
        if candidate_budget_truncated {
            truncation_reasons.push("max_candidates".into());
        }
        if output.len() > request.selector.max_claims as usize {
            output.truncate(request.selector.max_claims as usize);
            truncation_reasons.push("max_claims".into());
        }

        // A Working Memory Claim is entirely evidentiary candidate material.
        // Bound the compact JSON Claim envelopes as the explanation payload,
        // retaining the largest deterministic claim-id prefix that fits.
        let explanation_budget = request.budget.max_explanation_bytes as usize;
        let mut explanation_bytes = 2usize; // JSON array brackets.
        let mut explanation_claims = 0usize;
        for claim in &output {
            let claim_bytes = serde_json::to_vec(claim)
                .map_err(|error| StorageError::Serialization(error.to_string()))?
                .len();
            let separator = usize::from(explanation_claims > 0);
            if explanation_bytes
                .saturating_add(separator)
                .saturating_add(claim_bytes)
                > explanation_budget
            {
                break;
            }
            explanation_bytes += separator + claim_bytes;
            explanation_claims += 1;
        }
        if explanation_claims < output.len() {
            output.truncate(explanation_claims);
            truncation_reasons.push("max_explanation_bytes".into());
        }
        Ok((output, truncation_reasons))
    }
}

#[cfg(test)]
mod tests {
    use super::typed_fact_claim_mode;
    use crate::typed_fact_projection::{TYPED_FACT_COMPAT_LENS_ID, TYPED_FACT_COMPAT_LENS_VERSION};

    #[test]
    fn reserved_typed_fact_lens_and_internal_marker_must_match_bidirectionally() {
        let marked = serde_json::json!({"typed_fact_compatibility": true});
        let unmarked = serde_json::json!({"kind": "generic"});

        assert_eq!(
            typed_fact_claim_mode(
                TYPED_FACT_COMPAT_LENS_ID,
                TYPED_FACT_COMPAT_LENS_VERSION,
                &marked,
            ),
            Some(true)
        );
        assert_eq!(
            typed_fact_claim_mode("code:working-memory", "code:v1", &unmarked),
            Some(false)
        );
        assert_eq!(
            typed_fact_claim_mode(
                TYPED_FACT_COMPAT_LENS_ID,
                TYPED_FACT_COMPAT_LENS_VERSION,
                &unmarked,
            ),
            None,
            "a reserved Lens cannot fall back to generic Claim identity"
        );
        assert_eq!(
            typed_fact_claim_mode("code:working-memory", "code:v1", &marked),
            None,
            "a generic Lens cannot set the reserved compatibility marker"
        );
    }
}
