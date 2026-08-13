//! Complete-coverage bookkeeping for disposable Lens projections.
//!
//! The ledger remains authoritative: this module records only which eligible
//! canonical string-facet events a fixed Lens run has accounted for.
use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use twin_core::{ProfileNamespace, SpaceId};
use twin_domain_sdk::{PackManifest, check_manifest_compatibility};
use twin_query::LensSelection;

use crate::digest::advisory_key;
use crate::{PostgresStore, StorageError};

#[derive(Debug, Clone, PartialEq)]
pub struct LensProjectionRunInput {
    /// An optional caller-held deterministic identity.  When supplied it must
    /// match the metadata-derived identity, so metadata cannot be replayed
    /// under a stale or conflicting run id.
    pub run_id: Option<[u8; 32]>,
    pub manifest: PackManifest,
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub lens: LensSelection,
    pub generator_version: String,
    pub canonical_boundary_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LensProjectionRunReceipt {
    pub run_id: [u8; 32],
    pub canonical_boundary_seq: i64,
    pub eligible_source_count: i64,
    pub covered_source_count: i64,
    pub complete: bool,
}

#[derive(Clone)]
pub struct LensProjectionStore {
    pool: PgPool,
}

#[async_trait]
pub trait LensProjectionCoverageSink: Send + Sync {
    async fn create_or_replay_lens_run(
        &self,
        run: &LensProjectionRunInput,
    ) -> Result<LensProjectionRunReceipt, StorageError>;
    async fn record_lens_run_coverage(
        &self,
        run: &LensProjectionRunInput,
        source_set_seqs: &[i64],
    ) -> Result<LensProjectionRunReceipt, StorageError>;
    async fn finalize_lens_run(
        &self,
        run: &LensProjectionRunInput,
    ) -> Result<LensProjectionRunReceipt, StorageError>;
}

impl PostgresStore {
    #[must_use]
    pub fn lens_projection_store(&self) -> LensProjectionStore {
        LensProjectionStore {
            pool: self.pool.clone(),
        }
    }
}

struct Metadata {
    run_id: [u8; 32],
    contract_digest: [u8; 32],
    pack_id: String,
    pack_version: String,
    source_facets: Vec<String>,
    input_contract_version: String,
    output_contract_version: String,
}

#[derive(sqlx::FromRow)]
struct OptionalTypedSourceProof {
    output_count: Option<i32>,
    output_claim_ids: Option<Vec<Vec<u8>>>,
}

/// Canonical fingerprint of every behavior-affecting Lens declaration field.
/// Pack identity is included because namespaces are not an ownership registry.
pub(crate) fn lens_contract_digest(
    manifest: &PackManifest,
    selection: &LensSelection,
) -> Result<[u8; 32], StorageError> {
    if selection.pack_id != manifest.pack_id
        || selection.pack_version != manifest.pack_version.to_string()
    {
        return Err(StorageError::Validation(
            "Lens selection does not match its declaring Pack".into(),
        ));
    }
    let lens = manifest
        .lenses
        .iter()
        .find(|lens| {
            lens.lens_id == selection.lens_id && lens.lens_version == selection.lens_version
        })
        .ok_or_else(|| StorageError::Validation("undeclared Lens".into()))?;
    let source_facets: Vec<String> = lens
        .source_facets
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let output_predicates: Vec<String> = lens
        .output_predicates
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if source_facets.len() != lens.source_facets.len()
        || output_predicates.len() != lens.output_predicates.len()
    {
        return Err(StorageError::Validation(
            "Lens source facets and output predicates must be distinct".into(),
        ));
    }
    // The reserved typed-fact Lens executes the Pack's inference declaration;
    // a reused policy-version string with different rules or bounds is
    // therefore a different Lens contract. Rule order is retained because it
    // can determine parent/rule provenance when derivations converge.
    let interpretation_contract =
        if selection.lens_id == "compat:typed-fact" && selection.lens_version == "compat:v1" {
            // These vocabularies are sets for manifest compatibility, but
            // both directly control which typed inputs the writer accepts.
            // Bind their normalized values into the reserved Lens contract
            // alongside the inference policy so a same-version mutation
            // cannot share a run or mix an unrebuildable output set.
            let fact_predicates: Vec<String> = manifest
                .fact_predicates
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let fact_roles: Vec<String> = manifest
                .fact_roles
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            serde_json::json!({
                "fact_inference_policy": &manifest.fact_inference_policy,
                "fact_predicates": fact_predicates,
                "fact_roles": fact_roles,
            })
        } else {
            serde_json::Value::Null
        };
    let normalized = serde_json::json!([
        "knowledge-twin/lens-contract/v3",
        manifest.pack_id,
        manifest.pack_version.to_string(),
        lens.lens_id,
        lens.lens_version,
        lens.input_contract_version,
        lens.output_contract_version,
        lens.execution_kind,
        source_facets,
        output_predicates,
        lens.max_claims_per_slice,
        lens.max_claims_per_batch,
        interpretation_contract,
    ]);
    Ok(Sha256::digest(
        serde_json::to_vec(&normalized)
            .map_err(|error| StorageError::Serialization(error.to_string()))?,
    )
    .into())
}

fn metadata(run: &LensProjectionRunInput) -> Result<Metadata, StorageError> {
    if !check_manifest_compatibility(&run.manifest).compatible
        || run.lens.pack_id != run.manifest.pack_id
        || run.lens.pack_version != run.manifest.pack_version.to_string()
        || !run
            .manifest
            .profiles
            .iter()
            .any(|p| p == run.profile.as_str())
        || run.generator_version.trim().is_empty()
        || run.canonical_boundary_seq < 0
    {
        return Err(StorageError::Validation("invalid Lens run metadata".into()));
    }
    let lens = run
        .manifest
        .lenses
        .iter()
        .find(|lens| lens.lens_id == run.lens.lens_id && lens.lens_version == run.lens.lens_version)
        .ok_or_else(|| StorageError::Validation("undeclared Lens run".into()))?;
    let contract_digest = lens_contract_digest(&run.manifest, &run.lens)?;
    let source_facets: Vec<String> = lens
        .source_facets
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if source_facets.len() != lens.source_facets.len() {
        return Err(StorageError::Validation(
            "Lens source facets must be distinct".into(),
        ));
    }
    let run_id = Sha256::digest(
        serde_json::to_string(&serde_json::json!([
            run.space.as_uuid(),
            run.profile.as_str(),
            run.manifest.pack_id,
            run.manifest.pack_version.to_string(),
            contract_digest,
            run.generator_version,
            run.canonical_boundary_seq,
        ]))
        .map_err(|error| StorageError::Serialization(error.to_string()))?
        .as_bytes(),
    )
    .into();
    if run.run_id.is_some_and(|supplied| supplied != run_id) {
        return Err(StorageError::Validation(
            "Lens run identity conflicts with supplied metadata".into(),
        ));
    }
    Ok(Metadata {
        run_id,
        contract_digest,
        pack_id: run.manifest.pack_id.clone(),
        pack_version: run.manifest.pack_version.to_string(),
        source_facets,
        input_contract_version: lens.input_contract_version.clone(),
        output_contract_version: lens.output_contract_version.clone(),
    })
}

pub fn lens_projection_run_id(run: &LensProjectionRunInput) -> Result<[u8; 32], StorageError> {
    Ok(metadata(run)?.run_id)
}

fn watermark_name(metadata: &Metadata) -> String {
    format!("lens:{}", hex::encode(metadata.run_id))
}

fn reject_reserved_public_run(run: &LensProjectionRunInput) -> Result<(), StorageError> {
    if run.lens.lens_id == "compat:typed-fact" {
        return Err(StorageError::Validation(
            "the typed-fact compatibility Lens is restricted to its typed projection writer".into(),
        ));
    }
    Ok(())
}

async fn check_boundary(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
) -> Result<(), StorageError> {
    let canonical: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(ledger_sequence), 0) FROM events WHERE space_id=$1 AND profile_namespace=$2",
    )
    .bind(run.space.as_uuid())
    .bind(run.profile.as_str())
    .fetch_one(&mut **tx)
    .await?;
    if run.canonical_boundary_seq > canonical {
        return Err(StorageError::Validation(
            "Lens run boundary exceeds canonical ledger".into(),
        ));
    }
    Ok(())
}

