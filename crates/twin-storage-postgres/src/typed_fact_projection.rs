//! Restricted write boundary for disposable source-bound typed facts.
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use twin_core::{EntityId, ProfileNamespace, SpaceId};
use twin_domain_sdk::{
    FactInferenceRule, LensDeclaration, LensExecutionKind, PackManifest,
    check_manifest_compatibility,
};
use twin_query::LensSelection;
use uuid::Uuid;

use crate::claim_projection::{
    ClaimFanoutBound, EvidenceSliceInput, MAX_CLAIMS_PER_BATCH, enforce_claim_fanout_bound,
    evidence_slice_id,
};
use crate::digest::{
    advisory_key, canonical_jsonb_digest, postgres_timestamp_micros, postgres_timestamp_value,
};
use crate::lens_projection::{
    LensProjectionRunInput, ensure_lens_run_in_tx, lens_contract_digest, lens_projection_run_id,
    record_and_finalize_typed_lens_source_in_tx, typed_source_output_set,
};
use crate::{PostgresStore, StorageError};

pub const TYPED_FACT_COMPAT_LENS_ID: &str = "compat:typed-fact";
pub const TYPED_FACT_COMPAT_LENS_VERSION: &str = "compat:v1";
pub const TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION: &str = "compat:typed-fact-input-v1";
pub const TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION: &str = "compat:typed-fact-output-v1";
pub const TYPED_FACT_SEGMENTATION_VERSION: &str = "typed-fact-v1";

