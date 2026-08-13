//! Restricted, disposable candidate Claim projection API.
//!
//! This type deliberately exposes no canonical append or mutation capability.
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use twin_core::{EntityId, ProfileNamespace, SpaceId};
use twin_domain_sdk::{LensExecutionKind, PackManifest, check_manifest_compatibility};
use twin_query::{ClaimEndpoint, LensSelection};

use crate::digest::{advisory_key, canonical_jsonb_digest, postgres_timestamp_micros};
use crate::lens_projection::lens_contract_digest;
use crate::typed_fact_projection::TYPED_FACT_COMPAT_LENS_ID;
use crate::{PostgresStore, StorageError};

pub(crate) const MAX_CLAIMS_PER_BATCH: usize = 10_000;
/// Bound the amplification of one admitted Claim during evidence
/// revalidation. The writer and read path both enforce this limit so corrupt
/// projection rows fail closed rather than creating an unbounded task view.
pub(crate) const MAX_EVIDENCE_SLICES_PER_CLAIM: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceSliceInput {
    pub source_set_seq: i64,
    pub source_facet: String,
    pub segmentation_version: String,
    pub segment_metadata: serde_json::Value,
    pub byte_start: u32,
    pub byte_end: u32,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ReferentInput {
    pub slice_id: [u8; 32],
    pub normalized_mention: String,
    pub candidate_entity_id: Option<EntityId>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimInput {
    pub subject: ClaimEndpoint,
    pub predicate: String,
    pub object: ClaimEndpoint,
    pub state: String,
    pub confidence: f64,
    pub valid_time_start: Option<time::OffsetDateTime>,
    pub valid_time_end: Option<time::OffsetDateTime>,
    pub derivation_kind: String,
    pub derivation_depth: u32,
    pub derivation_metadata: serde_json::Value,
    pub evidence_slice_ids: Vec<[u8; 32]>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimProjectionBatch {
    pub manifest: PackManifest,
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub entity: EntityId,
    pub lens: LensSelection,
    /// The kind of executor that emitted this batch.  It must match the exact
    /// Lens declaration; declarations are contracts, not routing hints.
    pub execution_kind: LensExecutionKind,
    pub generator_version: String,
    pub projected_ledger_seq: i64,
    pub slices: Vec<EvidenceSliceInput>,
    pub referents: Vec<ReferentInput>,
    pub claims: Vec<ClaimInput>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimProjectionReceipt {
    pub claim_ids: Vec<[u8; 32]>,
    pub slice_ids: Vec<[u8; 32]>,
    pub referent_ids: Vec<[u8; 32]>,
    pub projected_ledger_seq: i64,
}
/// Stable identities are public so a caller can use a Referent endpoint in a
/// later Claim without guessing an implementation detail.
#[must_use]
pub fn evidence_slice_id(
    space: SpaceId,
    profile: &ProfileNamespace,
    entity: EntityId,
    s: &EvidenceSliceInput,
) -> [u8; 32] {
    digest(&serde_json::json!([
        space.as_uuid(),
        profile.as_str(),
        entity.as_uuid(),
        s.source_set_seq,
        s.source_facet,
        s.segmentation_version,
        canonical_jsonb_digest(&s.segment_metadata),
        s.byte_start,
        s.byte_end
    ]))
}
#[must_use]
pub fn referent_id(
    space: SpaceId,
    profile: &ProfileNamespace,
    slice_id: [u8; 32],
    normalized_mention: &str,
) -> [u8; 32] {
    digest(&serde_json::json!([
        space.as_uuid(),
        profile.as_str(),
        slice_id,
        normalized_mention
    ]))
}
#[derive(Clone)]
pub struct ClaimProjectionStore {
    pool: PgPool,
}
#[async_trait]
pub trait ClaimProjectionSink: Send + Sync {
    async fn project_claim_batch(
        &self,
        batch: &ClaimProjectionBatch,
    ) -> Result<ClaimProjectionReceipt, StorageError>;
}
impl PostgresStore {
    #[must_use]
    pub fn claim_projection_store(&self) -> ClaimProjectionStore {
        ClaimProjectionStore {
            pool: self.pool.clone(),
        }
    }
}

fn digest(value: &serde_json::Value) -> [u8; 32] {
    Sha256::digest(
        serde_json::to_string(value)
            .expect("claim identity")
            .as_bytes(),
    )
    .into()
}
fn endpoint(e: &ClaimEndpoint) -> (&'static str, serde_json::Value) {
    match e {
        ClaimEndpoint::Entity { entity_id } => (
            "entity",
            serde_json::json!({"entity_id":entity_id.as_uuid()}),
        ),
        ClaimEndpoint::Referent { referent_id } => {
            ("referent", serde_json::json!({"referent_id":referent_id}))
        }
        ClaimEndpoint::Concept {
            namespace,
            id,
            version,
        } => (
            "concept",
            serde_json::json!({"namespace":namespace,"id":id,"version":version}),
        ),
        ClaimEndpoint::Literal { value } => ("literal", value.clone()),
    }
}

fn canonical_evidence_ids(ids: &[[u8; 32]]) -> Vec<[u8; 32]> {
    let mut canonical = ids.to_vec();
    canonical.sort_unstable();
    canonical.dedup();
    canonical
}

fn claim_id(b: &ClaimProjectionBatch, c: &ClaimInput, contract_digest: [u8; 32]) -> [u8; 32] {
    projected_claim_id(
        b.space,
        &b.profile,
        b.entity,
        &b.lens,
        contract_digest,
        &b.generator_version,
        c,
    )
}

pub(crate) fn projected_claim_id(
    space: SpaceId,
    profile: &ProfileNamespace,
    entity: EntityId,
    lens: &LensSelection,
    contract_digest: [u8; 32],
    generator_version: &str,
    c: &ClaimInput,
) -> [u8; 32] {
    let (subject_kind, subject_payload) = endpoint(&c.subject);
    let (object_kind, object_payload) = endpoint(&c.object);
    let evidence_slice_ids = canonical_evidence_ids(&c.evidence_slice_ids);
    digest(&serde_json::json!([
        space.as_uuid(),
        profile.as_str(),
        entity.as_uuid(),
        lens.pack_id,
        lens.pack_version,
        lens.lens_id,
        lens.lens_version,
        contract_digest,
        generator_version,
        subject_kind,
        canonical_jsonb_digest(&subject_payload),
        c.predicate,
        object_kind,
        canonical_jsonb_digest(&object_payload),
        c.state,
        postgres_timestamp_micros(c.valid_time_start),
        postgres_timestamp_micros(c.valid_time_end),
        c.derivation_kind,
        c.derivation_depth,
        canonical_jsonb_digest(&c.derivation_metadata),
        evidence_slice_ids
    ]))
}

fn namespaced(value: &str) -> bool {
    !value.trim().is_empty() && value.contains(':')
}

/// Enforce one Lens generator's global Claim fan-out for every Evidence Slice.
///
/// The transaction-scoped advisory locks serialize all cooperating writers for
/// the exact `(space, profile, Lens, generator, Slice)` keys. The subsequent
/// read therefore observes a previously waiting writer's commit under
/// PostgreSQL's default READ COMMITTED isolation. Lock keys are acquired in a
/// global order so multi-Slice batches cannot deadlock each other.
pub(crate) struct ClaimFanoutBound<'a> {
    pub space: SpaceId,
    pub profile: &'a ProfileNamespace,
    pub lens_id: &'a str,
    pub lens_version: &'a str,
    pub generator_version: &'a str,
    pub contract_digest: [u8; 32],
    pub proposed_claim_ids: &'a HashMap<[u8; 32], HashSet<[u8; 32]>>,
    pub max_claims_per_slice: u32,
    pub violation: &'static str,
}

pub(crate) async fn enforce_claim_fanout_bound(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    bound: &ClaimFanoutBound<'_>,
) -> Result<(), StorageError> {
    let mut lock_keys = bound
        .proposed_claim_ids
        .keys()
        .map(|slice_id| {
            let identity = serde_json::to_string(&(
                bound.space.as_uuid(),
                bound.profile.as_str(),
                bound.lens_id,
                bound.lens_version,
                bound.generator_version,
                bound.contract_digest,
                slice_id,
            ))
            .expect("serializable Claim fan-out lock identity");
            advisory_key("claim-fanout-v1", &identity)
        })
        .collect::<Vec<_>>();
    lock_keys.sort_unstable();
    lock_keys.dedup();
    for lock_key in lock_keys {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(lock_key)
            .execute(&mut **tx)
            .await?;
    }

    let slice_ids = bound
        .proposed_claim_ids
        .keys()
        .map(|slice_id| slice_id.to_vec())
        .collect::<Vec<_>>();
    let existing: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT cel.slice_id, c.claim_id FROM claims c \
             JOIN claim_evidence_links cel ON cel.claim_id=c.claim_id \
             WHERE c.space_id=$1 AND c.profile_namespace=$2 AND c.lens_id=$3 \
             AND c.lens_version=$4 AND c.generator_version=$5 \
             AND c.lens_contract_digest=$6 AND cel.slice_id=ANY($7::bytea[])",
    )
    .bind(bound.space.as_uuid())
    .bind(bound.profile.as_str())
    .bind(bound.lens_id)
    .bind(bound.lens_version)
    .bind(bound.generator_version)
    .bind(bound.contract_digest.as_slice())
    .bind(&slice_ids)
    .fetch_all(&mut **tx)
    .await?;
    let mut existing_by_slice = HashMap::<Vec<u8>, HashSet<Vec<u8>>>::new();
    for (slice_id, claim_id) in existing {
        existing_by_slice
            .entry(slice_id)
            .or_default()
            .insert(claim_id);
    }

    let limit = usize::try_from(bound.max_claims_per_slice)
        .map_err(|_| StorageError::Validation("Claim fan-out bound overflow".into()))?;
    for (slice_id, proposed) in bound.proposed_claim_ids {
        let mut combined = existing_by_slice
            .remove(slice_id.as_slice())
            .unwrap_or_default();
        let existing_count = combined.len();
        combined.extend(proposed.iter().map(|claim_id| claim_id.to_vec()));

        // A byte-for-byte replay adds no Slice/Claim association and remains
        // valid even if legacy data already exceeded a newly tightened bound.
        if combined.len() > limit && combined.len() > existing_count {
            return Err(StorageError::Validation(bound.violation.into()));
        }
    }
    Ok(())
}

async fn registered(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    space: SpaceId,
    profile: &ProfileNamespace,
    entity: EntityId,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM current_entities WHERE space_id=$1 AND profile_namespace=$2 AND entity_id=$3)")
        .bind(space.as_uuid()).bind(profile.as_str()).bind(entity.as_uuid()).fetch_one(&mut **tx).await?)
}

