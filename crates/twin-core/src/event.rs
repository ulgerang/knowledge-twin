//! Versioned, domain-neutral kernel events and the event envelope.

use time::OffsetDateTime;

use crate::error::{TwinError, TwinResult};
use crate::id::{AssertionId, EntityId, EventId, RelationId, ScopeId, SpaceId};
use crate::lifecycle::PromotionEvidence;
use crate::provenance::Provenance;
use crate::text::{
    IdempotencyKey, NonBlank, ProducerId, ProfileNamespace, SourceIdentity, SourceRevision,
};

/// Payload version for all Phase 1 kernel events.
pub const KERNEL_PAYLOAD_VERSION: u16 = 1;

/// Domain-neutral structural kernel events.
///
/// These events describe *structure* (spaces, scopes, entities, assertions,
/// relations) only. Domain meaning lives in Domain Pack payload values (e.g.
/// the opaque `value` of [`KernelEvent::EntityStateFacetSet`]), never in these
/// enum variants.
///
/// The `payload_version` field allows each payload shape to evolve
/// independently while remaining forward-compatible.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KernelEvent {
    /// Register a new space (top-level tenant / project boundary).
    SpaceRegistered { payload_version: u16 },
    /// Create a scope under an optional parent (`None` for a root).
    ScopeCreated {
        payload_version: u16,
        parent: Option<ScopeId>,
        label: NonBlank,
    },
    /// Move a scope to a new canonical parent, preserving the prior interval.
    ScopeMoved {
        payload_version: u16,
        scope: ScopeId,
        new_parent: Option<ScopeId>,
        old_parent: Option<ScopeId>,
    },
    /// Register an entity within a scope.
    EntityRegistered {
        payload_version: u16,
        scope: ScopeId,
        label: NonBlank,
    },
    /// Set or update an opaque, pack-defined state facet on an entity.
    EntityStateFacetSet {
        payload_version: u16,
        entity: EntityId,
        facet: NonBlank,
        value: serde_json::Value,
    },
    /// Propose a candidate assertion (subject-predicate-object).
    AssertionProposed {
        payload_version: u16,
        assertion: AssertionId,
        subject: EntityId,
        predicate: NonBlank,
        object: serde_json::Value,
    },
    /// Promote a candidate assertion to canonical, requiring evidence.
    AssertionPromoted {
        payload_version: u16,
        assertion: AssertionId,
        evidence: PromotionEvidence,
    },
    /// Retire an assertion (no longer active but preserved in history).
    AssertionRetired {
        payload_version: u16,
        assertion: AssertionId,
        reason: NonBlank,
    },
    /// Retract an assertion (withdrawn or superseded, history preserved).
    AssertionRetracted {
        payload_version: u16,
        assertion: AssertionId,
        reason: NonBlank,
    },
    /// Activate a typed, directed relation between two entities.
    ///
    /// `object_space` and `object_profile` make the cross-project and
    /// cross-profile boundary of the target entity explicit.
    RelationActivated {
        payload_version: u16,
        relation: RelationId,
        subject: EntityId,
        predicate: NonBlank,
        object: EntityId,
        object_space: SpaceId,
        object_profile: ProfileNamespace,
    },
    /// Retire a relation edge (history preserved).
    RelationRetired {
        payload_version: u16,
        relation: RelationId,
        reason: NonBlank,
    },
}

impl KernelEvent {
    /// Return the payload version of this event.
    #[must_use]
    pub fn payload_version(&self) -> u16 {
        match self {
            Self::SpaceRegistered { payload_version }
            | Self::ScopeCreated {
                payload_version, ..
            }
            | Self::ScopeMoved {
                payload_version, ..
            }
            | Self::EntityRegistered {
                payload_version, ..
            }
            | Self::EntityStateFacetSet {
                payload_version, ..
            }
            | Self::AssertionProposed {
                payload_version, ..
            }
            | Self::AssertionPromoted {
                payload_version, ..
            }
            | Self::AssertionRetired {
                payload_version, ..
            }
            | Self::AssertionRetracted {
                payload_version, ..
            }
            | Self::RelationActivated {
                payload_version, ..
            }
            | Self::RelationRetired {
                payload_version, ..
            } => *payload_version,
        }
    }