#[derive(Debug, Clone, PartialEq)]
pub struct FactInput {
    pub subject: serde_json::Value,
    pub predicate: String,
    pub object: serde_json::Value,
    pub role: Option<String>,
    pub state: String,
    pub event_time_start: Option<OffsetDateTime>,
    pub event_time_end: Option<OffsetDateTime>,
    pub turn_ordinal: u32,
    pub turn_role: String,
    pub byte_start: u32,
    pub byte_end: u32,
    pub confidence: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct FactProjectionBatch {
    pub manifest: PackManifest,
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub entity: EntityId,
    pub source_facet: String,
    pub source_set_seq: i64,
    pub projected_ledger_seq: i64,
    pub projector_version: String,
    pub extraction_version: String,
    pub normalization_version: String,
    pub facts: Vec<FactInput>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactProjectionReceipt {
    pub fact_ids: Vec<[u8; 32]>,
    pub derived_count: usize,
    pub source_digest: [u8; 32],
    pub projected_ledger_seq: i64,
}
#[derive(Clone)]
pub struct TypedFactProjectionStore {
    pool: PgPool,
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct PersistedFact {
    space_id: Uuid,
    profile_namespace: String,
    entity_id: Uuid,
    subject_value: serde_json::Value,
    predicate: String,
    object_value: serde_json::Value,
    role: Option<String>,
    fact_state: String,
    event_time_start: Option<OffsetDateTime>,
    event_time_end: Option<OffsetDateTime>,
    source_facet: String,
    source_set_seq: i64,
    source_digest: Vec<u8>,
    turn_ordinal: i32,
    turn_role: String,
    byte_start: i32,
    byte_end: i32,
    excerpt_digest: Vec<u8>,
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
    derivation_metadata: serde_json::Value,
    confidence: f64,
    derivation_kind: String,
    derivation_depth: i32,
    parent_fact_id: Option<Vec<u8>>,
    rule_id: Option<String>,
}

#[derive(sqlx::FromRow)]
struct OptionalTypedSourceProof {
    output_count: Option<i32>,
    output_claim_ids: Option<Vec<Vec<u8>>>,
}

fn persisted_fact_matches(actual: &PersistedFact, expected: &PersistedFact) -> bool {
    let mut actual = actual.clone();
    let mut expected = expected.clone();
    for fact in [&mut actual, &mut expected] {
        fact.subject_value =
            serde_json::Value::String(hex(&canonical_jsonb_digest(&fact.subject_value)));
        fact.object_value =
            serde_json::Value::String(hex(&canonical_jsonb_digest(&fact.object_value)));
        fact.derivation_metadata =
            serde_json::Value::String(hex(&canonical_jsonb_digest(&fact.derivation_metadata)));
    }
    actual == expected
}
#[async_trait]
pub trait TypedFactProjectionSink: Send + Sync {
    async fn project_fact_batch(
        &self,
        batch: &FactProjectionBatch,
    ) -> Result<FactProjectionReceipt, StorageError>;
    async fn finalize_fact_watermark(
        &self,
        batch: &FactProjectionBatch,
    ) -> Result<(), StorageError>;
}
impl PostgresStore {
    #[must_use]
    pub fn typed_fact_projection_store(&self) -> TypedFactProjectionStore {
        TypedFactProjectionStore {
            pool: self.pool.clone(),
        }
    }
}

fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}
fn hex(v: &[u8; 32]) -> String {
    v.iter().map(|b| format!("{b:02x}")).collect()
}
fn policy(b: &FactProjectionBatch) -> Result<&twin_domain_sdk::FactInferencePolicy, StorageError> {
    let report = check_manifest_compatibility(&b.manifest);
    if !report.compatible {
        return Err(StorageError::Validation(format!(
            "incompatible fact manifest: {:?}",
            report.reasons
        )));
    }
    if !b.manifest.profiles.iter().any(|p| p == b.profile.as_str()) {
        return Err(StorageError::Validation(
            "fact profile is undeclared".into(),
        ));
    }
    b.manifest.fact_inference_policy.as_ref().ok_or_else(|| {
        StorageError::Validation("manifest declares no fact inference policy".into())
    })
}

fn compat_lens(b: &FactProjectionBatch) -> Result<&LensDeclaration, StorageError> {
    let lens = b
        .manifest
        .lenses
        .iter()
        .find(|lens| {
            lens.lens_id == TYPED_FACT_COMPAT_LENS_ID
                && lens.lens_version == TYPED_FACT_COMPAT_LENS_VERSION
        })
        .ok_or_else(|| {
            StorageError::Validation("manifest declares no typed-fact compatibility Lens".into())
        })?;
    if lens.input_contract_version != TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION
        || lens.output_contract_version != TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION
        || lens.execution_kind != LensExecutionKind::Deterministic
    {
        return Err(StorageError::Validation(
            "typed-fact compatibility Lens contract mismatch".into(),
        ));
    }
    Ok(lens)
}
fn namespaced(b: &FactProjectionBatch, v: &str) -> bool {
    b.manifest
        .namespace_prefixes
        .iter()
        .any(|p| v.starts_with(p))
}
fn validate_batch(
    b: &FactProjectionBatch,
) -> Result<(&twin_domain_sdk::FactInferencePolicy, &LensDeclaration), StorageError> {
    let p = policy(b)?;
    let lens = compat_lens(b)?;
    for value in [
        &b.source_facet,
        &b.projector_version,
        &b.extraction_version,
        &b.normalization_version,
    ] {
        if value.trim().is_empty() || !namespaced(b, value) && value == &b.source_facet {
            return Err(StorageError::Validation(
                "blank or non-namespaced fact batch field".into(),
            ));
        }
    }
    if !b.manifest.state_facets.iter().any(|x| x == &b.source_facet) {
        return Err(StorageError::Validation(
            "source facet is not declared by manifest".into(),
        ));
    }
    if !lens
        .source_facets
        .iter()
        .any(|facet| facet == &b.source_facet)
    {
        return Err(StorageError::Validation(
            "fact source facet is not declared by the compatibility Lens".into(),
        ));
    }
    if b.source_set_seq < 1
        || b.projected_ledger_seq < b.source_set_seq
        || b.facts.len() > MAX_CLAIMS_PER_BATCH
    {
        return Err(StorageError::Validation(
            "invalid fact batch boundary".into(),
        ));
    }
    Ok((p, lens))
}

fn slice_input(b: &FactProjectionBatch, f: &FactInput) -> EvidenceSliceInput {
    EvidenceSliceInput {
        source_set_seq: b.source_set_seq,
        source_facet: b.source_facet.clone(),
        segmentation_version: TYPED_FACT_SEGMENTATION_VERSION.into(),
        segment_metadata: serde_json::json!({
            "turn_ordinal": f.turn_ordinal,
            "turn_role": f.turn_role
        }),
        byte_start: f.byte_start,
        byte_end: f.byte_end,
    }
}
fn content_key(f: &FactInput) -> String {
    serde_json::to_string(&(
        canonical_jsonb_digest(&f.subject),
        &f.predicate,
        canonical_jsonb_digest(&f.object),
        &f.role,
        &f.state,
        postgres_timestamp_micros(f.event_time_start),
        postgres_timestamp_micros(f.event_time_end),
        f.turn_ordinal,
        &f.turn_role,
        f.byte_start,
        f.byte_end,
    ))
    .expect("serializable fact")
}

fn typed_fact_lens_selection(b: &FactProjectionBatch) -> LensSelection {
    LensSelection {
        pack_id: b.manifest.pack_id.clone(),
        pack_version: b.manifest.pack_version.to_string(),
        lens_id: TYPED_FACT_COMPAT_LENS_ID.into(),
        lens_version: TYPED_FACT_COMPAT_LENS_VERSION.into(),
    }
}

fn typed_fact_contract_digest(b: &FactProjectionBatch) -> Result<[u8; 32], StorageError> {
    lens_contract_digest(&b.manifest, &typed_fact_lens_selection(b))
}

fn stable_id(
    b: &FactProjectionBatch,
    f: &FactInput,
    policy_version: &str,
    contract_digest: [u8; 32],
    derivation_depth: u32,
    parent: Option<&[u8; 32]>,
    rule: Option<&str>,
) -> [u8; 32] {
    projected_typed_fact_id(
        b.space,
        &b.profile,
        b.entity,
        &b.manifest.pack_id,
        &b.manifest.pack_version.to_string(),
        &b.source_facet,
        b.source_set_seq,
        &b.projector_version,
        &b.extraction_version,
        &b.normalization_version,
        policy_version,
        contract_digest,
        f,
        if derivation_depth == 0 {
            "extracted"
        } else {
            "derived"
        },
        derivation_depth,
        parent,
        rule,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn projected_typed_fact_id(
    space: SpaceId,
    profile: &ProfileNamespace,
    entity: EntityId,
    pack_id: &str,
    pack_version: &str,
    source_facet: &str,
    source_set_seq: i64,
    projector_version: &str,
    extraction_version: &str,
    normalization_version: &str,
    policy_version: &str,
    contract_digest: [u8; 32],
    f: &FactInput,
    derivation_kind: &str,
    derivation_depth: u32,
    parent: Option<&[u8; 32]>,
    rule: Option<&str>,
) -> [u8; 32] {
    let identity = serde_json::json!([
        "knowledge-twin/typed-fact-id/v3",
        space.as_uuid(),
        profile.as_str(),
        entity.as_uuid(),
        pack_id,
        pack_version,
        source_facet,
        source_set_seq,
        projector_version,
        extraction_version,
        normalization_version,
        policy_version,
        contract_digest,
        canonical_jsonb_digest(&f.subject),
        f.predicate,
        canonical_jsonb_digest(&f.object),
        f.role,
        f.state,
        postgres_timestamp_micros(f.event_time_start),
        postgres_timestamp_micros(f.event_time_end),
        f.turn_ordinal,
        f.turn_role,
        f.byte_start,
        f.byte_end,
        derivation_kind,
        derivation_depth,
        parent.map(hex),
        rule,
    ]);
    digest(&serde_json::to_string(&identity).expect("serializable fact identity"))
}
fn validate_fact(b: &FactProjectionBatch, f: &FactInput) -> Result<(), StorageError> {
    if !b.manifest.fact_predicates.iter().any(|x| x == &f.predicate)
        || !namespaced(b, &f.predicate)
        || f.role
            .as_ref()
            .is_some_and(|r| !namespaced(b, r) || !b.manifest.fact_roles.iter().any(|x| x == r))
        || !matches!(f.state.as_str(), "affirmed" | "negated" | "uncertain")
        || f.turn_role.trim().is_empty()
        || f.byte_end <= f.byte_start
        || !f.confidence.is_finite()
        || !(0.0..=1.0).contains(&f.confidence)
        || postgres_timestamp_micros(f.event_time_end)
            .zip(postgres_timestamp_micros(f.event_time_start))
            .is_some_and(|(e, s)| s >= e)
    {
        return Err(StorageError::Validation(
            "invalid or undeclared typed fact".into(),
        ));
    }
    Ok(())
}
type Derived = (FactInput, u32, Option<[u8; 32]>, Option<String>);
fn derive(
    b: &FactProjectionBatch,
    p: &twin_domain_sdk::FactInferencePolicy,
    contract_digest: [u8; 32],
) -> Result<Vec<Derived>, StorageError> {
    let mut output = Vec::new();
    let mut queued = HashSet::new();
    let mut queue = VecDeque::new();
    let mut normalized_inputs = BTreeMap::new();
    for f in &b.facts {
        validate_fact(b, f)?;
        normalized_inputs
            .entry(content_key(f))
            .and_modify(|existing: &mut FactInput| {
                if f.confidence > existing.confidence {
                    *existing = f.clone();
                }
            })
            .or_insert_with(|| f.clone());
    }
    for (key, fact) in normalized_inputs {
        queued.insert(key);
        queue.push_back((fact, 0, None, None));
    }
    let mut unique_derived = 0usize;
    while let Some((fact, depth, parent, rule)) = queue.pop_front() {
        let parent_id = stable_id(
            b,
            &fact,
            &p.policy_version,
            contract_digest,
            depth,
            parent.as_ref(),
            rule.as_deref(),
        );
        output.push((fact.clone(), depth, parent, rule));
        if depth >= p.max_derivation_depth {
            continue;
        }
        for r in &p.rules {
            let next = match r {
                FactInferenceRule::Subtype {
                    rule_id,
                    predicate,
                    child,
                    parent,
                } if fact.predicate == *predicate
                    && fact.object == serde_json::Value::String(child.clone()) =>
                {
                    let mut n = fact.clone();
                    n.object = serde_json::Value::String(parent.clone());
                    Some((n, rule_id.clone()))
                }
                FactInferenceRule::Inverse {
                    rule_id,
                    predicate,
                    inverse_predicate,
                } if fact.predicate == *predicate => {
                    let mut n = fact.clone();
                    std::mem::swap(&mut n.subject, &mut n.object);
                    n.predicate = inverse_predicate.clone();
                    Some((n, rule_id.clone()))
                }
                _ => None,
            };
            if let Some((next, rule_id)) = next {
                validate_fact(b, &next)?;
                if queued.insert(content_key(&next)) {
                    unique_derived += 1;
                    if unique_derived > p.max_derived_facts as usize {
                        return Err(StorageError::Validation(
                            "fact derivation bound exceeded".into(),
                        ));
                    }
                    queue.push_back((next, depth + 1, Some(parent_id), Some(rule_id)));
                }
            }
        }
    }
    output.sort_by_key(|(f, depth, parent, rule)| {
        stable_id(
            b,
            f,
            &p.policy_version,
            contract_digest,
            *depth,
            parent.as_ref(),
            rule.as_deref(),
        )
    });
    Ok(output)
}

fn validate_lens_output(
    b: &FactProjectionBatch,
    lens: &LensDeclaration,
    facts: &[Derived],
) -> Result<(), StorageError> {
    if facts.len() > lens.max_claims_per_batch as usize || facts.len() > MAX_CLAIMS_PER_BATCH {
        return Err(StorageError::Validation(
            "typed-fact compatibility Lens batch bound exceeded".into(),
        ));
    }
    let mut claims_per_slice = HashMap::new();
    for (fact, ..) in facts {
        if !lens
            .output_predicates
            .iter()
            .any(|predicate| predicate == &fact.predicate)
        {
            return Err(StorageError::Validation(
                "typed-fact predicate is not declared by the compatibility Lens".into(),
            ));
        }
        let slice = slice_input(b, fact);
        let slice_id = evidence_slice_id(b.space, &b.profile, b.entity, &slice);
        let count = claims_per_slice.entry(slice_id).or_insert(0_u32);
        *count = count.saturating_add(1);
        if *count > lens.max_claims_per_slice {
            return Err(StorageError::Validation(
                "typed-fact compatibility Lens per-slice bound exceeded".into(),
            ));
        }
    }
    Ok(())
}

struct ExpectedFact<'a> {
    batch: &'a FactProjectionBatch,
    lens: &'a LensDeclaration,
    policy_version: &'a str,
    generator_version: &'a str,
    contract_digest: [u8; 32],
    fact: &'a FactInput,
    depth: u32,
    parent: Option<&'a [u8; 32]>,
    rule: Option<&'a str>,
    source_digest: [u8; 32],
    excerpt_digest: [u8; 32],
}

fn expected_persisted_fact(expected: ExpectedFact<'_>) -> Result<PersistedFact, StorageError> {
    let ExpectedFact {
        batch: b,
        lens,
        policy_version,
        generator_version,
        contract_digest,
        fact,
        depth,
        parent,
        rule,
        source_digest,
        excerpt_digest,
    } = expected;
    Ok(PersistedFact {
        space_id: b.space.as_uuid(),
        profile_namespace: b.profile.as_str().to_owned(),
        entity_id: b.entity.as_uuid(),
        subject_value: fact.subject.clone(),
        predicate: fact.predicate.clone(),
        object_value: fact.object.clone(),
        role: fact.role.clone(),
        fact_state: fact.state.clone(),
        event_time_start: postgres_timestamp_value(fact.event_time_start),
        event_time_end: postgres_timestamp_value(fact.event_time_end),
        source_facet: b.source_facet.clone(),
        source_set_seq: b.source_set_seq,
        source_digest: source_digest.to_vec(),
        turn_ordinal: i32::try_from(fact.turn_ordinal)
            .map_err(|_| StorageError::Validation("turn ordinal overflow".into()))?,
        turn_role: fact.turn_role.clone(),
        byte_start: i32::try_from(fact.byte_start)
            .map_err(|_| StorageError::Validation("span overflow".into()))?,
        byte_end: i32::try_from(fact.byte_end)
            .map_err(|_| StorageError::Validation("span overflow".into()))?,
        excerpt_digest: excerpt_digest.to_vec(),
        projector_version: b.projector_version.clone(),
        extraction_version: b.extraction_version.clone(),
        normalization_version: b.normalization_version.clone(),
        rule_set_version: policy_version.to_owned(),
        lens_id: lens.lens_id.clone(),
        lens_version: lens.lens_version.clone(),
        generator_version: generator_version.to_owned(),
        input_contract_version: lens.input_contract_version.clone(),
        output_contract_version: lens.output_contract_version.clone(),
        lens_contract_digest: contract_digest.to_vec(),
        derivation_metadata: serde_json::json!({"typed_fact_compatibility": true}),
        confidence: fact.confidence,
        derivation_kind: if depth == 0 { "extracted" } else { "derived" }.into(),
        derivation_depth: i32::try_from(depth)
            .map_err(|_| StorageError::Validation("depth overflow".into()))?,
        parent_fact_id: parent.map(|id| id.to_vec()),
        rule_id: rule.map(str::to_owned),
    })
}

fn typed_fact_source_lock_key(
    b: &FactProjectionBatch,
    generator_version: &str,
    contract_digest: [u8; 32],
) -> i64 {
    let identity = serde_json::to_string(&(
        b.space.as_uuid(),
        b.profile.as_str(),
        TYPED_FACT_COMPAT_LENS_ID,
        TYPED_FACT_COMPAT_LENS_VERSION,
        generator_version,
        contract_digest,
        b.source_set_seq,
    ))
    .expect("serializable typed-fact source lock identity");
    advisory_key("typed-fact-source-output-v1", &identity)
}

async fn lock_typed_fact_source(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    b: &FactProjectionBatch,
    generator_version: &str,
    contract_digest: [u8; 32],
) -> Result<(), StorageError> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(typed_fact_source_lock_key(
            b,
            generator_version,
            contract_digest,
        ))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn require_completed_source_replay(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    b: &FactProjectionBatch,
    run: &LensProjectionRunInput,
    proposed_claim_ids: &HashMap<[u8; 32], HashSet<[u8; 32]>>,
) -> Result<(), StorageError> {
    let contract_digest = lens_contract_digest(&run.manifest, &run.lens)?;
    let proofs: Vec<OptionalTypedSourceProof> = sqlx::query_as(
        "SELECT proof.output_count,proof.output_claim_ids \
             FROM lens_projection_runs covered_run \
             JOIN lens_projection_coverage coverage ON coverage.run_id=covered_run.run_id \
             LEFT JOIN typed_fact_source_coverage proof \
               ON proof.run_id=coverage.run_id \
              AND proof.source_set_seq=coverage.source_set_seq \
             WHERE covered_run.space_id=$1 AND covered_run.profile_namespace=$2 \
               AND covered_run.pack_id=$3 AND covered_run.pack_version=$4 \
               AND covered_run.lens_id=$5 AND covered_run.lens_version=$6 \
               AND covered_run.generator_version=$7 \
               AND covered_run.input_contract_version=$8 \
               AND covered_run.output_contract_version=$9 \
               AND covered_run.lens_contract_digest=$10 \
               AND coverage.source_set_seq=$11",
    )
    .bind(b.space.as_uuid())
    .bind(b.profile.as_str())
    .bind(&run.lens.pack_id)
    .bind(&run.lens.pack_version)
    .bind(&run.lens.lens_id)
    .bind(&run.lens.lens_version)
    .bind(&run.generator_version)
    .bind(TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION)
    .bind(TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION)
    .bind(contract_digest.as_slice())
    .bind(b.source_set_seq)
    .fetch_all(&mut **tx)
    .await?;
    if proofs.is_empty() {
        return Ok(());
    }

    let proposed_members: Vec<([u8; 32], [u8; 32])> = proposed_claim_ids
        .iter()
        .flat_map(|(slice_id, claim_ids)| {
            claim_ids.iter().map(move |claim_id| (*claim_id, *slice_id))
        })
        .collect();
    let proposed_ids = typed_source_output_set(&proposed_members)?;
    let proposed_count =
        i32::try_from(proposed_ids.len()).expect("bounded typed source output count fits i32");
    for proof in proofs {
        let (Some(output_count), Some(output_claim_ids)) =
            (proof.output_count, proof.output_claim_ids)
        else {
            return Err(StorageError::Validation(
                "a covered typed-fact source is missing its frozen output proof; exact replay only"
                    .into(),
            ));
        };
        if output_count != proposed_count || output_claim_ids != proposed_ids {
            return Err(StorageError::Validation(
                "a completed typed-fact Lens source accepts exact replay only".into(),
            ));
        }
    }
    Ok(())
}

fn compat_lens_run(b: &FactProjectionBatch) -> Result<LensProjectionRunInput, StorageError> {
    let (policy, _) = validate_batch(b)?;
    Ok(LensProjectionRunInput {
        run_id: None,
        manifest: b.manifest.clone(),
        space: b.space,
        profile: b.profile.clone(),
        lens: typed_fact_lens_selection(b),
        generator_version: typed_fact_generator_version(
            &b.projector_version,
            &b.extraction_version,
            &b.normalization_version,
            &policy.policy_version,
        ),
        canonical_boundary_seq: b.projected_ledger_seq,
    })
}

pub fn typed_fact_projection_name(b: &FactProjectionBatch) -> String {
    compat_lens_run(b)
        .and_then(|run| lens_projection_run_id(&run))
        .map(|run_id| format!("lens:{}", hex::encode(run_id)))
        .unwrap_or_else(|_| "lens:invalid-typed-fact-compatibility-contract".into())
}
pub(crate) fn typed_fact_projection_key(
    projector: &str,
    extraction: &str,
    normalization: &str,
    policy: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"knowledge-twin/typed-fact-projection-key/v2\0");
    for value in [projector, extraction, normalization, policy] {
        let length = u64::try_from(value.len()).expect("version string length fits u64");
        hasher.update(length.to_be_bytes());
        hasher.update(value.as_bytes());
    }
    hex(&hasher.finalize().into())
}

#[must_use]
pub fn typed_fact_generator_version(
    projector: &str,
    extraction: &str,
    normalization: &str,
    policy: &str,
) -> String {
    format!(
        "typed_fact:{}",
        typed_fact_projection_key(projector, extraction, normalization, policy)
    )
}

#[async_trait]
impl TypedFactProjectionSink for TypedFactProjectionStore {
    async fn project_fact_batch(
        &self,
        b: &FactProjectionBatch,
    ) -> Result<FactProjectionReceipt, StorageError> {
        let (p, lens) = validate_batch(b)?;
        let contract_digest = typed_fact_contract_digest(b)?;
        let facts = derive(b, p, contract_digest)?;
        validate_lens_output(b, lens, &facts)?;
        let generator_version = typed_fact_generator_version(
            &b.projector_version,
            &b.extraction_version,
            &b.normalization_version,
            &p.policy_version,
        );
        let mut claim_ids_per_slice = HashMap::<[u8; 32], HashSet<[u8; 32]>>::new();
        for (fact, depth, parent, rule) in &facts {
            let slice = slice_input(b, fact);
            let slice_id = evidence_slice_id(b.space, &b.profile, b.entity, &slice);
            let claim_id = stable_id(
                b,
                fact,
                &p.policy_version,
                contract_digest,
                *depth,
                parent.as_ref(),
                rule.as_deref(),
            );
            claim_ids_per_slice
                .entry(slice_id)
                .or_default()
                .insert(claim_id);
        }
        let extracted = b
            .facts
            .iter()
            .map(content_key)
            .collect::<HashSet<_>>()
            .len();
        let mut tx = self.pool.begin().await?;
        let run = compat_lens_run(b)?;
        ensure_lens_run_in_tx(&mut tx, &run).await?;
        lock_typed_fact_source(&mut tx, b, &generator_version, contract_digest).await?;
        require_completed_source_replay(&mut tx, b, &run, &claim_ids_per_slice).await?;
        enforce_claim_fanout_bound(
            &mut tx,
            &ClaimFanoutBound {
                space: b.space,
                profile: &b.profile,
                lens_id: &lens.lens_id,
                lens_version: &lens.lens_version,
                generator_version: &generator_version,
                contract_digest,
                proposed_claim_ids: &claim_ids_per_slice,
                max_claims_per_slice: lens.max_claims_per_slice,
                violation: "typed-fact compatibility Lens per-slice bound exceeded across projection batches",
            },
        )
        .await?;
        let source:Option<serde_json::Value>=sqlx::query_scalar("SELECT payload->'value' FROM events WHERE ledger_sequence=$1 AND space_id=$2 AND profile_namespace=$3 AND entity_id=$4 AND event_type='entity_state_facet_set' AND payload->>'facet'=$5 AND pack_id=$6 AND pack_version=$7").bind(b.source_set_seq).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(&b.source_facet).bind(&b.manifest.pack_id).bind(b.manifest.pack_version.to_string()).fetch_optional(&mut *tx).await?;
        let text = source
            .ok_or_else(|| StorageError::NotFound("canonical fact source".into()))?
            .as_str()
            .ok_or_else(|| StorageError::Validation("fact source must be string".into()))?
            .to_owned();
        let source_digest = digest(&text);
        let canonical:i64=sqlx::query_scalar("SELECT COALESCE(MAX(ledger_sequence),0) FROM events WHERE space_id=$1 AND profile_namespace=$2").bind(b.space.as_uuid()).bind(b.profile.as_str()).fetch_one(&mut *tx).await?;
        if b.projected_ledger_seq > canonical {
            return Err(StorageError::Validation(
                "fact watermark exceeds canonical".into(),
            ));
        }
        let mut ids = Vec::new();
        for (f, depth, parent, rule) in &facts {
            let start = usize::try_from(f.byte_start)
                .map_err(|_| StorageError::Validation("fact span overflow".into()))?;
            let end = usize::try_from(f.byte_end)
                .map_err(|_| StorageError::Validation("fact span overflow".into()))?;
            let excerpt = text
                .get(start..end)
                .ok_or_else(|| StorageError::Validation("fact UTF-8 span invalid".into()))?;
            let id = stable_id(
                b,
                f,
                &p.policy_version,
                contract_digest,
                *depth,
                parent.as_ref(),
                rule.as_deref(),
            );
            let slice = slice_input(b, f);
            let slice_id = evidence_slice_id(b.space, &b.profile, b.entity, &slice);
            let excerpt_digest = digest(excerpt);
            let byte_start = i32::try_from(f.byte_start)
                .map_err(|_| StorageError::Validation("span overflow".into()))?;
            let byte_end = i32::try_from(f.byte_end)
                .map_err(|_| StorageError::Validation("span overflow".into()))?;
            sqlx::query("INSERT INTO evidence_slices (slice_id,space_id,profile_namespace,entity_id,source_facet,source_set_seq,segmentation_version,segment_metadata,byte_start,byte_end,source_digest,excerpt_digest,projected_ledger_seq) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT (slice_id) DO UPDATE SET projected_ledger_seq=LEAST(evidence_slices.projected_ledger_seq,EXCLUDED.projected_ledger_seq)")
                .bind(slice_id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(&slice.source_facet).bind(slice.source_set_seq).bind(&slice.segmentation_version).bind(&slice.segment_metadata).bind(byte_start).bind(byte_end).bind(source_digest.as_slice()).bind(excerpt_digest.as_slice()).bind(b.projected_ledger_seq).execute(&mut *tx).await?;
            let exact_slice: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM evidence_slices WHERE slice_id=$1 AND space_id=$2 AND profile_namespace=$3 AND entity_id=$4 AND source_facet=$5 AND source_set_seq=$6 AND segmentation_version=$7 AND segment_metadata=$8 AND byte_start=$9 AND byte_end=$10 AND source_digest=$11 AND excerpt_digest=$12)")
                .bind(slice_id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid()).bind(&slice.source_facet).bind(slice.source_set_seq).bind(&slice.segmentation_version).bind(&slice.segment_metadata).bind(byte_start).bind(byte_end).bind(source_digest.as_slice()).bind(excerpt_digest.as_slice()).fetch_one(&mut *tx).await?;
            if !exact_slice {
                return Err(StorageError::Validation(
                    "Evidence Slice stable-id collision or replay mismatch".into(),
                ));
            }
            let derivation_metadata = serde_json::json!({"typed_fact_compatibility": true});
            sqlx::query("INSERT INTO claims (claim_id,space_id,profile_namespace,entity_id,subject_kind,subject_payload,subject_value,predicate,object_kind,object_payload,object_value,role,fact_state,event_time_start,event_time_end,source_facet,source_set_seq,source_digest,turn_ordinal,turn_role,byte_start,byte_end,excerpt_digest,projector_version,extraction_version,normalization_version,rule_set_version,lens_id,lens_version,generator_version,input_contract_version,output_contract_version,lens_contract_digest,derivation_metadata,confidence,derivation_kind,derivation_depth,parent_fact_id,rule_id,projected_ledger_seq) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29,$30,$31,$32,$33,$34,$35,$36,$37,$38,$39,$40) ON CONFLICT (claim_id) DO UPDATE SET projected_ledger_seq=LEAST(claims.projected_ledger_seq,EXCLUDED.projected_ledger_seq)")
                .bind(id.as_slice()).bind(b.space.as_uuid()).bind(b.profile.as_str()).bind(b.entity.as_uuid())
                .bind("literal").bind(&f.subject).bind(&f.subject).bind(&f.predicate).bind("literal").bind(&f.object).bind(&f.object).bind(&f.role).bind(&f.state).bind(f.event_time_start).bind(f.event_time_end).bind(&b.source_facet).bind(b.source_set_seq).bind(source_digest.as_slice()).bind(i32::try_from(f.turn_ordinal).map_err(|_|StorageError::Validation("turn ordinal overflow".into()))?).bind(&f.turn_role).bind(byte_start).bind(byte_end).bind(excerpt_digest.as_slice()).bind(&b.projector_version).bind(&b.extraction_version).bind(&b.normalization_version).bind(&p.policy_version)
                .bind(&lens.lens_id).bind(&lens.lens_version).bind(&generator_version).bind(&lens.input_contract_version).bind(&lens.output_contract_version).bind(contract_digest.as_slice()).bind(&derivation_metadata).bind(f.confidence).bind(if *depth==0{"extracted"}else{"derived"}).bind(i32::try_from(*depth).map_err(|_|StorageError::Validation("depth overflow".into()))?).bind(parent.as_ref().map(|x|x.as_slice())).bind(rule).bind(b.projected_ledger_seq).execute(&mut *tx).await?;
            let persisted: Option<PersistedFact> = sqlx::query_as(
                "SELECT space_id, profile_namespace, entity_id, subject_value, predicate, \
                    object_value, role, fact_state, event_time_start, event_time_end, \
                    source_facet, source_set_seq, source_digest, turn_ordinal, turn_role, \
                    byte_start, byte_end, excerpt_digest, projector_version, extraction_version, \
                    normalization_version, rule_set_version, lens_id, lens_version, \
                    generator_version, input_contract_version, output_contract_version, \
                    lens_contract_digest, \
                    derivation_metadata, confidence, derivation_kind, derivation_depth, \
                    parent_fact_id, rule_id \
                 FROM claims WHERE claim_id = $1",
            )
            .bind(id.as_slice())
            .fetch_optional(&mut *tx)
            .await?;
            let expected = expected_persisted_fact(ExpectedFact {
                batch: b,
                lens,
                policy_version: &p.policy_version,
                generator_version: &generator_version,
                contract_digest,
                fact: f,
                depth: *depth,
                parent: parent.as_ref(),
                rule: rule.as_deref(),
                source_digest,
                excerpt_digest,
            })?;
            if !persisted
                .as_ref()
                .is_some_and(|actual| persisted_fact_matches(actual, &expected))
            {
                return Err(StorageError::Validation(
                    "typed fact stable-id collision or replay mismatch".into(),
                ));
            }
            sqlx::query("INSERT INTO claim_evidence_links (claim_id,slice_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(id.as_slice()).bind(slice_id.as_slice()).execute(&mut *tx).await?;
            let exact_links: bool = sqlx::query_scalar(
                "SELECT (SELECT COUNT(*)=1 FROM claim_evidence_links WHERE claim_id=$1) \
                 AND EXISTS (SELECT 1 FROM claim_evidence_links WHERE claim_id=$1 AND slice_id=$2)",
            )
            .bind(id.as_slice())
            .bind(slice_id.as_slice())
            .fetch_one(&mut *tx)
            .await?;
            if !exact_links {
                return Err(StorageError::Validation(
                    "typed fact evidence-link replay mismatch".into(),
                ));
            }
            ids.push(id);
        }
        tx.commit().await?;
        Ok(FactProjectionReceipt {
            fact_ids: ids,
            derived_count: facts.len().saturating_sub(extracted),
            source_digest,
            projected_ledger_seq: b.projected_ledger_seq,
        })
    }
    async fn finalize_fact_watermark(&self, b: &FactProjectionBatch) -> Result<(), StorageError> {
        let (policy, lens) = validate_batch(b)?;
        let contract_digest = typed_fact_contract_digest(b)?;
        let facts = derive(b, policy, contract_digest)?;
        validate_lens_output(b, lens, &facts)?;
        let generator_version = typed_fact_generator_version(
            &b.projector_version,
            &b.extraction_version,
            &b.normalization_version,
            &policy.policy_version,
        );
        let expected_ids: HashSet<Vec<u8>> = facts
            .iter()
            .map(|(fact, depth, parent, rule)| {
                stable_id(
                    b,
                    fact,
                    &policy.policy_version,
                    contract_digest,
                    *depth,
                    parent.as_ref(),
                    rule.as_deref(),
                )
                .to_vec()
            })
            .collect();
        let mut expected_claim_ids_per_slice = HashMap::<[u8; 32], HashSet<[u8; 32]>>::new();
        for (fact, depth, parent, rule) in &facts {
            let slice = slice_input(b, fact);
            let slice_id = evidence_slice_id(b.space, &b.profile, b.entity, &slice);
            expected_claim_ids_per_slice
                .entry(slice_id)
                .or_default()
                .insert(stable_id(
                    b,
                    fact,
                    &policy.policy_version,
                    contract_digest,
                    *depth,
                    parent.as_ref(),
                    rule.as_deref(),
                ));
        }

        let mut tx = self.pool.begin().await?;
        let run = compat_lens_run(b)?;
        ensure_lens_run_in_tx(&mut tx, &run).await?;
        lock_typed_fact_source(&mut tx, b, &generator_version, contract_digest).await?;
        require_completed_source_replay(&mut tx, b, &run, &expected_claim_ids_per_slice).await?;
        let source: Option<serde_json::Value> = sqlx::query_scalar(
            "SELECT payload->'value' FROM events WHERE ledger_sequence=$1 AND space_id=$2 \
             AND profile_namespace=$3 AND entity_id=$4 \
             AND event_type='entity_state_facet_set' AND payload->>'facet'=$5 \
             AND pack_id=$6 AND pack_version=$7",
        )
        .bind(b.source_set_seq)
        .bind(b.space.as_uuid())
        .bind(b.profile.as_str())
        .bind(b.entity.as_uuid())
        .bind(&b.source_facet)
        .bind(&b.manifest.pack_id)
        .bind(b.manifest.pack_version.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let text = source
            .ok_or_else(|| StorageError::NotFound("canonical fact source".into()))?
            .as_str()
            .ok_or_else(|| StorageError::Validation("fact source must be string".into()))?
            .to_owned();
        let source_digest = digest(&text);

        let persisted_ids: HashSet<Vec<u8>> = sqlx::query_scalar(
            "SELECT claim_id FROM claims WHERE space_id=$1 AND profile_namespace=$2 \
             AND entity_id=$3 AND source_set_seq=$4 AND lens_id=$5 AND lens_version=$6 \
             AND generator_version=$7 AND input_contract_version=$8 \
             AND output_contract_version=$9 AND lens_contract_digest=$10",
        )
        .bind(b.space.as_uuid())
        .bind(b.profile.as_str())
        .bind(b.entity.as_uuid())
        .bind(b.source_set_seq)
        .bind(&lens.lens_id)
        .bind(&lens.lens_version)
        .bind(&generator_version)
        .bind(&lens.input_contract_version)
        .bind(&lens.output_contract_version)
        .bind(contract_digest.as_slice())
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        if persisted_ids != expected_ids {
            return Err(StorageError::Validation(
                "typed-fact compatibility finalization requires the exact source output set".into(),
            ));
        }

        for (fact, depth, parent, rule) in &facts {
            let start = usize::try_from(fact.byte_start)
                .map_err(|_| StorageError::Validation("fact span overflow".into()))?;
            let end = usize::try_from(fact.byte_end)
                .map_err(|_| StorageError::Validation("fact span overflow".into()))?;
            let excerpt = text
                .get(start..end)
                .ok_or_else(|| StorageError::Validation("fact UTF-8 span invalid".into()))?;
            let excerpt_digest = digest(excerpt);
            let claim_id = stable_id(
                b,
                fact,
                &policy.policy_version,
                contract_digest,
                *depth,
                parent.as_ref(),
                rule.as_deref(),
            );
            let slice = slice_input(b, fact);
            let slice_id = evidence_slice_id(b.space, &b.profile, b.entity, &slice);
            let persisted: Option<PersistedFact> = sqlx::query_as(
                "SELECT space_id, profile_namespace, entity_id, subject_value, predicate, \
                    object_value, role, fact_state, event_time_start, event_time_end, \
                    source_facet, source_set_seq, source_digest, turn_ordinal, turn_role, \
                    byte_start, byte_end, excerpt_digest, projector_version, extraction_version, \
                    normalization_version, rule_set_version, lens_id, lens_version, \
                    generator_version, input_contract_version, output_contract_version, \
                    lens_contract_digest, \
                    derivation_metadata, confidence, derivation_kind, derivation_depth, \
                    parent_fact_id, rule_id \
                 FROM claims WHERE claim_id = $1",
            )
            .bind(claim_id.as_slice())
            .fetch_optional(&mut *tx)
            .await?;
            let expected = expected_persisted_fact(ExpectedFact {
                batch: b,
                lens,
                policy_version: &policy.policy_version,
                generator_version: &generator_version,
                contract_digest,
                fact,
                depth: *depth,
                parent: parent.as_ref(),
                rule: rule.as_deref(),
                source_digest,
                excerpt_digest,
            })?;
            if !persisted
                .as_ref()
                .is_some_and(|actual| persisted_fact_matches(actual, &expected))
            {
                return Err(StorageError::Validation(
                    "typed-fact finalization found a non-exact persisted Claim".into(),
                ));
            }

            let exact_evidence: bool = sqlx::query_scalar(
                "SELECT (SELECT COUNT(*)=1 FROM claim_evidence_links WHERE claim_id=$1) \
                 AND EXISTS (SELECT 1 FROM claims c \
                     JOIN claim_evidence_links cel ON cel.claim_id=c.claim_id \
                     JOIN evidence_slices s ON s.slice_id=cel.slice_id \
                     WHERE c.claim_id=$1 AND cel.slice_id=$2 \
                     AND c.projected_ledger_seq <= $3 AND s.projected_ledger_seq <= $3 \
                     AND s.space_id=$4 AND s.profile_namespace=$5 AND s.entity_id=$6 \
                     AND s.source_facet=$7 AND s.source_set_seq=$8 \
                     AND s.segmentation_version=$9 AND s.segment_metadata=$10 \
                     AND s.byte_start=$11 AND s.byte_end=$12 \
                     AND s.source_digest=$13 AND s.excerpt_digest=$14)",
            )
            .bind(claim_id.as_slice())
            .bind(slice_id.as_slice())
            .bind(b.projected_ledger_seq)
            .bind(b.space.as_uuid())
            .bind(b.profile.as_str())
            .bind(b.entity.as_uuid())
            .bind(&slice.source_facet)
            .bind(slice.source_set_seq)
            .bind(&slice.segmentation_version)
            .bind(&slice.segment_metadata)
            .bind(
                i32::try_from(slice.byte_start)
                    .map_err(|_| StorageError::Validation("span overflow".into()))?,
            )
            .bind(
                i32::try_from(slice.byte_end)
                    .map_err(|_| StorageError::Validation("span overflow".into()))?,
            )
            .bind(source_digest.as_slice())
            .bind(excerpt_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?;
            if !exact_evidence {
                return Err(StorageError::Validation(
                    "typed-fact finalization requires one exact Evidence Slice link per Claim"
                        .into(),
                ));
            }
        }

        let output_members: Vec<([u8; 32], [u8; 32])> = expected_claim_ids_per_slice
            .iter()
            .flat_map(|(slice_id, claim_ids)| {
                claim_ids.iter().map(move |claim_id| (*claim_id, *slice_id))
            })
            .collect();
        let receipt = record_and_finalize_typed_lens_source_in_tx(
            &mut tx,
            &run,
            b.source_set_seq,
            &output_members,
        )
        .await?;
        tx.commit().await?;
        if receipt.complete {
            Ok(())
        } else {
            Err(StorageError::Validation(format!(
                "typed-fact compatibility Lens coverage is incomplete ({}/{})",
                receipt.covered_source_count, receipt.eligible_source_count
            )))
        }
    }
}
