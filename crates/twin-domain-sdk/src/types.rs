//! Protocol v1 type definitions.

use serde_json::Value;
use twin_core::{EntityId, EventEnvelope, ProfileNamespace, SpaceId};

// ---------------------------------------------------------------------------
// Pack manifest
// ---------------------------------------------------------------------------

/// Declares a Domain Pack's identity, vocabulary, and compatibility.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PackManifest {
    pub protocol_version: u16,
    pub pack_id: String,
    pub pack_version: semver::Version,
    pub kernel_range: semver::VersionReq,
    pub profiles: Vec<String>,
    pub namespace_prefixes: Vec<String>,
    pub entity_types: Vec<String>,
    pub event_types: Vec<String>,
    pub relation_types: Vec<String>,
    pub state_facets: Vec<String>,
    #[serde(default)]
    pub fact_predicates: Vec<String>,
    #[serde(default)]
    pub fact_roles: Vec<String>,
    #[serde(default)]
    pub fact_inference_policy: Option<FactInferencePolicy>,
    /// Declarative, bounded candidate interpretation contracts.  Empty is
    /// backwards compatible with manifests written before Lenses existed.
    #[serde(default)]
    pub lenses: Vec<LensDeclaration>,
    pub authority_policy: String,
    pub query_policy: String,
    pub migrations: Vec<MigrationDeclaration>,
}