    /// Return the stable snake_case type discriminator for this event variant.
    ///
    /// The string matches the `type` field produced by serde serialization so
    /// that storage, indexing, and replay can use a single source of truth.
    #[must_use]
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::SpaceRegistered { .. } => "space_registered",
            Self::ScopeCreated { .. } => "scope_created",
            Self::ScopeMoved { .. } => "scope_moved",
            Self::EntityRegistered { .. } => "entity_registered",
            Self::EntityStateFacetSet { .. } => "entity_state_facet_set",
            Self::AssertionProposed { .. } => "assertion_proposed",
            Self::AssertionPromoted { .. } => "assertion_promoted",
            Self::AssertionRetired { .. } => "assertion_retired",
            Self::AssertionRetracted { .. } => "assertion_retracted",
            Self::RelationActivated { .. } => "relation_activated",
            Self::RelationRetired { .. } => "relation_retired",
        }
    }
}

/// A validated event envelope submitted through the public kernel protocol.
///
/// `event_id` is the stable identity; `occurred_at` is when the domain event
/// happened. Recording time and ledger sequence are assigned by PostgreSQL and
/// therefore do not appear here.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct EventEnvelope {
    /// Stable, unique identity of this event.
    pub event_id: EventId,
    /// The producer (adapter or agent) that submitted the event.
    pub producer_id: ProducerId,
    /// Idempotency key scoped to the producer.
    pub idempotency_key: IdempotencyKey,
    /// The space this event belongs to.
    pub space: SpaceId,
    /// The scope context, if applicable to the event type.
    pub scope: Option<ScopeId>,
    /// The entity context, if applicable to the event type.
    pub entity: Option<EntityId>,
    /// The mandatory profile namespace.
    pub profile: ProfileNamespace,
    /// When the domain event occurred.
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
    /// The external source identity.
    pub source: SourceIdentity,
    /// The external source revision.
    pub source_revision: SourceRevision,
    /// Provenance (actor, method, optional confidence).
    pub provenance: Provenance,
    /// The versioned kernel event payload.
    pub event: KernelEvent,
}

