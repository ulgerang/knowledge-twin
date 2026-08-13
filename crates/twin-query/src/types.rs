//! Domain-neutral query protocol types.
//!
//! All types are serializable and storage-independent.

use twin_core::{EntityId, ProfileNamespace, ScopeId, SpaceId};

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

/// Retrieval lane kind.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Exact,
    Tag,
    Fts,
    Semantic,
    Graph,
    External,
    Fact,
}

/// Explanation verbosity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplanationLevel {
    Minimal,
    Detailed,
}

/// Query boundary for as-of reads.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QueryBoundary {
    LedgerSequence {
        ledger: i64,
    },
    SourceRevision {
        source_identity: String,
        source_revision: String,
    },
}

/// Consistency mode.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum QueryConsistency {
    Fast,
    Fresh { sources: Vec<String> },
    AsOf { boundary: QueryBoundary },
}

// ---------------------------------------------------------------------------
// Budget
// ---------------------------------------------------------------------------

/// Hard upper bounds for budget fields.
pub const BUDGET_HARD_MAX_ELAPSED_MS: u32 = 60_000;
pub const BUDGET_HARD_MAX_RESULTS: u32 = 1_000;
pub const BUDGET_HARD_MAX_CANDIDATES: u32 = 10_000;
pub const BUDGET_HARD_MAX_GRAPH_DEPTH: u32 = 10;
pub const BUDGET_HARD_MAX_GRAPH_NODES: u32 = 10_000;
pub const BUDGET_HARD_MAX_GRAPH_EDGES: u32 = 20_000;
pub const BUDGET_HARD_MAX_TYPE_EXPANSIONS: u32 = 100;
pub const BUDGET_HARD_MAX_RECONCILIATIONS: u32 = 50;
pub const BUDGET_HARD_MAX_EXPLANATION_BYTES: u32 = 1_048_576;
/// Hard-filter cardinality is bounded independently of execution budgets.
/// The profile limit also keeps the bounded Working Memory selected-run CTE
/// comfortably below PostgreSQL's 65,535 bind-parameter ceiling.
pub const HARD_FILTER_MAX_TARGET_PROFILES: usize = 64;
pub const HARD_FILTER_MAX_SCOPE_ROOTS: usize = 1_024;

/// Visible execution budget with conservative defaults.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueryBudget {
    pub max_elapsed_ms: u32,
    pub max_results: u32,
    /// Maximum candidate rows admitted to PostgreSQL-backed revalidation.
    /// The default preserves deserialization compatibility for older clients.
    #[serde(default = "default_max_candidates")]
    pub max_candidates: u32,
    pub max_graph_depth: u32,
    pub max_graph_nodes: u32,
    pub max_graph_edges: u32,
    pub max_type_expansions: u32,
    pub max_reconciliations: u32,
    pub max_explanation_bytes: u32,
}

impl Default for QueryBudget {
    fn default() -> Self {
        Self {
            max_elapsed_ms: 5_000,
            max_results: 50,
            max_candidates: default_max_candidates(),
            max_graph_depth: 3,
            max_graph_nodes: 100,
            max_graph_edges: 200,
            max_type_expansions: 10,
            max_reconciliations: 5,
            max_explanation_bytes: 4_096,
        }
    }
}

const fn default_max_candidates() -> u32 {
    1_000
}

// ---------------------------------------------------------------------------
// Filters / Terms
// ---------------------------------------------------------------------------

/// Pack-owned namespaced facet constraint.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FacetConstraint {
    /// Namespaced facet name (e.g. `"code:status"`).
    pub facet: String,
    /// Allowed JSON values for this facet.
    pub allowed_values: Vec<serde_json::Value>,
}

/// Hard filters applied before candidate fusion.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HardFilters {
    pub target_space: SpaceId,
    /// Nonempty, unique profile namespaces.
    pub target_profiles: Vec<ProfileNamespace>,
    /// Nonempty, unique permitted scope roots. Empty means deny all.
    pub permitted_scope_roots: Vec<ScopeId>,
    pub recursive_scopes: bool,
    /// Optional Pack-owned type constraints encoded as namespaced facets.
    pub type_constraints: Vec<FacetConstraint>,
    pub canonical_assertions_only: bool,
}

/// Query terms for enabled lanes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueryTerms {
    pub entity_ids: Vec<EntityId>,
    pub facet_constraints: Vec<FacetConstraint>,
    /// Nonblank if present.
    pub fts_text: Option<String>,
    pub graph_starts: Vec<EntityId>,
    /// Versioned normalized query vector and projection policy. This is a
    /// candidate-generation input only and cannot create canonical knowledge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic: Option<SemanticQueryTerms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<FactQueryTerms>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FactQueryTerms {
    pub predicate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time_start: Option<time::OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time_end: Option<time::OffsetDateTime>,
    pub max_derivation_depth: u32,
    pub projector_version: String,
    pub extraction_version: String,
    pub normalization_version: String,
    pub rule_set_version: String,
}

