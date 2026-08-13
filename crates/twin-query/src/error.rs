//! Query protocol and fusion errors.

use crate::types::LaneKind;

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("target profiles must be nonempty")]
    EmptyProfiles,

    #[error("duplicate profile: {0}")]
    DuplicateProfile(String),

    #[error("permitted scope roots must be nonempty")]
    EmptyScopeRoots,

    #[error("duplicate scope root: {0}")]
    DuplicateScopeRoot(String),

    #[error("hard-filter field {field} exceeds hard max {max}, got {actual}")]
    HardFilterCardinalityExceeded {
        field: &'static str,
        max: usize,
        actual: usize,
    },

    #[error("enabled lanes must be nonempty")]
    EmptyLanes,

    #[error("duplicate lane: {0:?}")]
    DuplicateLane(LaneKind),

    #[error("lane {lane:?} requires nonempty {requirement}")]
    LaneMissingTerms {
        lane: LaneKind,
        requirement: &'static str,
    },

    #[error("facet name must be namespaced nonblank: {0}")]
    InvalidFacetName(String),

    #[error("facet constraint must contain at least one allowed value: {0}")]
    EmptyFacetValues(String),

    #[error("fts text must be nonblank when present")]
    BlankFtsText,

    #[error("semantic field must be nonblank: {0}")]
    BlankSemanticField(&'static str),

    #[error("semantic query vector must contain between 1 and {max} dimensions, got {actual}")]
    InvalidSemanticDimension { actual: usize, max: usize },

    #[error("semantic query vector value at index {index} is not finite")]
    NonFiniteSemanticValue { index: usize },

    #[error("semantic query vector must be normalized, got squared norm {squared_norm}")]
    UnnormalizedSemanticVector { squared_norm: f64 },

    #[error("unsupported semantic policy {field}: {value}")]
    UnsupportedSemanticPolicy { field: &'static str, value: String },

    #[error("fresh source must be nonblank")]
    BlankFreshSource,

    #[error("duplicate fresh source: {0}")]
    DuplicateFreshSource(String),

    #[error("source-revision boundary identity and revision must be nonblank")]
    BlankSourceRevisionBoundary,

    #[error("type expansion count {actual} exceeds query budget {max}")]
    TypeExpansionBudgetExceeded { actual: usize, max: u32 },

    #[error("reconciliation count {actual} exceeds query budget {max}")]
    ReconciliationBudgetExceeded { actual: usize, max: u32 },

    #[error("ledger sequence must be >= 1")]
    InvalidLedger,

    #[error("budget field {field} must be >= 1, got {actual}")]
    BudgetTooSmall { field: &'static str, actual: u32 },

    #[error("budget field {field} exceeds hard max {max}, got {actual}")]
    BudgetTooLarge {
        field: &'static str,
        max: u32,
        actual: u32,
    },

    #[error("external candidate rejected: {0}")]
    ExternalCandidateRejected(String),

    #[error("duplicate lane in rankings: {0:?}")]
    DuplicateLaneRanking(LaneKind),

    #[error("duplicate entity {0} in lane {1:?}")]
    DuplicateEntityInLane(String, LaneKind),

    #[error("fusion policy contains duplicate weight for lane {0:?}")]
    DuplicatePolicyWeight(LaneKind),

    #[error("fusion policy weight for lane {0:?} must be positive")]
    ZeroPolicyWeight(LaneKind),
    #[error("Fact lane cannot be combined with canonical_assertions_only")]
    FactCanonicalOnly,
    #[error("invalid fact field: {0}")]
    InvalidFactField(&'static str),
    #[error("working memory task_key must be nonblank")]
    BlankTaskKey,
    #[error("working memory requires exact nonempty Lens selections")]
    InvalidLensSelections,
    #[error("working memory selector is invalid: {0}")]
    InvalidClaimSelector(&'static str),
    #[error("working memory cannot use canonical_assertions_only")]
    WorkingMemoryCanonicalOnly,
}
