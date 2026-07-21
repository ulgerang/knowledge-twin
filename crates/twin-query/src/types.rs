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
pub const BUDGET_HARD_MAX_GRAPH_DEPTH: u32 = 10;
pub const BUDGET_HARD_MAX_GRAPH_NODES: u32 = 10_000;
pub const BUDGET_HARD_MAX_GRAPH_EDGES: u32 = 20_000;
pub const BUDGET_HARD_MAX_TYPE_EXPANSIONS: u32 = 100;
pub const BUDGET_HARD_MAX_RECONCILIATIONS: u32 = 50;
pub const BUDGET_HARD_MAX_EXPLANATION_BYTES: u32 = 1_048_576;

/// Visible execution budget with conservative defaults.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueryBudget {
    pub max_elapsed_ms: u32,
    pub max_results: u32,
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
            max_graph_depth: 3,
            max_graph_nodes: 100,
            max_graph_edges: 200,
            max_type_expansions: 10,
            max_reconciliations: 5,
            max_explanation_bytes: 4_096,
        }
    }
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
