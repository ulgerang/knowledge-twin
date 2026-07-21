//! SDK-level errors.

use crate::types::CompatibilityReason;
use thiserror::Error;

/// Errors returned by SDK validation functions.
#[derive(Debug, Error)]
pub enum SdkError {
    #[error("protocol version mismatch: expected {expected}, got {actual}")]
    ProtocolVersionMismatch { expected: u16, actual: u16 },

    #[error("pack reference mismatch: expected {expected}, got {actual}")]
    PackMismatch { expected: String, actual: String },

    #[error("undeclared profile: {profile}")]
    UndeclaredProfile { profile: String },

    #[error("unsupported payload version: expected {expected}, got {actual}")]
    UnsupportedPayloadVersion { expected: u16, actual: u16 },

    #[error("invalid event envelope: {0}")]
    InvalidEventEnvelope(String),

    #[error("incompatible manifest: {reasons:?}")]
    IncompatibleManifest { reasons: Vec<CompatibilityReason> },

    #[error("blank request ID")]
    BlankRequestId,

    #[error("invalid result limit {actual}: must be {min}..={max}")]
    InvalidResultLimit { min: u32, max: u32, actual: u32 },

    #[error("undeclared target profile: {profile}")]
    UndeclaredTargetProfile { profile: String },

    #[error("duplicate target profile: {profile}")]
    DuplicateTargetProfile { profile: String },

    #[error("target profiles must not be empty")]
    EmptyTargetProfiles,

    #[error("invalid payload version: expected {expected}, got {actual}")]
    InvalidPayloadVersion { expected: u16, actual: u16 },

    #[error("invalid AsOf ledger sequence: got {actual}, must be >= 1")]
    InvalidAsOfLedger { actual: i64 },
}
