//! Validated non-blank text value types.
//!
//! [`NonBlank`] is the shared base that rejects empty or whitespace-only
//! strings. The typed wrappers (e.g. [`ProducerId`], [`ProfileNamespace`])
//! prevent accidental mixing of conceptually distinct text fields while sharing
//! the same validation and on-the-wire representation.

use std::fmt;

use crate::error::{TwinError, TwinResult};

/// A string guaranteed to contain at least one non-whitespace character.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NonBlank(String);

impl NonBlank {
    /// Create a [`NonBlank`] from any string-like input, rejecting blank values.
    pub fn new(value: impl Into<String>) -> TwinResult<Self> {
        let s = value.into();
        if s.trim().is_empty() {
            return Err(TwinError::BlankValue);
        }
        Ok(Self(s))
    }

    /// Borrow the inner string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NonBlank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl serde::Serialize for NonBlank {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for NonBlank {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let s = String::deserialize(de)?;
        Self::new(s).map_err(serde::de::Error::custom)
    }
}

/// Defines a distinct typed wrapper over [`NonBlank`].
macro_rules! nonblank_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(NonBlank);

        impl $name {
            /// Create this value from string-like input, rejecting blanks.
            pub fn new(value: impl Into<String>) -> TwinResult<Self> {
                NonBlank::new(value).map(Self)
            }

            /// Borrow the inner text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                self.0.as_str()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl From<NonBlank> for $name {
            fn from(nb: NonBlank) -> Self {
                Self(nb)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
                self.0.serialize(ser)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
                NonBlank::deserialize(de).map(Self)
            }
        }
    };
}

nonblank_type!(
    /// Identity of the producing adapter or agent that submitted an event.
    ProducerId
);
nonblank_type!(
    /// Mandatory profile namespace preventing collision between mixed domains.
    ProfileNamespace
);
nonblank_type!(
    /// Idempotency key scoped to a single producer for deduplication of retries.
    IdempotencyKey
);
nonblank_type!(
    /// External source identity backing a canonical assertion or event.
    SourceIdentity
);
nonblank_type!(
    /// Revision of the external source backing a canonical assertion or event.
    SourceRevision
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonblank_rejects_blank_values() {
        assert!(matches!(NonBlank::new(""), Err(TwinError::BlankValue)));
        assert!(matches!(NonBlank::new("   "), Err(TwinError::BlankValue)));
        assert!(matches!(NonBlank::new("\t\n "), Err(TwinError::BlankValue)));
        assert!(NonBlank::new("hello").is_ok());
    }

    #[test]
    fn typed_nonblank_rejects_blank_values() {
        assert!(ProducerId::new("").is_err());
        assert!(ProfileNamespace::new("  ").is_err());
        assert!(IdempotencyKey::new("").is_err());
        assert!(SourceIdentity::new("\t").is_err());
        assert!(SourceRevision::new(" ").is_err());
        assert!(ProducerId::new("adapter-1").is_ok());
    }

    #[test]
    fn nonblank_serde_roundtrip() {
        let nb = NonBlank::new("world").expect("valid");
        let json = serde_json::to_string(&nb).expect("serialize");
        assert_eq!(json, "\"world\"");
        let back: NonBlank = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(nb, back);
    }

    #[test]
    fn nonblank_serde_rejects_blank() {
        assert!(serde_json::from_str::<NonBlank>("\"   \"").is_err());
        assert!(serde_json::from_str::<ProfileNamespace>("\"\"").is_err());
    }

    #[test]
    fn typed_nonblank_serde_roundtrip() {
        let id = SourceRevision::new("ab0123").expect("valid");
        let json = serde_json::to_string(&id).expect("serialize");
        let back: SourceRevision = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(id, back);
    }
}
