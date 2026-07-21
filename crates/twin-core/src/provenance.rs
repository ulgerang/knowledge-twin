//! Provenance: who or what produced an assertion and with what authority.

use crate::error::{TwinError, TwinResult};
use crate::text::NonBlank;

/// Provenance recorded alongside an event or assertion.
///
/// `actor` and `method` are opaque, domain-neutral strings. `confidence`, when
/// present, must be a finite value in the inclusive range `[0.0, 1.0]`. The
/// kernel stores this metadata; Domain Packs interpret its meaning.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Provenance {
    actor: NonBlank,
    method: NonBlank,
    confidence: Option<f64>,
}

impl Provenance {
    /// Create provenance, validating the optional confidence.
    pub fn new(actor: NonBlank, method: NonBlank, confidence: Option<f64>) -> TwinResult<Self> {
        if let Some(c) = confidence {
            validate_confidence(c)?;
        }
        Ok(Self {
            actor,
            method,
            confidence,
        })
    }

    /// The actor (agent, adapter, or human) that produced the assertion.
    #[must_use]
    pub fn actor(&self) -> &str {
        self.actor.as_str()
    }

    /// The authority method name (e.g. `"human"`, `"verification"`, `"inference"`).
    #[must_use]
    pub fn method(&self) -> &str {
        self.method.as_str()
    }

    /// The optional finite `[0.0, 1.0]` confidence value.
    #[must_use]
    pub fn confidence(&self) -> Option<f64> {
        self.confidence
    }
}

/// Reject non-finite or out-of-range confidence values.
fn validate_confidence(c: f64) -> TwinResult<()> {
    if c.is_finite() && (0.0..=1.0).contains(&c) {
        Ok(())
    } else {
        Err(TwinError::ConfidenceOutOfRange(c))
    }
}

impl<'de> serde::Deserialize<'de> for Provenance {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        struct Wire {
            actor: NonBlank,
            method: NonBlank,
            confidence: Option<f64>,
        }
        let w = Wire::deserialize(deserializer)?;
        Self::new(w.actor, w.method, w.confidence).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nb(s: &str) -> NonBlank {
        NonBlank::new(s).expect("valid nonblank")
    }

    #[test]
    fn confidence_boundaries_accepted() {
        assert!(Provenance::new(nb("a"), nb("human"), Some(0.0)).is_ok());
        assert!(Provenance::new(nb("a"), nb("human"), Some(1.0)).is_ok());
        assert!(Provenance::new(nb("a"), nb("human"), Some(0.5)).is_ok());
        assert!(Provenance::new(nb("a"), nb("human"), None).is_ok());
    }

    #[test]
    fn confidence_above_range_rejected() {
        assert!(matches!(
            Provenance::new(nb("a"), nb("human"), Some(1.5)),
            Err(TwinError::ConfidenceOutOfRange(1.5))
        ));
    }

    #[test]
    fn confidence_below_range_rejected() {
        assert!(matches!(
            Provenance::new(nb("a"), nb("human"), Some(-0.1)),
            Err(TwinError::ConfidenceOutOfRange(-0.1))
        ));
    }

    #[test]
    fn nonfinite_confidence_rejected() {
        assert!(Provenance::new(nb("a"), nb("human"), Some(f64::NAN)).is_err());
        assert!(Provenance::new(nb("a"), nb("human"), Some(f64::INFINITY)).is_err());
        assert!(Provenance::new(nb("a"), nb("human"), Some(f64::NEG_INFINITY)).is_err());
    }

    #[test]
    fn provenance_serde_roundtrip() {
        let p = Provenance::new(nb("agent-1"), nb("human"), Some(0.9)).expect("valid");
        let json = serde_json::to_string(&p).expect("serialize");
        let back: Provenance = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(p, back);
    }

    #[test]
    fn provenance_serde_validates_confidence() {
        let json = r#"{"actor":"a","method":"m","confidence":2.0}"#;
        assert!(serde_json::from_str::<Provenance>(json).is_err());
    }
}
