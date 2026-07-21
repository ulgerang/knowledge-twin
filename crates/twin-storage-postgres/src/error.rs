//! Storage-layer error types.

use std::time::Duration;

use thiserror::Error;

/// Errors returned by the PostgreSQL storage layer.
#[derive(Debug, Error)]
pub enum StorageError {
    /// A canonical schema migration failed to apply.
    #[error("database migration failed: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    /// A database query or transaction failed.
    #[error("database query failed: {0}")]
    Query(#[from] sqlx::Error),

    /// A public Domain Pack submission failed protocol validation before a
    /// database transaction was opened.
    #[error("domain pack protocol validation failed: {0}")]
    Protocol(#[from] twin_domain_sdk::SdkError),

    /// Envelope validation (from `twin-core`) failed.
    #[error("envelope validation failed: {0}")]
    Validation(String),

    /// Serialization of an envelope or event payload failed.
    #[error("serialization failed: {0}")]
    Serialization(String),

    /// A retry with the same producer and idempotency key carried a different
    /// payload digest.
    #[error(
        "idempotency conflict: producer {producer} key {key} already accepted with a different payload"
    )]
    IdempotencyConflict {
        /// The producer identifier.
        producer: String,
        /// The idempotency key.
        key: String,
    },

    /// A referenced canonical record (scope, assertion, relation, etc.) was not
    /// found.
    #[error("record not found: {0}")]
    NotFound(String),

    /// An assertion or relation lifecycle transition violated the kernel rules
    /// (e.g. promoting a non-candidate or moving a scope with mismatched
    /// `old_parent`).
    #[error("invalid lifecycle transition: {0}")]
    InvalidLifecycleTransition(String),

    /// A proposed containment move would create a cycle.
    #[error("scope cycle detected: scope {scope} cannot be moved under descendant {descendant}")]
    ScopeCycle { scope: String, descendant: String },

    /// A twin-query protocol validation or fusion error.
    #[error("query protocol error: {0}")]
    QueryProtocol(#[from] twin_query::QueryError),

    /// The requested consistency mode is not supported in this build.
    #[error("unsupported query mode: {0}")]
    UnsupportedQueryMode(String),

    /// The requested lane is not supported in this build.
    #[error("unsupported lane: {0}")]
    UnsupportedLane(String),

    /// The query exceeded its time budget.
    #[error("query timed out after {0:?}")]
    QueryTimeout(Duration),
}