async fn validate_endpoint(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    e: &ClaimEndpoint,
    space: SpaceId,
    profile: &ProfileNamespace,
) -> Result<(), StorageError> {
    match e {
        ClaimEndpoint::Entity { entity_id } => {
            if !registered(tx, space, profile, *entity_id).await? {
                Err(StorageError::Validation(
                    "Claim Entity endpoint is not registered in this space/profile".into(),
                ))
            } else {
                Ok(())
            }
        }
        ClaimEndpoint::Referent { referent_id } => {
            let bytes = hex::decode(referent_id)
                .map_err(|_| StorageError::Validation("invalid Referent endpoint id".into()))?;
            if bytes.len() != 32 || hex::encode(&bytes) != *referent_id {
                return Err(StorageError::Validation(
                    "Referent endpoint id must be canonical lowercase SHA-256 hex".into(),
                ));
            }
            let found: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM referents r JOIN evidence_slices s ON s.slice_id=r.slice_id WHERE r.referent_id=$1 AND r.space_id=$2 AND r.profile_namespace=$3 AND s.space_id=$2 AND s.profile_namespace=$3)")
                .bind(bytes).bind(space.as_uuid()).bind(profile.as_str()).fetch_one(&mut **tx).await?;
            if found {
                Ok(())
            } else {
                Err(StorageError::Validation(
                    "Claim Referent endpoint is not persisted in this space/profile".into(),
                ))
            }
        }
        ClaimEndpoint::Concept {
            namespace,
            id,
            version,
        } if namespaced(namespace) && !id.trim().is_empty() && !version.trim().is_empty() => Ok(()),
        ClaimEndpoint::Concept { .. } => Err(StorageError::Validation(
            "Claim Concept endpoint must be namespaced and versioned".into(),
        )),
        ClaimEndpoint::Literal { .. } => Ok(()),
    }
}