async fn ensure_run(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
    metadata: &Metadata,
) -> Result<(), StorageError> {
    check_boundary(tx, run).await?;
    // A Pack/Lens version names one declaration across every space and
    // profile.  Keep the lock and conflict lookup global to that natural key
    // so concurrent projectors cannot establish profile-local variants of the
    // same public contract.
    let natural_identity = serde_json::to_string(&(
        &metadata.pack_id,
        &metadata.pack_version,
        &run.lens.lens_id,
        &run.lens.lens_version,
    ))
    .map_err(|error| StorageError::Serialization(error.to_string()))?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(advisory_key("lens-contract-v1", &natural_identity))
        .execute(&mut **tx)
        .await?;
    let conflicting_contract: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM lens_projection_runs WHERE pack_id=$1 \
         AND pack_version=$2 AND lens_id=$3 AND lens_version=$4 \
         AND lens_contract_digest<>$5)",
    )
    .bind(&metadata.pack_id)
    .bind(&metadata.pack_version)
    .bind(&run.lens.lens_id)
    .bind(&run.lens.lens_version)
    .bind(metadata.contract_digest.as_slice())
    .fetch_one(&mut **tx)
    .await?;
    if conflicting_contract {
        return Err(StorageError::Validation(
            "a Pack/Lens version cannot be replayed with a different declaration".into(),
        ));
    }
    sqlx::query("INSERT INTO lens_projection_runs (run_id,space_id,profile_namespace,pack_id,pack_version,lens_id,lens_version,generator_version,input_contract_version,output_contract_version,lens_contract_digest,declared_source_facets,canonical_boundary_seq) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT (run_id) DO NOTHING")
        .bind(metadata.run_id.as_slice()).bind(run.space.as_uuid()).bind(run.profile.as_str())
        .bind(&metadata.pack_id).bind(&metadata.pack_version)
        .bind(&run.lens.lens_id).bind(&run.lens.lens_version).bind(&run.generator_version)
        .bind(&metadata.input_contract_version).bind(&metadata.output_contract_version)
        .bind(metadata.contract_digest.as_slice()).bind(&metadata.source_facets).bind(run.canonical_boundary_seq).execute(&mut **tx).await?;
    let exact: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM lens_projection_runs WHERE run_id=$1 AND space_id=$2 AND profile_namespace=$3 AND pack_id=$4 AND pack_version=$5 AND lens_id=$6 AND lens_version=$7 AND generator_version=$8 AND input_contract_version=$9 AND output_contract_version=$10 AND lens_contract_digest=$11 AND declared_source_facets=$12 AND canonical_boundary_seq=$13)")
        .bind(metadata.run_id.as_slice()).bind(run.space.as_uuid()).bind(run.profile.as_str())
        .bind(&metadata.pack_id).bind(&metadata.pack_version)
        .bind(&run.lens.lens_id).bind(&run.lens.lens_version).bind(&run.generator_version)
        .bind(&metadata.input_contract_version).bind(&metadata.output_contract_version)
        .bind(metadata.contract_digest.as_slice()).bind(&metadata.source_facets).bind(run.canonical_boundary_seq).fetch_one(&mut **tx).await?;
    if !exact {
        return Err(StorageError::Validation(
            "Lens run identity replay metadata conflicts".into(),
        ));
    }
    Ok(())
}

