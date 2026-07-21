//! Storage-independent, domain-neutral kernel types for Knowledge Twin.
//!
//! This crate owns identities, event envelopes, versioned kernel event payloads,
//! assertion lifecycle enums, provenance values, and errors. It contains no SQLx
//! types or domain-pack vocabulary. Domain-specific state semantics live in
//! Domain Packs, not in these kernel types.

mod error;
mod event;
mod id;
mod lifecycle;
mod provenance;
mod text;

pub use error::{TwinError, TwinResult};
pub use event::{EventEnvelope, KERNEL_PAYLOAD_VERSION, KernelEvent};
pub use id::{AssertionId, EntityId, EventId, RelationId, ScopeId, SpaceId};
pub use lifecycle::{AssertionLifecycle, PromotionEvidence};
pub use provenance::Provenance;
pub use text::{
    IdempotencyKey, NonBlank, ProducerId, ProfileNamespace, SourceIdentity, SourceRevision,
};