#[async_trait]
impl ClaimProjectionSink for ClaimProjectionStore {
    async fn project_claim_batch(
        &self,
        b: &ClaimProjectionBatch,
    ) -> Result<ClaimProjectionReceipt, StorageError> {
        if b.lens.lens_id == TYPED_FACT_COMPAT_LENS_ID {
            return Err(StorageError::Validation(
                "the typed-fact compatibility Lens is reserved for its restricted writer".into(),
            ));
        }
        if b.lens.pack_id != b.manifest.pack_id
            || b.lens.pack_version != b.manifest.pack_version.to_string()
        {
            return Err(StorageError::Validation(
                "Claim Lens selection does not match its declaring Pack".into(),
            ));
        }
        let report = check_manifest_compatibility(&b.manifest);
        if !report.compatible {
            return Err(StorageError::Validation(
                "incompatible Claim manifest".into(),
            ));
        }
        if !b.manifest.profiles.iter().any(|p| p == b.profile.as_str()) {
            return Err(StorageError::Validation(
                "Claim profile is not declared by the manifest".into(),
            ));
        }
        let lens = b
            .manifest
            .lenses
            .iter()
            .find(|l| l.lens_id == b.lens.lens_id && l.lens_version == b.lens.lens_version)
            .ok_or_else(|| StorageError::Validation("undeclared Lens".into()))?;
        let contract_digest = lens_contract_digest(&b.manifest, &b.lens)?;
        if b.execution_kind != lens.execution_kind {
            return Err(StorageError::Validation(
                "Claim execution kind does not match Lens declaration".into(),
            ));
        }
        if b.claims.len() > lens.max_claims_per_batch as usize
            || b.claims.len() > MAX_CLAIMS_PER_BATCH
            || b.claims.iter().any(|claim| {
                claim.evidence_slice_ids.is_empty()
                    || claim.evidence_slice_ids.len() > MAX_EVIDENCE_SLICES_PER_CLAIM
            })
            || b.generator_version.trim().is_empty()
            || b.projected_ledger_seq < 1
        {
            return Err(StorageError::Validation(
                "Claim batch exceeds declared contract".into(),
            ));
        }
        let slice_id_set: HashSet<_> = b
            .slices
            .iter()
            .map(|s| evidence_slice_id(b.space, &b.profile, b.entity, s))
            .collect();
        if slice_id_set.len() != b.slices.len() {
            return Err(StorageError::Validation(
                "duplicate Evidence Slice identity in Claim batch".into(),
            ));
        }
        let referent_id_set: HashSet<_> = b
            .referents
            .iter()
            .map(|r| referent_id(b.space, &b.profile, r.slice_id, &r.normalized_mention))
            .collect();
        if referent_id_set.len() != b.referents.len() {
            return Err(StorageError::Validation(
                "duplicate Referent identity in Claim batch".into(),
            ));
        }
        let claim_id_set: HashSet<_> = b
            .claims
            .iter()
            .map(|c| claim_id(b, c, contract_digest))
            .collect();
        if claim_id_set.len() != b.claims.len() {
            return Err(StorageError::Validation(
                "duplicate Claim identity in Claim batch".into(),
            ));
        }
        let mut claim_ids_per_slice = HashMap::<[u8; 32], HashSet<[u8; 32]>>::new();
        for claim in &b.claims {
            let unique_evidence: HashSet<_> = claim.evidence_slice_ids.iter().copied().collect();
            if unique_evidence.len() != claim.evidence_slice_ids.len() {
                return Err(StorageError::Validation(
                    "Claim evidence slice IDs must be unique".into(),
                ));
            }
            let id = claim_id(b, claim, contract_digest);
            for slice_id in unique_evidence {
                claim_ids_per_slice.entry(slice_id).or_default().insert(id);
            }
        }
        if claim_ids_per_slice
            .values()
            .any(|claim_ids| claim_ids.len() > lens.max_claims_per_slice as usize)
        {
            return Err(StorageError::Validation(
                "Lens per-slice Claim bound exceeded".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        enforce_claim_fanout_bound(
            &mut tx,
            &ClaimFanoutBound {
                space: b.space,
                profile: &b.profile,
                lens_id: &b.lens.lens_id,
                lens_version: &b.lens.lens_version,
                generator_version: &b.generator_version,
                contract_digest,
                proposed_claim_ids: &claim_ids_per_slice,
                max_claims_per_slice: lens.max_claims_per_slice,
                violation: "Lens per-slice Claim bound exceeded across projection batches",
            },
        )
        .await?;
        let canonical: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(ledger_sequence),0) FROM events WHERE space_id=$1 AND profile_namespace=$2")
            .bind(b.space.as_uuid()).bind(b.profile.as_str()).fetch_one(&mut *tx).await?;
        if b.projected_ledger_seq > canonical {
            return Err(StorageError::Validation(
                "Claim boundary exceeds canonical ledger".into(),
            ));
        }
        if !registered(&mut tx, b.space, &b.profile, b.entity).await? {
            return Err(StorageError::Validation(
                "Claim owner is not registered in this space/profile".into(),
            ));
        }
        let mut slice_ids = Vec::new();
        for s in &b.slices {
            if !lens.source_facets.contains(&s.source_facet)
                || !namespaced(&s.source_facet)
                || s.segmentation_version.trim().is_empty()
                || s.byte_end <= s.byte_start
                || s.source_set_seq > b.projected_ledger_seq
            {
                return Err(StorageError::Validation("invalid Lens slice".into()));
            }
            let text: Option<String>=sqlx::query_scalar("SELECT payload->>'value' FROM events WHERE ledger_sequence=$1 AND space_id=$2 AND profile_namespace=$3 AND entity_id=$4 AND event_type='entity_state_facet_set' AND payload->>'facet'=$5 AND jsonb_typeof(payload->'value')='string' AND pack_id=$6 AND pack_version=$7").bind(s.source_set_seq).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(&s.source_facet).bind(&b.manifest.pack_id).bind(b.manifest.pack_version.to_string()).fetch_optional(&mut *tx).await?;
            let text =
                text.ok_or_else(|| StorageError::NotFound("canonical Claim source".into()))?;
            let excerpt = text
                .get(s.byte_start as usize..s.byte_end as usize)
                .ok_or_else(|| StorageError::Validation("invalid UTF-8 evidence span".into()))?;
            let id = evidence_slice_id(b.space, &b.profile, b.entity, s);
            sqlx::query("INSERT INTO evidence_slices (slice_id,space_id,profile_namespace,entity_id,source_facet,source_set_seq,segmentation_version,segment_metadata,byte_start,byte_end,source_digest,excerpt_digest,projected_ledger_seq) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT (slice_id) DO UPDATE SET projected_ledger_seq=LEAST(evidence_slices.projected_ledger_seq,EXCLUDED.projected_ledger_seq)").bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(&s.source_facet).bind(s.source_set_seq).bind(&s.segmentation_version).bind(&s.segment_metadata).bind(s.byte_start as i32).bind(s.byte_end as i32).bind(Sha256::digest(text.as_bytes()).as_slice()).bind(Sha256::digest(excerpt.as_bytes()).as_slice()).bind(b.projected_ledger_seq).execute(&mut *tx).await?;
            let exact: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM evidence_slices WHERE slice_id=$1 AND space_id=$2 AND profile_namespace=$3 AND entity_id=$4 AND source_facet=$5 AND source_set_seq=$6 AND segmentation_version=$7 AND segment_metadata=$8 AND byte_start=$9 AND byte_end=$10 AND source_digest=$11 AND excerpt_digest=$12)").bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(&s.source_facet).bind(s.source_set_seq).bind(&s.segmentation_version).bind(&s.segment_metadata).bind(s.byte_start as i32).bind(s.byte_end as i32).bind(Sha256::digest(text.as_bytes()).as_slice()).bind(Sha256::digest(excerpt.as_bytes()).as_slice()).fetch_one(&mut *tx).await?;
            if !exact {
                return Err(StorageError::Validation(
                    "Evidence Slice stable-id replay mismatch".into(),
                ));
            }
            slice_ids.push(id);
        }
        let mut referent_ids = Vec::new();
        for r in &b.referents {
            if r.normalized_mention.trim().is_empty() || !slice_ids.contains(&r.slice_id) {
                return Err(StorageError::Validation("invalid scoped Referent".into()));
            }
            if let Some(candidate) = r.candidate_entity_id
                && !registered(&mut tx, b.space, &b.profile, candidate).await?
            {
                return Err(StorageError::Validation(
                    "Referent candidate Entity is not registered in this space/profile".into(),
                ));
            }
            let id = referent_id(b.space, &b.profile, r.slice_id, &r.normalized_mention);
            sqlx::query("INSERT INTO referents (referent_id,space_id,profile_namespace,slice_id,normalized_mention,candidate_entity_id) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (referent_id) DO NOTHING").bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(r.slice_id.as_slice()).bind(&r.normalized_mention).bind(r.candidate_entity_id.map(|x|x.as_uuid())).execute(&mut *tx).await?;
            let exact: bool=sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM referents WHERE referent_id=$1 AND space_id=$2 AND profile_namespace=$3 AND slice_id=$4 AND normalized_mention=$5 AND candidate_entity_id IS NOT DISTINCT FROM $6)").bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(r.slice_id.as_slice()).bind(&r.normalized_mention).bind(r.candidate_entity_id.map(|x|x.as_uuid())).fetch_one(&mut *tx).await?;
            if !exact {
                return Err(StorageError::Validation(
                    "Referent stable-id replay mismatch".into(),
                ));
            }
            referent_ids.push(id);
        }
        let mut ids = Vec::new();
        for c in &b.claims {
            if !lens.output_predicates.contains(&c.predicate)
                || c.evidence_slice_ids.is_empty()
                || c.state.trim().is_empty()
                || !matches!(c.state.as_str(), "affirmed" | "negated" | "uncertain")
                || c.derivation_kind != "extracted"
                || c.derivation_depth != 0
                || !c.confidence.is_finite()
                || !(0.0..=1.0).contains(&c.confidence)
                || postgres_timestamp_micros(c.valid_time_end)
                    .zip(postgres_timestamp_micros(c.valid_time_start))
                    .is_some_and(|(e, s)| s >= e)
            {
                return Err(StorageError::Validation("invalid Claim".into()));
            }
            let requested_evidence: HashSet<[u8; 32]> =
                c.evidence_slice_ids.iter().copied().collect();
            if requested_evidence.len() != c.evidence_slice_ids.len() {
                return Err(StorageError::Validation(
                    "Claim evidence slice IDs must be unique".into(),
                ));
            }
            for e in &c.evidence_slice_ids {
                if !slice_ids.contains(e) {
                    return Err(StorageError::Validation(
                        "Claim evidence must belong to this batch".into(),
                    ));
                }
            }
            validate_endpoint(&mut tx, &c.subject, b.space, &b.profile).await?;
            validate_endpoint(&mut tx, &c.object, b.space, &b.profile).await?;
            let (sk, sp) = endpoint(&c.subject);
            let (ok, op) = endpoint(&c.object);
            let canonical_evidence = canonical_evidence_ids(&c.evidence_slice_ids);
            let slice = canonical_evidence[0];
            let id = claim_id(b, c, contract_digest);
            let result=sqlx::query("INSERT INTO claims (claim_id,space_id,profile_namespace,entity_id,subject_kind,subject_payload,subject_value,predicate,object_kind,object_payload,object_value,fact_state,event_time_start,event_time_end,source_facet,source_set_seq,source_digest,turn_ordinal,turn_role,byte_start,byte_end,excerpt_digest,projector_version,extraction_version,normalization_version,rule_set_version,lens_id,lens_version,generator_version,input_contract_version,output_contract_version,lens_contract_digest,derivation_metadata,confidence,derivation_kind,derivation_depth,projected_ledger_seq) SELECT $1,$2,$3,$4,$5,$6,$6,$7,$8,$9,$9,$10,$11,$12,s.source_facet,s.source_set_seq,s.source_digest,0,'claim',s.byte_start,s.byte_end,s.excerpt_digest,$13,$14,$15,$17,$16,$17,$13,$14,$15,$18,$19,$20,$21,$22,$23 FROM evidence_slices s WHERE s.slice_id=$24 ON CONFLICT (claim_id) DO UPDATE SET projected_ledger_seq=LEAST(claims.projected_ledger_seq,EXCLUDED.projected_ledger_seq)").bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(sk).bind(&sp).bind(&c.predicate).bind(ok).bind(&op).bind(&c.state).bind(c.valid_time_start).bind(c.valid_time_end).bind(&b.generator_version).bind(&lens.input_contract_version).bind(&lens.output_contract_version).bind(&b.lens.lens_id).bind(&b.lens.lens_version).bind(contract_digest.as_slice()).bind(&c.derivation_metadata).bind(c.confidence).bind(&c.derivation_kind).bind(c.derivation_depth as i32).bind(b.projected_ledger_seq).bind(slice.as_slice()).execute(&mut *tx).await?;
            if result.rows_affected() == 0 {
                let present: bool =
                    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM claims WHERE claim_id=$1)")
                        .bind(id.as_slice())
                        .fetch_one(&mut *tx)
                        .await?;
                if !present {
                    return Err(StorageError::Validation(
                        "Claim source slice does not exist".into(),
                    ));
                }
            }
            let exact: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM claims c JOIN evidence_slices s ON s.slice_id=$23 WHERE c.claim_id=$1 AND c.space_id=$2 AND c.profile_namespace=$3 AND c.entity_id=$4 AND c.subject_kind=$5 AND c.subject_payload=$6 AND c.subject_value=$6 AND c.predicate=$7 AND c.object_kind=$8 AND c.object_payload=$9 AND c.object_value=$9 AND c.fact_state=$10 AND c.event_time_start IS NOT DISTINCT FROM $11 AND c.event_time_end IS NOT DISTINCT FROM $12 AND c.source_facet=s.source_facet AND c.source_set_seq=s.source_set_seq AND c.source_digest=s.source_digest AND c.turn_ordinal=0 AND c.turn_role='claim' AND c.byte_start=s.byte_start AND c.byte_end=s.byte_end AND c.excerpt_digest=s.excerpt_digest AND c.projector_version=$13 AND c.extraction_version=$14 AND c.normalization_version=$15 AND c.rule_set_version=$17 AND c.lens_id=$16 AND c.lens_version=$17 AND c.generator_version=$13 AND c.input_contract_version=$14 AND c.output_contract_version=$15 AND c.lens_contract_digest=$18 AND c.derivation_metadata=$19 AND c.confidence=$20 AND c.derivation_kind=$21 AND c.derivation_depth=$22 AND c.parent_fact_id IS NULL AND c.rule_id IS NULL)")
                .bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(sk).bind(&sp).bind(&c.predicate).bind(ok).bind(&op).bind(&c.state).bind(c.valid_time_start).bind(c.valid_time_end).bind(&b.generator_version).bind(&lens.input_contract_version).bind(&lens.output_contract_version).bind(&b.lens.lens_id).bind(&b.lens.lens_version).bind(contract_digest.as_slice()).bind(&c.derivation_metadata).bind(c.confidence).bind(&c.derivation_kind).bind(c.derivation_depth as i32).bind(slice.as_slice()).fetch_one(&mut *tx).await?;
            if !exact {
                return Err(StorageError::Validation(
                    "Claim stable-id replay mismatch".into(),
                ));
            }
            for evidence in &canonical_evidence {
                sqlx::query("INSERT INTO claim_evidence_links (claim_id,slice_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(id.as_slice()).bind(evidence.as_slice()).execute(&mut *tx).await?;
            }
            let exact_links: bool = sqlx::query_scalar(
                "SELECT NOT EXISTS (SELECT slice_id FROM claim_evidence_links WHERE claim_id=$1 EXCEPT SELECT unnest($2::bytea[])) AND NOT EXISTS (SELECT unnest($2::bytea[]) EXCEPT SELECT slice_id FROM claim_evidence_links WHERE claim_id=$1)",
            )
            .bind(id.as_slice())
            .bind(
                canonical_evidence
                    .iter()
                    .map(|slice_id| slice_id.to_vec())
                    .collect::<Vec<_>>(),
            )
            .fetch_one(&mut *tx)
            .await?;
            if !exact_links {
                return Err(StorageError::Validation(
                    "Claim evidence link replay mismatch".into(),
                ));
            }
            ids.push(id);
        }
        tx.commit().await?;
        Ok(ClaimProjectionReceipt {
            claim_ids: ids,
            slice_ids,
            referent_ids,
            projected_ledger_seq: b.projected_ledger_seq,
        })
    }
}
