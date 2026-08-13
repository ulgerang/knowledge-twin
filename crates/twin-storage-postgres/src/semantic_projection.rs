//! Restricted write boundary for rebuildable semantic memory projections.

use std::collections::HashSet;
use std::fmt::Write as _;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use twin_core::{EntityId, ProfileNamespace, SpaceId};
use twin_query::SemanticQueryTerms;

use crate::{PostgresStore, StorageError};

/// One deterministic memory unit and its normalized local embedding.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticMemoryUnitInput {
    pub unit_kind: String,
    pub unit_ordinal: u32,
    pub body: String,
    pub embedding: Vec<f32>,
}

/// A version-pinned projection batch for one canonical string facet event.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticProjectionBatch {
    pub pack_id: String,
    pub pack_version: String,
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub entity: EntityId,
    pub source_facet: String,
    pub source_set_seq: i64,
    pub projected_ledger_seq: i64,
    pub projector_version: String,
    pub memory_unit_policy: String,
    pub model_provider: String,
    pub model_name: String,
    pub model_revision: String,
    pub units: Vec<SemanticMemoryUnitInput>,
}

/// Evidence returned by one projection-only write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticProjectionReceipt {
    pub unit_ids: Vec<[u8; 32]>,
    pub dimension: usize,
    pub source_input_digest: [u8; 32],
    pub projected_ledger_seq: i64,
}

/// A deliberately restricted handle: it exposes no canonical event,
/// assertion, or relation write method.
#[derive(Clone)]
pub struct SemanticProjectionStore {
    pool: PgPool,
}

/// Narrow sink contract suitable for a projection worker.
#[async_trait]
pub trait SemanticProjectionSink: Send + Sync {
    async fn project_semantic_batch(
        &self,
        batch: &SemanticProjectionBatch,
    ) -> Result<SemanticProjectionReceipt, StorageError>;

    async fn finalize_semantic_watermark(
        &self,
        batch: &SemanticProjectionBatch,
    ) -> Result<(), StorageError>;
}

impl PostgresStore {
    /// Return a cloneable handle that can write only disposable semantic rows.
    #[must_use]
    pub fn semantic_projection_store(&self) -> SemanticProjectionStore {
        SemanticProjectionStore {
            pool: self.pool.clone(),
        }
    }
}

fn nonblank(field: &'static str, value: &str) -> Result<(), StorageError> {
    if value.trim().is_empty() {
        return Err(StorageError::Validation(format!(
            "semantic projection field {field} must be nonblank"
        )));
    }
    Ok(())
}