async fn counts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
    metadata: &Metadata,
) -> Result<(i64, i64), StorageError> {
    sqlx::query_as("SELECT COUNT(*) AS eligible, COUNT(c.source_set_seq) AS covered FROM events e LEFT JOIN lens_projection_coverage c ON c.run_id=$1 AND c.source_set_seq=e.ledger_sequence WHERE e.space_id=$2 AND e.profile_namespace=$3 AND e.ledger_sequence <= $4 AND e.event_type='entity_state_facet_set' AND e.entity_id IS NOT NULL AND jsonb_typeof(e.payload->'value')='string' AND e.payload->>'facet'=ANY($5) AND e.pack_id=$6 AND e.pack_version=$7")
        .bind(metadata.run_id.as_slice()).bind(run.space.as_uuid()).bind(run.profile.as_str())
        .bind(run.canonical_boundary_seq).bind(&metadata.source_facets)
        .bind(&metadata.pack_id).bind(&metadata.pack_version)
        .fetch_one(&mut **tx).await.map_err(Into::into)
}

async fn receipt(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
    metadata: &Metadata,
) -> Result<LensProjectionRunReceipt, StorageError> {
    let (eligible_source_count, covered_source_count) = counts(tx, run, metadata).await?;
    let complete: bool =
        sqlx::query_scalar("SELECT ready FROM lens_projection_run_readiness WHERE run_id=$1")
            .bind(metadata.run_id.as_slice())
            .fetch_one(&mut **tx)
            .await?;
    Ok(LensProjectionRunReceipt {
        run_id: metadata.run_id,
        canonical_boundary_seq: run.canonical_boundary_seq,
        eligible_source_count,
        covered_source_count,
        complete,
    })
}