impl EventEnvelope {
    /// Validate kernel consistency rules for this envelope.
    ///
    /// These are lightweight structural checks; deeper semantic validation (such
    /// as scope-cycle detection) is performed by the storage layer.
    pub fn validate(&self) -> TwinResult<()> {
        let actual_version = self.event.payload_version();
        if actual_version != KERNEL_PAYLOAD_VERSION {
            return Err(TwinError::UnsupportedPayloadVersion {
                expected: KERNEL_PAYLOAD_VERSION,
                actual: actual_version,
            });
        }

        match &self.event {
            KernelEvent::SpaceRegistered { .. }
                if self.scope.is_some() || self.entity.is_some() =>
            {
                return Err(TwinError::Envelope(
                    "space registration must not set scope or entity".into(),
                ));
            }
            KernelEvent::ScopeCreated { .. } | KernelEvent::ScopeMoved { .. }
                if self.entity.is_some() =>
            {
                return Err(TwinError::Envelope(
                    "scope events must not set entity".into(),
                ));
            }
            KernelEvent::ScopeCreated { .. } if self.scope.is_none() => {
                return Err(TwinError::Envelope(
                    "scope creation must identify the created scope".into(),
                ));
            }
            KernelEvent::ScopeMoved { scope, .. } if self.scope != Some(*scope) => {
                return Err(TwinError::Envelope(
                    "scope movement payload and envelope scope must match".into(),
                ));
            }
            KernelEvent::EntityRegistered { scope, .. }
                if self.scope != Some(*scope) || self.entity.is_none() =>
            {
                return Err(TwinError::Envelope(
                    "entity registration requires a matching scope and entity identity".into(),
                ));
            }
            KernelEvent::EntityStateFacetSet { entity, .. } if self.entity != Some(*entity) => {
                return Err(TwinError::Envelope(
                    "state-facet payload and envelope entity must match".into(),
                ));
            }
            KernelEvent::AssertionProposed { subject, .. }
            | KernelEvent::RelationActivated { subject, .. }
                if self.entity != Some(*subject) =>
            {
                return Err(TwinError::Envelope(
                    "subject payload and envelope entity must match".into(),
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

impl<'de> serde::Deserialize<'de> for EventEnvelope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        struct Wire {
            event_id: EventId,
            producer_id: ProducerId,
            idempotency_key: IdempotencyKey,
            space: SpaceId,
            scope: Option<ScopeId>,
            entity: Option<EntityId>,
            profile: ProfileNamespace,
            #[serde(with = "time::serde::rfc3339")]
            occurred_at: OffsetDateTime,
            source: SourceIdentity,
            source_revision: SourceRevision,
            provenance: Provenance,
            event: KernelEvent,
        }
        let w = Wire::deserialize(deserializer)?;
        let env = Self {
            event_id: w.event_id,
            producer_id: w.producer_id,
            idempotency_key: w.idempotency_key,
            space: w.space,
            scope: w.scope,
            entity: w.entity,
            profile: w.profile,
            occurred_at: w.occurred_at,
            source: w.source,
            source_revision: w.source_revision,
            provenance: w.provenance,
            event: w.event,
        };
        env.validate().map_err(serde::de::Error::custom)?;
        Ok(env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::NonBlank;

    fn nb(s: &str) -> NonBlank {
        NonBlank::new(s).expect("valid nonblank")
    }

    fn profile(s: &str) -> ProfileNamespace {
        ProfileNamespace::new(s).expect("valid profile")
    }

    fn provenance() -> Provenance {
        Provenance::new(nb("agent-1"), nb("human"), Some(0.8)).expect("valid provenance")
    }

    fn fixed_time() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("valid timestamp")
    }

    fn make_envelope(
        event: KernelEvent,
        scope: Option<ScopeId>,
        entity: Option<EntityId>,
    ) -> EventEnvelope {
        EventEnvelope {
            event_id: EventId::new(),
            producer_id: ProducerId::new("test-producer").expect("valid"),
            idempotency_key: IdempotencyKey::new("key-1").expect("valid"),
            space: SpaceId::new(),
            scope,
            entity,
            profile: profile("default"),
            occurred_at: fixed_time(),
            source: SourceIdentity::new("test-src").expect("valid"),
            source_revision: SourceRevision::new("rev-1").expect("valid"),
            provenance: provenance(),
            event,
        }
    }

    // -- JSON value roundtrips --------------------------------------------

    #[test]
    fn entity_state_facet_scalar_json_roundtrip() {
        let ev = KernelEvent::EntityStateFacetSet {
            payload_version: KERNEL_PAYLOAD_VERSION,
            entity: EntityId::new(),
            facet: nb("status"),
            value: serde_json::json!("verified"),
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        let back: KernelEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }

    #[test]
    fn entity_state_facet_json_object_roundtrip() {
        let ev = KernelEvent::EntityStateFacetSet {
            payload_version: KERNEL_PAYLOAD_VERSION,
            entity: EntityId::new(),
            facet: nb("metadata"),
            value: serde_json::json!({"level": 3, "active": true}),
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        let back: KernelEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }

    #[test]
    fn assertion_proposed_scalar_object_roundtrip() {
        let ev = KernelEvent::AssertionProposed {
            payload_version: KERNEL_PAYLOAD_VERSION,
            assertion: AssertionId::new(),
            subject: EntityId::new(),
            predicate: nb("status"),
            object: serde_json::json!("active"),
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        let back: KernelEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }

    #[test]
    fn assertion_proposed_json_object_roundtrip() {
        let ev = KernelEvent::AssertionProposed {
            payload_version: KERNEL_PAYLOAD_VERSION,
            assertion: AssertionId::new(),
            subject: EntityId::new(),
            predicate: nb("has_attribute"),
            object: serde_json::json!({"name": "attribute-a", "priority": "high"}),
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        let back: KernelEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }

    #[test]
    fn kernel_event_serde_roundtrip_assertion_promoted() {
        let ev = KernelEvent::AssertionPromoted {
            payload_version: KERNEL_PAYLOAD_VERSION,
            assertion: AssertionId::new(),
            evidence: PromotionEvidence::DeterministicVerification {
                method: nb("test-fixture"),
                detail: None,
            },
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        let back: KernelEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }

    #[test]
    fn relation_activated_roundtrip_with_boundary() {
        let ev = KernelEvent::RelationActivated {
            payload_version: KERNEL_PAYLOAD_VERSION,
            relation: RelationId::new(),
            subject: EntityId::new(),
            predicate: nb("related_to"),
            object: EntityId::new(),
            object_space: SpaceId::new(),
            object_profile: profile("external"),
        };
        let json = serde_json::to_string(&ev).expect("serialize");
        assert!(json.contains("\"object_space\""));
        assert!(json.contains("\"object_profile\""));
        let back: KernelEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(ev, back);
    }

    // -- event_type() discriminators --------------------------------------

    #[test]
    fn event_type_returns_stable_snake_case() {
        assert_eq!(
            KernelEvent::SpaceRegistered { payload_version: 1 }.event_type(),
            "space_registered"
        );
        assert_eq!(
            KernelEvent::ScopeCreated {
                payload_version: 1,
                parent: None,
                label: nb("root")
            }
            .event_type(),
            "scope_created"
        );
        assert_eq!(
            KernelEvent::ScopeMoved {
                payload_version: 1,
                scope: ScopeId::new(),
                new_parent: None,
                old_parent: None
            }
            .event_type(),
            "scope_moved"
        );
        assert_eq!(
            KernelEvent::EntityRegistered {
                payload_version: 1,
                scope: ScopeId::new(),
                label: nb("ent")
            }
            .event_type(),
            "entity_registered"
        );
        assert_eq!(
            KernelEvent::EntityStateFacetSet {
                payload_version: 1,
                entity: EntityId::new(),
                facet: nb("f"),
                value: serde_json::json!(1),
            }
            .event_type(),
            "entity_state_facet_set"
        );
        assert_eq!(
            KernelEvent::AssertionProposed {
                payload_version: 1,
                assertion: AssertionId::new(),
                subject: EntityId::new(),
                predicate: nb("p"),
                object: serde_json::json!(1),
            }
            .event_type(),
            "assertion_proposed"
        );
        assert_eq!(
            KernelEvent::AssertionPromoted {
                payload_version: 1,
                assertion: AssertionId::new(),
                evidence: PromotionEvidence::DeterministicVerification {
                    method: nb("m"),
                    detail: None
                }
            }
            .event_type(),
            "assertion_promoted"
        );
        assert_eq!(
            KernelEvent::AssertionRetired {
                payload_version: 1,
                assertion: AssertionId::new(),
                reason: nb("r")
            }
            .event_type(),
            "assertion_retired"
        );
        assert_eq!(
            KernelEvent::AssertionRetracted {
                payload_version: 1,
                assertion: AssertionId::new(),
                reason: nb("r")
            }
            .event_type(),
            "assertion_retracted"
        );
        assert_eq!(
            KernelEvent::RelationActivated {
                payload_version: 1,
                relation: RelationId::new(),
                subject: EntityId::new(),
                predicate: nb("p"),
                object: EntityId::new(),
                object_space: SpaceId::new(),
                object_profile: profile("d")
            }
            .event_type(),
            "relation_activated"
        );
        assert_eq!(
            KernelEvent::RelationRetired {
                payload_version: 1,
                relation: RelationId::new(),
                reason: nb("r")
            }
            .event_type(),
            "relation_retired"
        );
    }

    // -- serde tag consistency --------------------------------------------

    #[test]
    fn kernel_event_is_tagged_by_type() {
        let json = serde_json::to_string(&KernelEvent::SpaceRegistered { payload_version: 1 })
            .expect("serialize");
        assert!(json.contains("\"type\":\"space_registered\""));
    }

    #[test]
    fn kernel_event_payload_version_accessor() {
        let ev = KernelEvent::SpaceRegistered {
            payload_version: KERNEL_PAYLOAD_VERSION,
        };
        assert_eq!(ev.payload_version(), 1);
    }

    // -- Envelope validation ----------------------------------------------

    #[test]
    fn envelope_valid_space_registered_passes() {
        let env = make_envelope(
            KernelEvent::SpaceRegistered {
                payload_version: KERNEL_PAYLOAD_VERSION,
            },
            None,
            None,
        );
        assert!(env.validate().is_ok());
    }

    #[test]
    fn envelope_space_registered_with_scope_or_entity_fails() {
        let env = make_envelope(
            KernelEvent::SpaceRegistered {
                payload_version: KERNEL_PAYLOAD_VERSION,
            },
            Some(ScopeId::new()),
            None,
        );
        assert!(env.validate().is_err());

        let env = make_envelope(
            KernelEvent::SpaceRegistered {
                payload_version: KERNEL_PAYLOAD_VERSION,
            },
            None,
            Some(EntityId::new()),
        );
        assert!(env.validate().is_err());
    }

    #[test]
    fn envelope_scope_event_with_entity_fails() {
        let env = make_envelope(
            KernelEvent::ScopeCreated {
                payload_version: KERNEL_PAYLOAD_VERSION,
                parent: None,
                label: nb("root"),
            },
            Some(ScopeId::new()),
            Some(EntityId::new()),
        );
        assert!(matches!(env.validate(), Err(TwinError::Envelope(_))));
    }

    #[test]
    fn envelope_serde_roundtrip_validates() {
        let entity = EntityId::new();
        let env = make_envelope(
            KernelEvent::EntityStateFacetSet {
                payload_version: KERNEL_PAYLOAD_VERSION,
                entity,
                facet: nb("status"),
                value: serde_json::json!("verified"),
            },
            Some(ScopeId::new()),
            Some(entity),
        );
        let json = serde_json::to_string(&env).expect("serialize");
        let back: EventEnvelope = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(env, back);
    }

    #[test]
    fn envelope_serde_rejects_invalid_envelope() {
        let bad = serde_json::json!({
            "event_id": SpaceId::new(),
            "producer_id": "p",
            "idempotency_key": "k",
            "space": SpaceId::new(),
            "scope": null,
            "entity": EntityId::new(),
            "profile": "default",
            "occurred_at": fixed_time(),
            "source": "s",
            "source_revision": "r",
            "provenance": {"actor": "a", "method": "m"},
            "event": {"type": "space_registered", "payload_version": 1}
        });
        let json = serde_json::to_string(&bad).expect("serialize");
        assert!(serde_json::from_str::<EventEnvelope>(&json).is_err());
    }

    #[test]
    fn envelope_rejects_unsupported_payload_version() {
        let env = make_envelope(
            KernelEvent::SpaceRegistered { payload_version: 2 },
            None,
            None,
        );
        assert!(matches!(
            env.validate(),
            Err(TwinError::UnsupportedPayloadVersion {
                expected: 1,
                actual: 2
            })
        ));
    }

    #[test]
    fn envelope_rejects_mismatched_entity_identity() {
        let env = make_envelope(
            KernelEvent::EntityStateFacetSet {
                payload_version: KERNEL_PAYLOAD_VERSION,
                entity: EntityId::new(),
                facet: nb("status"),
                value: serde_json::json!("active"),
            },
            Some(ScopeId::new()),
            Some(EntityId::new()),
        );
        assert!(matches!(env.validate(), Err(TwinError::Envelope(_))));
    }

    #[test]
    fn envelope_cross_profile_relation_validates() {
        let subject = EntityId::new();
        let env = make_envelope(
            KernelEvent::RelationActivated {
                payload_version: KERNEL_PAYLOAD_VERSION,
                relation: RelationId::new(),
                subject,
                predicate: nb("related_to"),
                object: EntityId::new(),
                object_space: SpaceId::new(),
                object_profile: profile("profile-b"),
            },
            Some(ScopeId::new()),
            Some(subject),
        );
        assert!(env.validate().is_ok());
    }

    #[test]
    fn envelope_cross_profile_relation_serde_roundtrip() {
        let subject = EntityId::new();
        let env = make_envelope(
            KernelEvent::RelationActivated {
                payload_version: KERNEL_PAYLOAD_VERSION,
                relation: RelationId::new(),
                subject,
                predicate: nb("related_to"),
                object: EntityId::new(),
                object_space: SpaceId::new(),
                object_profile: profile("profile-b"),
            },
            Some(ScopeId::new()),
            Some(subject),
        );
        let json = serde_json::to_string(&env).expect("serialize");
        let back: EventEnvelope = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(env, back);
    }

    #[test]
    fn envelope_rejects_mismatched_relation_subject() {
        let env = make_envelope(
            KernelEvent::RelationActivated {
                payload_version: KERNEL_PAYLOAD_VERSION,
                relation: RelationId::new(),
                subject: EntityId::new(),
                predicate: nb("related_to"),
                object: EntityId::new(),
                object_space: SpaceId::new(),
                object_profile: profile("default"),
            },
            Some(ScopeId::new()),
            Some(EntityId::new()),
        );
        assert!(matches!(env.validate(), Err(TwinError::Envelope(_))));
    }
}