fn normalized(vector: &[f32]) -> Result<(), StorageError> {
    if vector.is_empty() || vector.len() > 4_096 {
        return Err(StorageError::Validation(format!(
            "semantic embedding dimension must be between 1 and 4096, got {}",
            vector.len()
        )));
    }
    let mut squared_norm = 0.0_f64;
    for (index, value) in vector.iter().enumerate() {
        if !value.is_finite() {
            return Err(StorageError::Validation(format!(
                "semantic embedding value at index {index} is not finite"
            )));
        }
        squared_norm += f64::from(*value) * f64::from(*value);
    }
    if (squared_norm - 1.0).abs() > 0.001 {
        return Err(StorageError::Validation(format!(
            "semantic embedding must be normalized, got squared norm {squared_norm}"
        )));
    }
    Ok(())
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn digest_fields(fields: &[&str]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for field in fields {
        hasher.update((field.len() as u64).to_be_bytes());
        hasher.update(field.as_bytes());
    }
    hasher.finalize().into()
}

fn stable_unit_id(batch: &SemanticProjectionBatch, unit: &SemanticMemoryUnitInput) -> [u8; 32] {
    let fields = [
        batch.pack_id.clone(),
        batch.pack_version.clone(),
        batch.space.as_uuid().to_string(),
        batch.profile.as_str().to_owned(),
        batch.entity.as_uuid().to_string(),
        batch.source_facet.clone(),
        batch.source_set_seq.to_string(),
        batch.projector_version.clone(),
        batch.memory_unit_policy.clone(),
        unit.unit_kind.clone(),
        unit.unit_ordinal.to_string(),
        hex_digest(&digest(&unit.body)),
    ];
    digest_fields(&fields.iter().map(String::as_str).collect::<Vec<_>>())
}

fn hex_digest(value: &[u8; 32]) -> String {
    let mut result = String::with_capacity(64);
    for byte in value {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

/// Exact projection-watermark key for a versioned semantic bundle.
#[must_use]
pub fn semantic_projection_name(batch: &SemanticProjectionBatch) -> String {
    semantic_projection_name_for(
        batch.model_provider.as_str(),
        batch.model_name.as_str(),
        batch.model_revision.as_str(),
        batch.projector_version.as_str(),
        batch.memory_unit_policy.as_str(),
    )
}

/// Watermark key selected by semantic query terms.
#[must_use]
pub fn semantic_query_projection_name(terms: &SemanticQueryTerms) -> String {
    semantic_projection_name_for(
        &terms.model_provider,
        &terms.model_name,
        &terms.model_revision,
        &terms.projector_version,
        &terms.memory_unit_policy,
    )
}

fn semantic_projection_name_for(
    model_provider: &str,
    model_name: &str,
    model_revision: &str,
    projector_version: &str,
    memory_unit_policy: &str,
) -> String {
    let identity = digest_fields(&[
        model_provider,
        model_name,
        model_revision,
        projector_version,
        memory_unit_policy,
    ]);
    format!("semantic_memory:{}", hex_digest(&identity))
}

fn validate_batch(batch: &SemanticProjectionBatch) -> Result<usize, StorageError> {
    for (field, value) in [
        ("pack_id", batch.pack_id.as_str()),
        ("pack_version", batch.pack_version.as_str()),
        ("source_facet", batch.source_facet.as_str()),
        ("projector_version", batch.projector_version.as_str()),
        ("memory_unit_policy", batch.memory_unit_policy.as_str()),
        ("model_provider", batch.model_provider.as_str()),
        ("model_name", batch.model_name.as_str()),
        ("model_revision", batch.model_revision.as_str()),
    ] {
        nonblank(field, value)?;
    }
    if batch.source_set_seq < 1
        || batch.projected_ledger_seq < batch.source_set_seq
        || batch.units.is_empty()
    {
        return Err(StorageError::Validation(
            "semantic projection needs units and a valid source/projected ledger boundary".into(),
        ));
    }
    let dimension = batch.units[0].embedding.len();
    let mut identities = HashSet::new();
    for unit in &batch.units {
        nonblank("unit_kind", &unit.unit_kind)?;
        nonblank("body", &unit.body)?;
        if unit.unit_ordinal > i32::MAX as u32 {
            return Err(StorageError::Validation(
                "semantic unit ordinal exceeds PostgreSQL INTEGER".into(),
            ));
        }
        normalized(&unit.embedding)?;
        if unit.embedding.len() != dimension {
            return Err(StorageError::Validation(
                "all embeddings in one model batch must have the same dimension".into(),
            ));
        }
        if !identities.insert((unit.unit_kind.as_str(), unit.unit_ordinal)) {
            return Err(StorageError::Validation(format!(
                "duplicate semantic unit identity {}:{}",
                unit.unit_kind, unit.unit_ordinal
            )));
        }
    }
    Ok(dimension)
}

#[async_trait]
impl SemanticProjectionSink for SemanticProjectionStore {
    async fn project_semantic_batch(
        &self,
        batch: &SemanticProjectionBatch,
    ) -> Result<SemanticProjectionReceipt, StorageError> {
        let dimension = validate_batch(batch)?;
        let mut transaction = self.pool.begin().await?;
        let source: Option<(serde_json::Value, OffsetDateTime)> = sqlx::query_as(
            "SELECT e.payload->'value', e.occurred_at \
             FROM events e \
             WHERE e.ledger_sequence = $1 \
               AND e.space_id = $2 \
               AND e.profile_namespace = $3 \
               AND e.entity_id = $4 \
               AND e.event_type = 'entity_state_facet_set' \
               AND e.payload->>'facet' = $5 \
               AND e.pack_id = $6 AND e.pack_version = $7",
        )
        .bind(batch.source_set_seq)
        .bind(batch.space.as_uuid())
        .bind(batch.profile.as_str())
        .bind(batch.entity.as_uuid())
        .bind(&batch.source_facet)
        .bind(&batch.pack_id)
        .bind(&batch.pack_version)
        .fetch_optional(&mut *transaction)
        .await?;
        let (source_value, occurred_at) = source.ok_or_else(|| {
            StorageError::NotFound(format!(
                "canonical string facet event at ledger {}",
                batch.source_set_seq
            ))
        })?;
        let source_text = source_value.as_str().ok_or_else(|| {
            StorageError::Validation("semantic projection source facet must be a string".into())
        })?;
        let source_input_digest = digest(source_text);

        for unit in &batch.units {
            if !source_text.contains(&unit.body) {
                return Err(StorageError::Validation(format!(
                    "semantic unit {}:{} body must be an exact substring of its canonical source facet",
                    unit.unit_kind, unit.unit_ordinal
                )));
            }
        }

        let canonical: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(ledger_sequence), 0) FROM events \
             WHERE space_id = $1 AND profile_namespace = $2",
        )
        .bind(batch.space.as_uuid())
        .bind(batch.profile.as_str())
        .fetch_one(&mut *transaction)
        .await?;
        if batch.projected_ledger_seq > canonical {
            return Err(StorageError::Validation(format!(
                "semantic projected ledger {} exceeds canonical ledger {canonical}",
                batch.projected_ledger_seq
            )));
        }

        let mut unit_ids = Vec::with_capacity(batch.units.len());
        for unit in &batch.units {
            let unit_id = stable_unit_id(batch, unit);
            let unit_digest = digest(&unit.body);
            sqlx::query(
                "INSERT INTO semantic_memory_units ( \
                    unit_id, space_id, profile_namespace, entity_id, source_facet, \
                    source_set_seq, source_input_digest, projector_version, \
                    memory_unit_policy, unit_kind, unit_ordinal, body, input_digest, \
                    occurred_at, projected_ledger_seq \
                 ) VALUES ( \
                    $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15 \
                 ) ON CONFLICT (unit_id) DO NOTHING",
            )
            .bind(unit_id.as_slice())
            .bind(batch.space.as_uuid())
            .bind(batch.profile.as_str())
            .bind(batch.entity.as_uuid())
            .bind(&batch.source_facet)
            .bind(batch.source_set_seq)
            .bind(source_input_digest.as_slice())
            .bind(&batch.projector_version)
            .bind(&batch.memory_unit_policy)
            .bind(&unit.unit_kind)
            .bind(unit.unit_ordinal as i32)
            .bind(&unit.body)
            .bind(unit_digest.as_slice())
            .bind(occurred_at)
            .bind(batch.projected_ledger_seq)
            .execute(&mut *transaction)
            .await?;

            let persisted_unit: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT source_input_digest, input_digest \
                 FROM semantic_memory_units WHERE unit_id = $1",
            )
            .bind(unit_id.as_slice())
            .fetch_optional(&mut *transaction)
            .await?;
            if persisted_unit != Some((source_input_digest.to_vec(), unit_digest.to_vec())) {
                return Err(StorageError::Validation(
                    "semantic unit identity collision or non-deterministic replay".into(),
                ));
            }

            sqlx::query(
                "INSERT INTO semantic_memory_embeddings ( \
                    unit_id, model_provider, model_name, model_revision, dimension, \
                    normalized, embedding, input_digest, projected_ledger_seq \
                 ) VALUES ($1, $2, $3, $4, $5, TRUE, $6, $7, $8) \
                 ON CONFLICT (unit_id, model_provider, model_name, model_revision) \
                 DO NOTHING",
            )
            .bind(unit_id.as_slice())
            .bind(&batch.model_provider)
            .bind(&batch.model_name)
            .bind(&batch.model_revision)
            .bind(dimension as i32)
            .bind(&unit.embedding)
            .bind(unit_digest.as_slice())
            .bind(batch.projected_ledger_seq)
            .execute(&mut *transaction)
            .await?;

            let persisted_vector: Option<(Vec<f32>, Vec<u8>)> = sqlx::query_as(
                "SELECT embedding, input_digest \
                 FROM semantic_memory_embeddings \
                 WHERE unit_id = $1 AND model_provider = $2 \
                   AND model_name = $3 AND model_revision = $4",
            )
            .bind(unit_id.as_slice())
            .bind(&batch.model_provider)
            .bind(&batch.model_name)
            .bind(&batch.model_revision)
            .fetch_optional(&mut *transaction)
            .await?;
            if persisted_vector != Some((unit.embedding.clone(), unit_digest.to_vec())) {
                return Err(StorageError::Validation(
                    "semantic model revision replay produced a different vector".into(),
                ));
            }
            unit_ids.push(unit_id);
        }
        transaction.commit().await?;
        Ok(SemanticProjectionReceipt {
            unit_ids,
            dimension,
            source_input_digest,
            projected_ledger_seq: batch.projected_ledger_seq,
        })
    }

    async fn finalize_semantic_watermark(
        &self,
        batch: &SemanticProjectionBatch,
    ) -> Result<(), StorageError> {
        validate_batch(batch)?;
        let mut transaction = self.pool.begin().await?;
        let source_matches_pack: bool = sqlx::query_scalar(
            "SELECT EXISTS ( \
                SELECT 1 FROM events \
                WHERE ledger_sequence=$1 AND space_id=$2 AND profile_namespace=$3 \
                  AND entity_id=$4 AND event_type='entity_state_facet_set' \
                  AND payload->>'facet'=$5 AND jsonb_typeof(payload->'value')='string' \
                  AND pack_id=$6 AND pack_version=$7 \
             )",
        )
        .bind(batch.source_set_seq)
        .bind(batch.space.as_uuid())
        .bind(batch.profile.as_str())
        .bind(batch.entity.as_uuid())
        .bind(&batch.source_facet)
        .bind(&batch.pack_id)
        .bind(&batch.pack_version)
        .fetch_one(&mut *transaction)
        .await?;
        if !source_matches_pack {
            return Err(StorageError::Validation(
                "semantic projection source event does not match the requested Pack".into(),
            ));
        }
        let canonical: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(ledger_sequence), 0) FROM events \
             WHERE space_id = $1 AND profile_namespace = $2",
        )
        .bind(batch.space.as_uuid())
        .bind(batch.profile.as_str())
        .fetch_one(&mut *transaction)
        .await?;
        if batch.projected_ledger_seq > canonical {
            return Err(StorageError::Validation(format!(
                "semantic projected ledger {} exceeds canonical ledger {canonical}",
                batch.projected_ledger_seq
            )));
        }

        let missing_coverage: i64 = sqlx::query_scalar(
            "WITH eligible AS ( \
                SELECT e.ledger_sequence, e.entity_id, e.payload \
                FROM events e \
                WHERE e.space_id=$1 AND e.profile_namespace=$2 \
                  AND e.ledger_sequence <= $3 \
                  AND e.event_type='entity_state_facet_set' \
                  AND e.entity_id IS NOT NULL \
                  AND e.payload->>'facet'=$4 \
                  AND jsonb_typeof(e.payload->'value')='string' \
                  AND NOT EXISTS ( \
                    SELECT 1 FROM events newer \
                    WHERE newer.space_id=e.space_id \
                      AND newer.profile_namespace=e.profile_namespace \
                      AND newer.entity_id=e.entity_id \
                      AND newer.event_type='entity_state_facet_set' \
                      AND newer.payload->>'facet'=$4 \
                      AND newer.ledger_sequence > e.ledger_sequence \
                      AND newer.ledger_sequence <= $3 \
                  ) \
             ) \
             SELECT COUNT(*) FROM eligible e \
             WHERE NOT EXISTS ( \
                SELECT 1 \
                FROM semantic_memory_units smu \
                JOIN semantic_memory_embeddings sme ON sme.unit_id=smu.unit_id \
                WHERE smu.source_set_seq=e.ledger_sequence \
                  AND smu.space_id=$1 AND smu.profile_namespace=$2 \
                  AND smu.entity_id=e.entity_id AND smu.source_facet=$4 \
                  AND strpos(e.payload->>'value', smu.body) > 0 \
                  AND smu.projector_version=$5 AND smu.memory_unit_policy=$6 \
                  AND smu.projected_ledger_seq <= $3 \
                  AND sme.model_provider=$7 AND sme.model_name=$8 \
                  AND sme.model_revision=$9 AND sme.input_digest=smu.input_digest \
                  AND sme.projected_ledger_seq <= $3 \
             )",
        )
        .bind(batch.space.as_uuid())
        .bind(batch.profile.as_str())
        .bind(batch.projected_ledger_seq)
        .bind(&batch.source_facet)
        .bind(&batch.projector_version)
        .bind(&batch.memory_unit_policy)
        .bind(&batch.model_provider)
        .bind(&batch.model_name)
        .bind(&batch.model_revision)
        .fetch_one(&mut *transaction)
        .await?;
        if missing_coverage != 0 {
            return Err(StorageError::Validation(format!(
                "semantic projection cannot advance freshness with {missing_coverage} current source facets missing exact unit/model coverage"
            )));
        }
        sqlx::query(
            "INSERT INTO projection_watermarks ( \
                projection_name, space_id, profile_namespace, canonical_ledger_seq, \
                projected_ledger_seq \
             ) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (projection_name, space_id, profile_namespace) \
             DO UPDATE SET canonical_ledger_seq = GREATEST( \
                               projection_watermarks.canonical_ledger_seq, \
                               EXCLUDED.canonical_ledger_seq), \
                           projected_ledger_seq = GREATEST( \
                               projection_watermarks.projected_ledger_seq, \
                               EXCLUDED.projected_ledger_seq), \
                           updated_at = clock_timestamp()",
        )
        .bind(semantic_projection_name(batch))
        .bind(batch.space.as_uuid())
        .bind(batch.profile.as_str())
        .bind(canonical)
        .bind(batch.projected_ledger_seq)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::semantic_projection_name_for;

    #[test]
    fn watermark_identity_is_length_prefixed() {
        let left = semantic_projection_name_for("a", "b\x1fc", "d", "e", "f");
        let right = semantic_projection_name_for("a\x1fb", "c", "d", "e", "f");
        assert_ne!(left, right);
        assert_eq!(left.len(), "semantic_memory:".len() + 64);
    }
}