/// Exact semantic-projection selection and scoring contract.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SemanticQueryTerms {
    pub model_provider: String,
    pub model_name: String,
    pub model_revision: String,
    pub projector_version: String,
    pub memory_unit_policy: String,
    pub entity_aggregation_policy: String,
    pub coverage_policy: String,
    /// Finite, nonzero, normalized values; at most
    /// [`SEMANTIC_VECTOR_HARD_MAX_DIMENSIONS`] dimensions.
    pub query_vector: Vec<f32>,
}

pub const SEMANTIC_VECTOR_HARD_MAX_DIMENSIONS: usize = 4_096;
pub const FACT_HARD_MAX_DERIVATION_DEPTH: u32 = 32;
/// Global limits prevent a caller from using the task view as an unbounded
/// projection scan, independent of a Pack's smaller Lens limits.
pub const WORKING_MEMORY_HARD_MAX_LENSES: usize = 16;
pub const WORKING_MEMORY_HARD_MAX_CLAIMS: u32 = 1_000;
pub const WORKING_MEMORY_HARD_MAX_TASK_KEY_BYTES: usize = 256;

// ---------------------------------------------------------------------------
// External candidates
// ---------------------------------------------------------------------------

/// Candidate from an external projection lane.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExternalCandidate {
    pub entity_id: EntityId,
    pub projection_name: String,
    pub canonical_watermark: i64,
    pub projected_watermark: i64,
}

impl ExternalCandidate {
    /// `true` when `projected < canonical`.
    pub fn is_stale(&self) -> bool {
        self.projected_watermark < self.canonical_watermark
    }
}

// ---------------------------------------------------------------------------
// Request
// ---------------------------------------------------------------------------

/// A hybrid query request combining filters, terms, lanes, consistency,
/// explanation, and budget.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HybridQueryRequest {
    pub filters: HardFilters,
    pub terms: QueryTerms,
    /// Nonempty, no duplicates.
    pub enabled_lanes: Vec<LaneKind>,
    pub consistency: QueryConsistency,
    pub explanation: ExplanationLevel,
    pub budget: QueryBudget,
}

/// An exact Pack and Lens version selected by a caller. The kernel deliberately
/// does not route tasks to Lenses automatically or infer Pack ownership from a
/// namespace string.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LensSelection {
    pub pack_id: String,
    pub pack_version: String,
    pub lens_id: String,
    pub lens_version: String,
}

/// Bounded selector for candidate Claims in a transient task view.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClaimSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicates: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<ClaimEndpoint>,
    pub max_claims: u32,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClaimEndpoint {
    Entity {
        entity_id: EntityId,
    },
    Referent {
        referent_id: String,
    },
    Concept {
        namespace: String,
        id: String,
        version: String,
    },
    Literal {
        value: serde_json::Value,
    },
}

/// Storage-free request for an ephemeral, explicitly-Lens-selected task view.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkingMemoryRequest {
    pub task_key: String,
    pub filters: HardFilters,
    pub consistency: QueryConsistency,
    pub lenses: Vec<LensSelection>,
    pub selector: ClaimSelector,
    pub budget: QueryBudget,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkingMemoryClaim {
    pub claim_id: String,
    /// Owning candidate entity after PostgreSQL eligibility revalidation.
    pub entity_id: EntityId,
    /// Profile-local identity of the Claim and its selected Lens run.
    pub profile_namespace: String,
    pub subject: ClaimEndpoint,
    pub predicate: String,
    pub object: ClaimEndpoint,
    pub state: String,
    pub confidence: f64,
    pub lens: LensSelection,
    /// Canonical fingerprint of the complete Pack Lens declaration used by
    /// this candidate projection.
    pub lens_contract_digest: String,
    pub evidence_authority: String,
    /// Earliest canonical boundary at which this stable Claim row was
    /// projected. Lens completeness is reported separately.
    pub projected_ledger_seq: i64,
    pub source_set_seq: i64,
    pub source_digest: String,
    pub excerpt_digest: String,
    pub evidence: Vec<WorkingMemoryEvidence>,
    pub source: SourceEvidence,
    pub generator_version: String,
    pub input_contract_version: String,
    pub output_contract_version: String,
    pub valid_time_start: Option<time::OffsetDateTime>,
    pub valid_time_end: Option<time::OffsetDateTime>,
    pub derivation_kind: String,
    pub derivation_depth: u32,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkingMemoryEvidence {
    pub slice_id: String,
    /// Earliest canonical boundary at which this stable Slice row was
    /// projected. This is distinct from Lens-run completeness.
    pub projected_ledger_seq: i64,
    /// The declared source facet whose exact canonical event supplied this
    /// slice.  A Claim may have evidence from more than one source facet.
    pub source_facet: String,
    /// Exact canonical `entity_state_facet_set` event used by this slice.
    pub source_set_seq: i64,
    pub segmentation_version: String,
    pub segment_metadata: serde_json::Value,
    pub byte_start: u32,
    pub byte_end: u32,
    pub source_digest: String,
    pub excerpt_digest: String,
    pub source_identity: String,
    pub source_revision: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LensCompleteness {
    pub lens: LensSelection,
    /// The target profile for this exact Lens selection.  Completeness never
    /// crosses a profile namespace.
    pub profile_namespace: String,
    pub canonical_ledger_seq: i64,
    pub projected_ledger_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_contract_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub complete: bool,
    pub is_stale: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkingMemoryView {
    pub task_key: String,
    pub claims: Vec<WorkingMemoryClaim>,
    pub completeness: String,
    pub lens_completeness: Vec<LensCompleteness>,
    pub truncated: bool,
    /// Stable budget reason codes in application order.  The default keeps
    /// older serialized views readable after this field was added.
    #[serde(default)]
    pub truncation_reasons: Vec<String>,
}

// ---------------------------------------------------------------------------
// Response / Evidence
// ---------------------------------------------------------------------------

/// Projection watermark evidence.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WatermarkEvidence {
    pub canonical_ledger_seq: i64,
    pub projected_ledger_seq: i64,
    pub is_stale: bool,
}

/// Per-source boundary evidence.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceEvidence {
    pub source_identity: String,
    pub source_revision: String,
    pub last_event_seq: i64,
}

/// Per-lane rank and contribution evidence.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LaneRankEvidence {
    pub lane: LaneKind,
    pub rank: u32,
    pub contribution_micros: i64,
}

