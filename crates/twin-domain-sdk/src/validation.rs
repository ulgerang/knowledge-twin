//! Validation logic for pack manifests, event submissions, and query envelopes.

use std::collections::HashSet;

use crate::error::SdkError;
use crate::types::{
    CompatibilityReason, CompatibilityReport, PackEventSubmission, PackManifest, PackQueryEnvelope,
    QueryConsistency,
};
use crate::{KERNEL_VERSION, PROTOCOL_VERSION};

/// Maximum number of results a single query may request.
pub const MAX_QUERY_RESULT_LIMIT: u32 = 500;

/// Check a pack manifest for compatibility with the current kernel.
///
/// Returns a deterministic [`CompatibilityReport`] listing all rejection
/// reasons found (not short-circuiting).
pub fn check_manifest_compatibility(manifest: &PackManifest) -> CompatibilityReport {
    let mut reasons = Vec::new();

    // 1. Protocol version
    if manifest.protocol_version != PROTOCOL_VERSION {
        reasons.push(CompatibilityReason::ProtocolVersionMismatch {
            expected: PROTOCOL_VERSION,
            actual: manifest.protocol_version,
        });
    }

    // 2. Kernel version range
    match KERNEL_VERSION.parse::<semver::Version>() {
        Ok(kv) => {
            if !manifest.kernel_range.matches(&kv) {
                reasons.push(CompatibilityReason::KernelVersionUnsupported {
                    required_range: manifest.kernel_range.to_string(),
                    kernel_version: KERNEL_VERSION.to_string(),
                });
            }
        }
        Err(_) => {
            reasons.push(CompatibilityReason::KernelVersionUnsupported {
                required_range: manifest.kernel_range.to_string(),
                kernel_version: KERNEL_VERSION.to_string(),
            });
        }
    }

    // 3. Blank pack_id
    if manifest.pack_id.trim().is_empty() {
        reasons.push(CompatibilityReason::BlankPackId);
    }

    // 4. Blank authority_policy
    if manifest.authority_policy.trim().is_empty() {
        reasons.push(CompatibilityReason::BlankAuthorityPolicy);
    }

    // 5. Blank query_policy
    if manifest.query_policy.trim().is_empty() {
        reasons.push(CompatibilityReason::BlankQueryPolicy);
    }

    // 6. Blank / duplicate profiles
    {
        if manifest.profiles.is_empty() {
            reasons.push(CompatibilityReason::EmptyProfiles);
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for p in &manifest.profiles {
            if p.trim().is_empty() {
                reasons.push(CompatibilityReason::BlankProfile { profile: p.clone() });
            }
            if !seen.insert(p.as_str()) {
                reasons.push(CompatibilityReason::DuplicateProfile { profile: p.clone() });
            }
        }
    }

    // 7. Namespace prefixes: empty, not ending in colon, duplicate
    {
        if manifest.namespace_prefixes.is_empty() {
            reasons.push(CompatibilityReason::EmptyNamespacePrefixes);
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for pfx in &manifest.namespace_prefixes {
            if pfx.is_empty() {
                reasons.push(CompatibilityReason::EmptyPrefix);
            } else if !pfx.ends_with(':') {
                reasons.push(CompatibilityReason::InvalidPrefix {
                    prefix: pfx.clone(),
                });
            }
            if !seen.insert(pfx.as_str()) {
                reasons.push(CompatibilityReason::DuplicatePrefix {
                    prefix: pfx.clone(),
                });
            }
        }
    }

    // 8. Vocabulary: blank, non-namespaced, duplicate
    for (kind, entries) in [
        ("entity_types", &manifest.entity_types),
        ("event_types", &manifest.event_types),
        ("relation_types", &manifest.relation_types),
        ("state_facets", &manifest.state_facets),
    ] {
        let mut seen: HashSet<&str> = HashSet::new();
        for entry in entries {
            if entry.trim().is_empty() {
                reasons.push(CompatibilityReason::BlankVocabularyEntry {
                    vocabulary_kind: kind.to_string(),
                    entry: entry.clone(),
                });
                continue;
            }
            if !is_namespaced(entry, &manifest.namespace_prefixes) {
                reasons.push(CompatibilityReason::NonNamespacedVocabulary {
                    vocabulary_kind: kind.to_string(),
                    entry: entry.clone(),
                    valid_prefixes: manifest.namespace_prefixes.clone(),
                });
            }
            if !seen.insert(entry.as_str()) {
                reasons.push(CompatibilityReason::DuplicateVocabulary {
                    vocabulary_kind: kind.to_string(),
                    entry: entry.clone(),
                });
            }
        }
    }

    // 9. Migration checks
    // 9a. Blank descriptions
    for mig in &manifest.migrations {
        if mig.description.trim().is_empty() {
            reasons.push(CompatibilityReason::BlankMigrationDescription {
                from: mig.from_version.to_string(),
                to: mig.to_version.to_string(),
            });
        }
    }

    // 9b. from >= to (inverted)
    for mig in &manifest.migrations {
        if mig.from_version >= mig.to_version {
            reasons.push(CompatibilityReason::InvalidMigrationOrder {
                from: mig.from_version.to_string(),
                to: mig.to_version.to_string(),
            });
        }
    }

    // 9c. Duplicate from versions
    {
        let mut from_seen: HashSet<String> = HashSet::new();
        for mig in &manifest.migrations {
            let fv = mig.from_version.to_string();
            if !from_seen.insert(fv.clone()) {
                reasons.push(CompatibilityReason::DuplicateMigrationFrom { from: fv });
            }
        }
    }

    // 9d. Chain gaps (noncontiguous)
    for window in manifest.migrations.windows(2) {
        if window[0].to_version != window[1].from_version {
            reasons.push(CompatibilityReason::MigrationChainGap {
                expected: window[0].to_version.to_string(),
                actual: window[1].from_version.to_string(),
            });
        }
    }

    // 9e. Nonempty chain must end at pack_version
    if let Some(last) = manifest.migrations.last()
        && last.to_version != manifest.pack_version
    {
        reasons.push(CompatibilityReason::MigrationChainNotAtPackVersion {
            final_version: last.to_version.to_string(),
            pack_version: manifest.pack_version.to_string(),
        });
    }

    let compatible = reasons.is_empty();
    CompatibilityReport {
        compatible,
        pack_id: manifest.pack_id.clone(),
        pack_version: manifest.pack_version.clone(),
        protocol_version: manifest.protocol_version,
        kernel_version: KERNEL_VERSION.to_string(),
        reasons,
    }
}

/// Validate an event submission against a pack manifest.
///
/// First checks that the manifest itself is compatible with the kernel.
/// Then checks protocol version, pack reference, declared profile, kernel
/// payload version, and inner envelope validity.
pub fn validate_event_submission(
    submission: &PackEventSubmission,
    manifest: &PackManifest,
) -> Result<(), SdkError> {
    // Reject incompatible manifest before accepting the submission.
    let report = check_manifest_compatibility(manifest);
    if !report.compatible {
        return Err(SdkError::IncompatibleManifest {
            reasons: report.reasons,
        });
    }

    if submission.protocol_version != PROTOCOL_VERSION {
        return Err(SdkError::ProtocolVersionMismatch {
            expected: PROTOCOL_VERSION,
            actual: submission.protocol_version,
        });
    }

    if submission.pack_ref.pack_id != manifest.pack_id
        || submission.pack_ref.pack_version != manifest.pack_version
    {
        return Err(SdkError::PackMismatch {
            expected: format!("{} {}", manifest.pack_id, manifest.pack_version),
            actual: format!(
                "{} {}",
                submission.pack_ref.pack_id, submission.pack_ref.pack_version
            ),
        });
    }

    let profile_str = submission.envelope.profile.as_str();
    if !manifest.profiles.iter().any(|p| p == profile_str) {
        return Err(SdkError::UndeclaredProfile {
            profile: profile_str.to_string(),
        });
    }

    let payload_ver = submission.envelope.event.payload_version();
    if payload_ver != twin_core::KERNEL_PAYLOAD_VERSION {
        return Err(SdkError::UnsupportedPayloadVersion {
            expected: twin_core::KERNEL_PAYLOAD_VERSION,
            actual: payload_ver,
        });
    }

    submission
        .envelope
        .validate()
        .map_err(|e| SdkError::InvalidEventEnvelope(e.to_string()))?;

    Ok(())
}

/// Validate a query envelope against a pack manifest.
///
/// Enforces protocol version, exact pack reference, compatible manifest,
/// nonblank request ID, `payload_version` 1, `result_limit` in
/// `1..=MAX_QUERY_RESULT_LIMIT`, nonempty unique target profiles all declared
/// by the manifest, and `AsOf { ledger_sequence >= 1 }`.
pub fn validate_query_envelope(
    query: &PackQueryEnvelope,
    manifest: &PackManifest,
) -> Result<(), SdkError> {
    // 1. Protocol version
    if query.protocol_version != PROTOCOL_VERSION {
        return Err(SdkError::ProtocolVersionMismatch {
            expected: PROTOCOL_VERSION,
            actual: query.protocol_version,
        });
    }

    // 2. Pack reference match
    if query.pack_ref.pack_id != manifest.pack_id
        || query.pack_ref.pack_version != manifest.pack_version
    {
        return Err(SdkError::PackMismatch {
            expected: format!("{} {}", manifest.pack_id, manifest.pack_version),
            actual: format!("{} {}", query.pack_ref.pack_id, query.pack_ref.pack_version),
        });
    }

    // 3. Compatible manifest
    let report = check_manifest_compatibility(manifest);
    if !report.compatible {
        return Err(SdkError::IncompatibleManifest {
            reasons: report.reasons,
        });
    }

    // 4. Nonblank request ID
    if query.request_id.trim().is_empty() {
        return Err(SdkError::BlankRequestId);
    }

    // 5. payload_version must be 1
    if query.payload_version != 1 {
        return Err(SdkError::InvalidPayloadVersion {
            expected: 1,
            actual: query.payload_version,
        });
    }

    // 6. result_limit range
    if query.result_limit < 1 || query.result_limit > MAX_QUERY_RESULT_LIMIT {
        return Err(SdkError::InvalidResultLimit {
            min: 1,
            max: MAX_QUERY_RESULT_LIMIT,
            actual: query.result_limit,
        });
    }

    // 7. Nonempty unique target profiles all declared by manifest
    if query.target_profiles.is_empty() {
        return Err(SdkError::EmptyTargetProfiles);
    }

    {
        let mut seen: HashSet<&str> = HashSet::new();
        for p in &query.target_profiles {
            if !seen.insert(p.as_str()) {
                return Err(SdkError::DuplicateTargetProfile { profile: p.clone() });
            }
            if !manifest.profiles.iter().any(|mp| mp == p) {
                return Err(SdkError::UndeclaredTargetProfile { profile: p.clone() });
            }
        }
    }

    // 8. AsOf ledger_sequence >= 1
    if let QueryConsistency::AsOf { ledger_sequence } = &query.consistency
        && *ledger_sequence < 1
    {
        return Err(SdkError::InvalidAsOfLedger {
            actual: *ledger_sequence,
        });
    }

    Ok(())
}

/// Check whether `entry` starts with one of the declared namespace prefixes.
/// Empty prefixes never match.
fn is_namespaced(entry: &str, prefixes: &[String]) -> bool {
    prefixes
        .iter()
        .any(|p| !p.is_empty() && entry.starts_with(p.as_str()))
}