/// A Pack-declared, non-executable interpretation contract.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LensDeclaration {
    pub lens_id: String,
    pub lens_version: String,
    pub input_contract_version: String,
    pub output_contract_version: String,
    pub execution_kind: LensExecutionKind,
    pub source_facets: Vec<String>,
    pub output_predicates: Vec<String>,
    pub max_claims_per_slice: u32,
    pub max_claims_per_batch: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LensExecutionKind {
    Deterministic,
    ExternalProjection,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FactInferencePolicy {
    pub policy_version: String,
    pub max_derivation_depth: u32,
    pub max_derived_facts: u32,
    #[serde(default)]
    pub rules: Vec<FactInferenceRule>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FactInferenceRule {
    Subtype {
        rule_id: String,
        predicate: String,
        child: String,
        parent: String,
    },
    Inverse {
        rule_id: String,
        predicate: String,
        inverse_predicate: String,
    },
}

/// A single migration step between pack versions.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MigrationDeclaration {
    pub from_version: semver::Version,
    pub to_version: semver::Version,
    pub description: String,
    pub assertions_remain_valid: bool,
    pub indexes_require_rebuild: bool,
}

// ---------------------------------------------------------------------------
// Pack reference
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct PackReference {
    pub pack_id: String,
    pub pack_version: semver::Version,
}

// ---------------------------------------------------------------------------
// Event submission
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PackEventSubmission {
    pub protocol_version: u16,
    pub pack_ref: PackReference,
    pub envelope: EventEnvelope,
}

// ---------------------------------------------------------------------------
// Query envelope
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum QueryConsistency {
    Fast,
    Fresh,
    AsOf { ledger_sequence: i64 },
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PackQueryEnvelope {
    pub protocol_version: u16,
    pub pack_ref: PackReference,
    pub request_id: String,
    pub target_space: SpaceId,
    pub target_profiles: Vec<String>,
    pub consistency: QueryConsistency,
    pub result_limit: u32,
    pub payload_version: u16,
    pub payload: Value,
}

// ---------------------------------------------------------------------------
// Disposable candidate-projection wire contracts
// ---------------------------------------------------------------------------

/// Public, structural candidate Claim batch.  Indices deliberately address
/// only objects in this request: stable storage identities never cross this
/// protocol boundary.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateClaimProjectionRequest {
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub entity: EntityId,
    pub lens: CandidateLensSelection,
    pub execution_kind: LensExecutionKind,
    pub generator_version: String,
    pub projected_ledger_seq: i64,
    pub evidence_slices: Vec<CandidateEvidenceSlice>,
    #[serde(default)]
    pub referents: Vec<CandidateReferent>,
    #[serde(default)]
    pub claims: Vec<CandidateClaim>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateLensSelection {
    pub lens_id: String,
    pub lens_version: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateEvidenceSlice {
    pub source_set_seq: i64,
    pub source_facet: String,
    pub segmentation_version: String,
    pub segment_metadata: Value,
    pub byte_start: u32,
    pub byte_end: u32,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateReferent {
    pub slice_index: usize,
    pub normalized_mention: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_entity_id: Option<EntityId>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateClaim {
    pub subject: CandidateClaimEndpoint,
    pub predicate: String,
    pub object: CandidateClaimEndpoint,
    pub state: String,
    pub confidence: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_time_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_time_end: Option<String>,
    pub derivation_kind: String,
    pub derivation_depth: u32,
    pub derivation_metadata: Value,
    pub evidence_slice_indices: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CandidateClaimEndpoint {
    Entity {
        entity_id: EntityId,
    },
    Referent {
        referent_index: usize,
    },
    Concept {
        namespace: String,
        id: String,
        version: String,
    },
    Literal {
        value: Value,
    },
}

/// Metadata for a Lens coverage run. Run identities remain internal and are
/// always derived by the storage implementation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateLensRunRequest {
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub lens: CandidateLensSelection,
    pub generator_version: String,
    pub canonical_boundary_seq: i64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateLensCoverageRequest {
    #[serde(flatten)]
    pub run: CandidateLensRunRequest,
    #[serde(default)]
    pub source_set_seqs: Vec<i64>,
}

/// One deterministic memory unit and its normalized local embedding, written
/// through the disposable semantic projection boundary.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateSemanticUnit {
    pub unit_kind: String,
    pub unit_ordinal: u32,
    pub body: String,
    pub embedding: Vec<f32>,
}

/// Public, structural candidate semantic-memory batch. Embeddings are already
/// computed by the caller; the storage layer only validates and stores them.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateSemanticProjectionRequest {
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
    pub units: Vec<CandidateSemanticUnit>,
}

/// One structured typed fact extracted from a source transcript facet. The
/// byte span addresses the canonical facet string; event times are optional
/// RFC3339 instants.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateTypedFactInput {
    pub subject: serde_json::Value,
    pub predicate: String,
    pub object: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time_end: Option<String>,
    pub turn_ordinal: u32,
    pub turn_role: String,
    pub byte_start: u32,
    pub byte_end: u32,
    pub confidence: f64,
}

/// Public, structural typed-fact projection batch. The manifest must declare
/// the reserved ``compat:typed-fact`` lens so the storage writer recognizes the
/// batch. Versions bind the fact identity and must match the query-time
/// ``FactQueryTerms`` exactly.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CandidateTypedFactProjectionRequest {
    pub space: SpaceId,
    pub profile: ProfileNamespace,
    pub entity: EntityId,
    pub source_facet: String,
    pub source_set_seq: i64,
    pub projected_ledger_seq: i64,
    pub projector_version: String,
    pub extraction_version: String,
    pub normalization_version: String,
    pub fact_inference_policy: FactInferencePolicy,
    pub facts: Vec<CandidateTypedFactInput>,
}

// ---------------------------------------------------------------------------
// Compatibility report
// ---------------------------------------------------------------------------

/// Deterministic acceptance or rejection reason.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompatibilityReason {
    ProtocolVersionMismatch {
        expected: u16,
        actual: u16,
    },
    KernelVersionUnsupported {
        required_range: String,
        kernel_version: String,
    },
    ProfileUndeclared {
        profile: String,
    },
    DuplicateVocabulary {
        vocabulary_kind: String,
        entry: String,
    },
    NonNamespacedVocabulary {
        vocabulary_kind: String,
        entry: String,
        valid_prefixes: Vec<String>,
    },
    InvalidMigrationOrder {
        from: String,
        to: String,
    },
    BlankPackId,
    BlankAuthorityPolicy,
    BlankQueryPolicy,
    EmptyProfiles,
    EmptyNamespacePrefixes,
    BlankProfile {
        profile: String,
    },
    BlankVocabularyEntry {
        vocabulary_kind: String,
        entry: String,
    },
    BlankMigrationDescription {
        from: String,
        to: String,
    },
    DuplicateProfile {
        profile: String,
    },
    DuplicatePrefix {
        prefix: String,
    },
    InvalidPrefix {
        prefix: String,
    },
    EmptyPrefix,
    MigrationChainGap {
        expected: String,
        actual: String,
    },
    MigrationChainNotAtPackVersion {
        final_version: String,
        pack_version: String,
    },
    DuplicateMigrationFrom {
        from: String,
    },
    InvalidFactInferencePolicy {
        reason: String,
    },
    UndeclaredFactVocabulary {
        entry: String,
    },
    InvalidLensDeclaration {
        reason: String,
    },
}

/// Deterministic report of manifest compatibility with the current kernel.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CompatibilityReport {
    pub compatible: bool,
    pub pack_id: String,
    pub pack_version: semver::Version,
    pub protocol_version: u16,
    pub kernel_version: String,
    pub reasons: Vec<CompatibilityReason>,
}