/// Bounded graph path evidence.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GraphPathEvidence {
    pub path: Vec<EntityId>,
    pub depth: u32,
}

/// Minimal explanation always present in results.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MinimalExplanation {
    pub matched_lanes: Vec<LaneKind>,
    pub source_identity: String,
    pub source_revision: String,
    pub authority_method: String,
    pub profile: String,
    pub watermarks: WatermarkEvidence,
}

/// Detailed explanation (only when requested).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DetailedExplanation {
    pub minimal: MinimalExplanation,
    pub lane_ranks: Vec<LaneRankEvidence>,
    pub score_micros: i64,
    pub fusion_policy_version: String,
    pub graph_paths: Vec<GraphPathEvidence>,
}

/// Semantic model, unit, aggregation, coverage, and freshness evidence.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SemanticPolicyEvidence {
    pub model_provider: String,
    pub model_name: String,
    pub model_revision: String,
    pub projector_version: String,
    pub memory_unit_policy: String,
    pub entity_aggregation_policy: String,
    pub coverage_policy: String,
    pub projected_ledger_seq: i64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FactPolicyEvidence {
    /// Typed facts are disposable candidate evidence, never canonical support.
    pub evidence_authority: String,
    pub predicate: String,
    pub source_facet: String,
    pub source_set_seq: i64,
    /// Provenance of the exact facet event supporting this candidate fact.
    pub source_identity: String,
    pub source_revision: String,
    pub source_digest: String,
    pub turn_ordinal: u32,
    pub turn_role: String,
    pub byte_start: u32,
    pub byte_end: u32,
    pub excerpt_digest: String,
    /// Candidate extractor confidence. This is ranking metadata, not authority.
    #[serde(default)]
    pub confidence: f64,
    pub derivation_kind: String,
    pub derivation_depth: u32,
    pub parent_fact_id: Option<String>,
    pub rule_id: Option<String>,
    pub projector_version: String,
    pub extraction_version: String,
    pub normalization_version: String,
    pub rule_set_version: String,
    pub lens_contract_digest: String,
    pub projected_ledger_seq: i64,
}

/// A single fused query result.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueryResult {
    pub entity_id: EntityId,
    pub label: String,
    pub scope_id: ScopeId,
    pub profile: ProfileNamespace,
    pub matched_lanes: Vec<LaneKind>,
    pub score_micros: i64,
    /// Minimal evidence is mandatory for every returned result.
    pub minimal_explanation: MinimalExplanation,
    pub detailed_explanation: Option<DetailedExplanation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_policy: Option<SemanticPolicyEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact_policy: Option<FactPolicyEvidence>,
}

/// Outcome of consistency mode resolution.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ConsistencyOutcome {
    Fast,
    FreshEstablished { reconciled_sources: Vec<String> },
    FreshUnavailable { reason: String },
    AsOfResolved { boundary_ledger: i64 },
}

/// Hybrid query response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HybridQueryResponse {
    pub results: Vec<QueryResult>,
    pub fusion_policy_version: String,
    pub applied_budget: QueryBudget,
    pub truncated: bool,
    pub truncation_reasons: Vec<String>,
    pub consistency: ConsistencyOutcome,
}
