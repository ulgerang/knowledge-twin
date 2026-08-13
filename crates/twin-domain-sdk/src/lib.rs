//! Versioned public Domain Pack protocol types for Knowledge Twin.
//!
//! This crate defines protocol v1 types that external adapters use to
//! communicate with the Knowledge Twin kernel. It depends on `twin-core` and
//! serialization/version libraries only — never on PostgreSQL, SQLx, or
//! adapter implementations.

mod error;
mod types;
mod validation;

pub use error::SdkError;
pub use types::{
    CandidateClaim, CandidateClaimEndpoint, CandidateClaimProjectionRequest,
    CandidateEvidenceSlice, CandidateLensCoverageRequest, CandidateLensRunRequest,
    CandidateLensSelection, CandidateReferent, CandidateSemanticProjectionRequest,
    CandidateSemanticUnit, CandidateTypedFactInput, CandidateTypedFactProjectionRequest,
    CompatibilityReason, CompatibilityReport, FactInferencePolicy, FactInferenceRule,
    LensDeclaration, LensExecutionKind, MigrationDeclaration, PackEventSubmission, PackManifest,
    PackQueryEnvelope, PackReference, QueryConsistency,
};
pub use validation::{
    FACT_POLICY_HARD_MAX_DERIVATION_DEPTH, FACT_POLICY_HARD_MAX_DERIVED_FACTS,
    LENS_HARD_MAX_CLAIMS_PER_BATCH, LENS_HARD_MAX_CLAIMS_PER_SLICE, MAX_QUERY_RESULT_LIMIT,
    check_manifest_compatibility, validate_event_submission, validate_query_envelope,
};

/// Protocol version implemented by this SDK.
pub const PROTOCOL_VERSION: u16 = 1;

/// Kernel version this SDK targets (must match workspace package version).
pub const KERNEL_VERSION: &str = "0.1.0";
