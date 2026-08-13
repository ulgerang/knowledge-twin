//! Domain-neutral query protocol types and deterministic weighted
//! reciprocal-rank fusion.
//!
//! This crate owns serializable structured requests, hard-filter declarations,
//! lane and explanation envelopes, visible budgets, consistency outcomes, and
//! deterministic reciprocal-rank fusion. It has no SQL or storage dependency.

mod error;
mod fusion;
mod types;
mod validation;

pub use error::QueryError;
pub use fusion::{FusedEntity, FusionPolicy, LaneContribution, LaneRanking, fuse_rankings};
pub use types::*;
pub use validation::{
    validate_external_candidate, validate_request, validate_working_memory_request,
};
