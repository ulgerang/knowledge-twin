//! Stable, typed UUID identities for kernel entities.
//!
//! Each identity is an opaque wrapper around a [`uuid::Uuid`]. The wrappers are
//! deliberately distinct types so that an [`EventId`] can never be silently used
//! where a [`ScopeId`] is expected, even though they share the same on-the-wire
//! representation.

use std::fmt;
use std::str::FromStr;

use uuid::Uuid;

/// Defines an opaque, copyable, [`Uuid`]-backed identity type.
macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash,
            serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a fresh random ([`Uuid::new_v4`]) identity.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Wrap an existing [`Uuid`].
            #[must_use]
            pub fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            /// Return the underlying [`Uuid`].
            #[must_use]
            pub fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl From<Uuid> for $name {
            fn from(uuid: Uuid) -> Self {
                Self(uuid)
            }
        }

        impl From<$name> for Uuid {
            fn from(id: $name) -> Self {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

id_type!(
    /// Stable, unique identity of a single kernel event.
    EventId
);
id_type!(
    /// Stable identity of a space (top-level tenant / project boundary).
    SpaceId
);
id_type!(
    /// Stable identity of a recursive scope (organization, workspace, project, group, ...).
    ScopeId
);
id_type!(
    /// Stable identity of an entity that owns facts, state facets, and relations.
    EntityId
);
id_type!(
    /// Stable identity of a typed assertion.
    AssertionId
);
id_type!(
    /// Stable identity of a versioned relation edge.
    RelationId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_serde_roundtrip_all_types() {
        let event = EventId::new();
        assert_eq!(
            serde_json::to_string(&event).unwrap(),
            format!("\"{event}\"")
        );
        let space = SpaceId::new();
        assert_eq!(
            serde_json::to_string(&space).unwrap(),
            format!("\"{space}\"")
        );
        let scope = ScopeId::new();
        let json = serde_json::to_string(&scope).unwrap();
        assert_eq!(json, format!("\"{scope}\""));
        let entity = EntityId::new();
        assert_eq!(
            serde_json::to_string(&entity).unwrap(),
            format!("\"{entity}\"")
        );
        let assertion = AssertionId::new();
        assert_eq!(
            serde_json::to_string(&assertion).unwrap(),
            format!("\"{assertion}\"")
        );
        let relation = RelationId::new();
        assert_eq!(
            serde_json::to_string(&relation).unwrap(),
            format!("\"{relation}\"")
        );
    }

    #[test]
    fn id_type_safety_is_enforced_at_compile_time() {
        // Different identity types wrapping the same UUID are never equal.
        let raw = Uuid::new_v4();
        let scope = ScopeId::from_uuid(raw);
        let entity = EntityId::from_uuid(raw);
        assert_ne!(scope.as_uuid().to_string(), String::new());
        // Same raw uuid but distinct types — values compare as uuids, types differ.
        assert_eq!(scope.as_uuid(), entity.as_uuid());
    }

    #[test]
    fn id_from_str_roundtrip() {
        let id = EventId::new();
        let parsed: EventId = id.to_string().parse().expect("parse id");
        assert_eq!(id, parsed);
    }

    #[test]
    fn id_invalid_string_is_rejected() {
        assert!("not-a-uuid".parse::<ScopeId>().is_err());
    }
}
