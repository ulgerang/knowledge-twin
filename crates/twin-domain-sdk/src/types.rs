//! Protocol v1 type definitions.

use serde_json::Value;
use twin_core::{EventEnvelope, SpaceId};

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
    pub authority_policy: String,
    pub query_policy: String,
    pub migrations: Vec<MigrationDeclaration>,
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
