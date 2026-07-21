//! Assertion lifecycle states and promotion evidence.

use crate::text::NonBlank;

/// Lifecycle states of a typed assertion.
///
/// Every assertion starts as [`AssertionLifecycle::Candidate`]. Only an explicit
/// [`crate::KernelEvent::AssertionPromoted`] carrying [`PromotionEvidence`] can
/// move it to [`AssertionLifecycle::Canonical`]. Retirement and retraction are
/// terminal-with-history states; they never delete the assertion row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionLifecycle {
    /// Inferred, unreviewed, or not yet deterministically verified.
    Candidate,
    /// Explicitly promoted via human approval or deterministic verification.
    Canonical,
    /// No longer active but preserved in history.
    Retired,
    /// Withdrawn or superseded; prior rows and event links are retained.
    Retracted,
}

/// Evidence backing a candidate-to-canonical promotion.
///
/// The kernel requires one of these two evidence kinds before a candidate
/// assertion becomes canonical. The *meaning* of "deterministic verification"
/// is declared by the Domain Pack; the kernel only enforces that evidence is
/// present.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PromotionEvidence {
    /// Human approval of the candidate.
    HumanApproval {
        approver: NonBlank,
        note: Option<String>,
    },
    /// Pack-declared deterministic verification (e.g. a passing test fixture).
    DeterministicVerification {
        method: NonBlank,
        detail: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_serde_roundtrip_all_variants() {
        let variants = [
            AssertionLifecycle::Candidate,
            AssertionLifecycle::Canonical,
            AssertionLifecycle::Retired,
            AssertionLifecycle::Retracted,
        ];
        for lc in variants {
            let json = serde_json::to_string(&lc).expect("serialize");
            let back: AssertionLifecycle = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(lc, back);
        }
    }

    #[test]
    fn lifecycle_serde_uses_snake_case() {
        assert_eq!(
            serde_json::to_string(&AssertionLifecycle::Canonical).expect("serialize"),
            "\"canonical\""
        );
        assert_eq!(
            serde_json::to_string(&AssertionLifecycle::Retracted).expect("serialize"),
            "\"retracted\""
        );
    }

    #[test]
    fn promotion_evidence_human_approval_roundtrip() {
        let e = PromotionEvidence::HumanApproval {
            approver: NonBlank::new("alice").expect("valid"),
            note: Some("approved on review".into()),
        };
        let json = serde_json::to_string(&e).expect("serialize");
        assert!(json.contains("\"kind\":\"human_approval\""));
        let back: PromotionEvidence = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(e, back);
    }

    #[test]
    fn promotion_evidence_deterministic_verification_roundtrip() {
        let e = PromotionEvidence::DeterministicVerification {
            method: NonBlank::new("test-fixture").expect("valid"),
            detail: None,
        };
        let json = serde_json::to_string(&e).expect("serialize");
        assert!(json.contains("\"kind\":\"deterministic_verification\""));
        let back: PromotionEvidence = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(e, back);
    }
}