fn normalized_sources(source_set_seqs: &[i64]) -> Vec<i64> {
    source_set_seqs
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

async fn record_coverage(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
    metadata: &Metadata,
    sources: &[i64],
) -> Result<(), StorageError> {
    let eligible: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE ledger_sequence=ANY($1) AND space_id=$2 AND profile_namespace=$3 AND ledger_sequence <= $4 AND event_type='entity_state_facet_set' AND entity_id IS NOT NULL AND jsonb_typeof(payload->'value')='string' AND payload->>'facet'=ANY($5) AND pack_id=$6 AND pack_version=$7")
        .bind(sources).bind(run.space.as_uuid()).bind(run.profile.as_str()).bind(run.canonical_boundary_seq).bind(&metadata.source_facets)
        .bind(&metadata.pack_id).bind(&metadata.pack_version).fetch_one(&mut **tx).await?;
    if eligible
        != i64::try_from(sources.len())
            .map_err(|_| StorageError::Validation("too many coverage sources".into()))?
    {
        return Err(StorageError::Validation(
            "Lens coverage source is not eligible for this exact run".into(),
        ));
    }
    if !sources.is_empty() {
        sqlx::query("INSERT INTO lens_projection_coverage (run_id,source_set_seq) SELECT $1, unnest($2::bigint[]) ON CONFLICT DO NOTHING")
            .bind(metadata.run_id.as_slice()).bind(sources).execute(&mut **tx).await?;
    }
    Ok(())
}

async fn finalize_run(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
    metadata: &Metadata,
) -> Result<LensProjectionRunReceipt, StorageError> {
    let (eligible, covered) = counts(tx, run, metadata).await?;
    if eligible == covered {
        if run.lens.lens_id == "compat:typed-fact" && run.lens.lens_version == "compat:v1" {
            let invalid_proof: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM lens_projection_coverage lpc \
                 LEFT JOIN typed_fact_source_coverage proof \
                   ON proof.run_id=lpc.run_id AND proof.source_set_seq=lpc.source_set_seq \
                 WHERE lpc.run_id=$1 AND (proof.run_id IS NULL \
                   OR proof.output_count<>(SELECT COUNT(*) FROM typed_fact_source_membership member \
                       WHERE member.run_id=lpc.run_id AND member.source_set_seq=lpc.source_set_seq) \
                   OR proof.output_claim_ids<>ARRAY(SELECT member.claim_id \
                       FROM typed_fact_source_membership member \
                       WHERE member.run_id=lpc.run_id AND member.source_set_seq=lpc.source_set_seq \
                       ORDER BY member.claim_id) \
                   OR EXISTS (SELECT 1 FROM typed_fact_source_membership member \
                       WHERE member.run_id=lpc.run_id AND member.source_set_seq=lpc.source_set_seq \
                       AND (SELECT COUNT(*) FROM claim_evidence_links link \
                            WHERE link.claim_id=member.claim_id)<>1)))",
            )
            .bind(metadata.run_id.as_slice())
            .fetch_one(&mut **tx)
            .await?;
            if invalid_proof {
                return Err(StorageError::Validation(
                    "typed-fact Lens coverage has no exact source output proof".into(),
                ));
            }
        }
        sqlx::query(
            "UPDATE lens_projection_runs SET complete=TRUE WHERE run_id=$1 AND complete=FALSE",
        )
        .bind(metadata.run_id.as_slice())
        .execute(&mut **tx)
        .await?;
        let canonical: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(ledger_sequence),0) FROM events WHERE space_id=$1 AND profile_namespace=$2")
            .bind(run.space.as_uuid()).bind(run.profile.as_str()).fetch_one(&mut **tx).await?;
        sqlx::query("INSERT INTO projection_watermarks (projection_name,space_id,profile_namespace,canonical_ledger_seq,projected_ledger_seq) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (projection_name,space_id,profile_namespace) DO UPDATE SET canonical_ledger_seq=EXCLUDED.canonical_ledger_seq, projected_ledger_seq=EXCLUDED.projected_ledger_seq, updated_at=clock_timestamp()")
            .bind(watermark_name(metadata)).bind(run.space.as_uuid()).bind(run.profile.as_str()).bind(canonical).bind(run.canonical_boundary_seq).execute(&mut **tx).await?;
    } else {
        sqlx::query("UPDATE lens_projection_runs SET complete=FALSE WHERE run_id=$1")
            .bind(metadata.run_id.as_slice())
            .execute(&mut **tx)
            .await?;
        sqlx::query(
            "DELETE FROM projection_watermarks WHERE projection_name=$1 AND space_id=$2 AND profile_namespace=$3",
        )
        .bind(watermark_name(metadata))
        .bind(run.space.as_uuid())
        .bind(run.profile.as_str())
        .execute(&mut **tx)
        .await?;
    }
    receipt(tx, run, metadata).await
}

