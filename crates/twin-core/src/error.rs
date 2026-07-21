//! Validation and domain errors for the Knowledge Twin kernel.

use thiserror::Error;

/// A `Result` specialized to [`TwinError`].
pub type TwinResult<T> = Result<T, TwinError>;

/// Errors produced while constructing or validating kernel value types.
///
/// These errors are storage-independent. Persistence-layer failures (such as a
/// SQLX error or an idempotency conflict) are reported by the storage crate
/// using its own error type, not by [`TwinError`].
#[derive(Debug, Error)]
pub enum TwinError {
    /// A text value that must be non-blank was empty or whitespace-only.
    #[error("value cannot be empty or blank")]
    BlankValue,

    /// A provenance confidence was outside the finite inclusive range `[0.0, 1.0]`.
    #[error("confidence must be a finite number in [0.0, 1.0], got {0}")]
    ConfidenceOutOfRange(f64),

    /// The event payload version is not supported by this kernel build.
    #[error("unsupported kernel payload version {actual}; expected {expected}")]
    UnsupportedPayloadVersion {
        /// Version supported by this kernel build.
        expected: u16,
        /// Version supplied by the producer.
        actual: u16,
    },

    /// A structurally valid envelope failed a kernel consistency rule.
    #[error("event envelope validation failed: {0}")]
    Envelope(String),
}