/// Normalize and fingerprint a typed source's exact Claim/Slice membership.
/// Claim IDs are the set identity; every Claim must have exactly one Slice.
pub(crate) fn typed_source_output_set(
    members: &[([u8; 32], [u8; 32])],
) -> Result<Vec<Vec<u8>>, StorageError> {
    let mut normalized = BTreeMap::<[u8; 32], [u8; 32]>::new();
    for (claim_id, slice_id) in members {
        if normalized
            .insert(*claim_id, *slice_id)
            .is_some_and(|existing| existing != *slice_id)
        {
            return Err(StorageError::Validation(
                "one typed Fact cannot freeze more than one Evidence Slice".into(),
            ));
        }
    }
    if normalized.len() > 10_000 {
        return Err(StorageError::Validation(
            "typed source output proof exceeds 10,000 Facts".into(),
        ));
    }
    Ok(normalized.keys().map(|id| id.to_vec()).collect())
}

/// Atomically freeze one typed source's exact output proof, record its generic
/// Lens coverage, and advance the run only when every eligible source is
/// covered by an intact proof.
pub(crate) async fn record_and_finalize_typed_lens_source_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
    source_set_seq: i64,
    members: &[([u8; 32], [u8; 32])],
) -> Result<LensProjectionRunReceipt, StorageError> {
    let metadata = metadata(run)?;
    if run.lens.lens_id != "compat:typed-fact" || run.lens.lens_version != "compat:v1" {
        return Err(StorageError::Validation(
            "typed source output proof requires the reserved compatibility Lens".into(),
        ));
    }
    let sources = [source_set_seq];
    let claim_ids = typed_source_output_set(members)?;
    let normalized_members: BTreeMap<[u8; 32], [u8; 32]> = members.iter().copied().collect();
    ensure_run(tx, run, &metadata).await?;
    let existing_proof: Option<OptionalTypedSourceProof> = sqlx::query_as(
        "SELECT proof.output_count,proof.output_claim_ids \
         FROM lens_projection_coverage coverage \
         LEFT JOIN typed_fact_source_coverage proof \
           ON proof.run_id=coverage.run_id AND proof.source_set_seq=coverage.source_set_seq \
         WHERE coverage.run_id=$1 AND coverage.source_set_seq=$2",
    )
    .bind(metadata.run_id.as_slice())
    .bind(source_set_seq)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(proof) = existing_proof
        && (proof.output_count
            != Some(
                i32::try_from(claim_ids.len()).expect("bounded typed source output count fits i32"),
            )
            || proof.output_claim_ids.as_ref() != Some(&claim_ids))
    {
        return Err(StorageError::Validation(
            "covered typed-fact source has no matching frozen output proof; exact replay only"
                .into(),
        ));
    }
    record_coverage(tx, run, &metadata, &sources).await?;
    sqlx::query(
        "INSERT INTO typed_fact_source_coverage \
         (run_id,source_set_seq,output_count,output_claim_ids) \
         VALUES ($1,$2,$3,$4) ON CONFLICT (run_id,source_set_seq) DO NOTHING",
    )
    .bind(metadata.run_id.as_slice())
    .bind(source_set_seq)
    .bind(i32::try_from(claim_ids.len()).expect("bounded typed source output count fits i32"))
    .bind(&claim_ids)
    .execute(&mut **tx)
    .await?;
    let exact_proof: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM typed_fact_source_coverage \
         WHERE run_id=$1 AND source_set_seq=$2 AND output_count=$3 \
           AND output_claim_ids=$4)",
    )
    .bind(metadata.run_id.as_slice())
    .bind(source_set_seq)
    .bind(i32::try_from(claim_ids.len()).expect("bounded typed source output count fits i32"))
    .bind(&claim_ids)
    .fetch_one(&mut **tx)
    .await?;
    if !exact_proof {
        return Err(StorageError::Validation(
            "covered typed-fact source accepts exact output replay only".into(),
        ));
    }
    if !normalized_members.is_empty() {
        let member_claim_ids: Vec<Vec<u8>> = normalized_members
            .keys()
            .map(|claim_id| claim_id.to_vec())
            .collect();
        let member_slice_ids: Vec<Vec<u8>> = normalized_members
            .values()
            .map(|slice_id| slice_id.to_vec())
            .collect();
        sqlx::query(
            "INSERT INTO typed_fact_source_membership \
             (run_id,source_set_seq,claim_id,slice_id) \
             SELECT $1,$2,input.claim_id,input.slice_id \
             FROM unnest($3::bytea[],$4::bytea[]) AS input(claim_id,slice_id) \
             ON CONFLICT DO NOTHING",
        )
        .bind(metadata.run_id.as_slice())
        .bind(source_set_seq)
        .bind(&member_claim_ids)
        .bind(&member_slice_ids)
        .execute(&mut **tx)
        .await?;
    }
    let persisted_members: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT claim_id,slice_id FROM typed_fact_source_membership \
         WHERE run_id=$1 AND source_set_seq=$2 ORDER BY claim_id",
    )
    .bind(metadata.run_id.as_slice())
    .bind(source_set_seq)
    .fetch_all(&mut **tx)
    .await?;
    let expected_members: Vec<(Vec<u8>, Vec<u8>)> = normalized_members
        .into_iter()
        .map(|(claim_id, slice_id)| (claim_id.to_vec(), slice_id.to_vec()))
        .collect();
    if persisted_members != expected_members {
        return Err(StorageError::Validation(
            "covered typed-fact source has conflicting Claim/Slice membership".into(),
        ));
    }
    finalize_run(tx, run, &metadata).await
}

/// Establish an incomplete run and its global declaration fingerprint inside
/// a restricted writer's transaction, without recording coverage.
pub(crate) async fn ensure_lens_run_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &LensProjectionRunInput,
) -> Result<(), StorageError> {
    let metadata = metadata(run)?;
    ensure_run(tx, run, &metadata).await
}

#[async_trait]
impl LensProjectionCoverageSink for LensProjectionStore {
    async fn create_or_replay_lens_run(
        &self,
        run: &LensProjectionRunInput,
    ) -> Result<LensProjectionRunReceipt, StorageError> {
        reject_reserved_public_run(run)?;
        let metadata = metadata(run)?;
        let mut tx = self.pool.begin().await?;
        ensure_run(&mut tx, run, &metadata).await?;
        let receipt = receipt(&mut tx, run, &metadata).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    async fn record_lens_run_coverage(
        &self,
        run: &LensProjectionRunInput,
        source_set_seqs: &[i64],
    ) -> Result<LensProjectionRunReceipt, StorageError> {
        reject_reserved_public_run(run)?;
        let metadata = metadata(run)?;
        let sources = normalized_sources(source_set_seqs);
        let mut tx = self.pool.begin().await?;
        ensure_run(&mut tx, run, &metadata).await?;
        record_coverage(&mut tx, run, &metadata, &sources).await?;
        let receipt = receipt(&mut tx, run, &metadata).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    async fn finalize_lens_run(
        &self,
        run: &LensProjectionRunInput,
    ) -> Result<LensProjectionRunReceipt, StorageError> {
        reject_reserved_public_run(run)?;
        let metadata = metadata(run)?;
        let mut tx = self.pool.begin().await?;
        ensure_run(&mut tx, run, &metadata).await?;
        let receipt = finalize_run(&mut tx, run, &metadata).await?;
        tx.commit().await?;
        Ok(receipt)
    }
}
