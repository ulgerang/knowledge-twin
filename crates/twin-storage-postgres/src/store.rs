//! PostgreSQL event store implementing the canonical append path.

use sqlx::PgConnection;
use sqlx::postgres::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use twin_core::{EventEnvelope, EventId, KernelEvent};

use crate::digest::{advisory_key, space_advisory_key, submission_digest};
use crate::error::StorageError;

/// Maximum number of submissions accepted by one atomic batch append.
pub const MAX_BATCH_EVENT_SUBMISSIONS: usize = 256;

/// Receipt returned after accepting (or deduplicating) an event.
#[derive(Debug, Clone, PartialEq)]
pub struct EventReceipt {
    /// The stable event identity.
    pub event_id: EventId,
    /// PostgreSQL-assigned monotonic ledger sequence.
    pub ledger_sequence: i64,
    /// PostgreSQL-assigned recording time.
    pub recorded_at: OffsetDateTime,
    /// `true` when this was a duplicate submission returning the original receipt.
    pub duplicate: bool,
}

/// PostgreSQL-backed canonical event store.
pub struct PostgresStore {
    pub(crate) pool: PgPool,
}

impl PostgresStore {
    /// Create a new store backed by the given connection pool.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Atomically append an event with idempotency, provenance, lifecycle
    /// transitions, outbox, and projection updates in a single transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Protocol`] before opening a database transaction
    /// when the public submission is invalid. Returns
    /// [`StorageError::IdempotencyConflict`] when the same producer and
    /// idempotency key are reused with a different full submission. Returns
    /// [`StorageError::ScopeCycle`] when a containment move would create a
    /// cycle. Other variants cover missing records and invalid transitions.
    pub async fn append_pack_event(
        &self,
        submission: &twin_domain_sdk::PackEventSubmission,
        manifest: &twin_domain_sdk::PackManifest,
    ) -> Result<EventReceipt, StorageError> {
        twin_domain_sdk::validate_event_submission(submission, manifest)?;

        let mut tx = self.pool.begin().await?;
        let receipt = Self::append_validated_pack_event(&mut tx, submission).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    /// Atomically append an ordered, bounded batch of Pack submissions.
    ///
    /// Every submission is validated before the transaction is opened. Event
    /// application, idempotency receipts, outbox rows, and watermarks for the
    /// whole batch commit together. Any failure rolls the transaction back.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Validation`] for an empty batch or a batch over
    /// [`MAX_BATCH_EVENT_SUBMISSIONS`]. Other errors are identical to
    /// [`Self::append_pack_event`].
    pub async fn append_pack_events(
        &self,
        submissions: &[twin_domain_sdk::PackEventSubmission],
        manifest: &twin_domain_sdk::PackManifest,
    ) -> Result<Vec<EventReceipt>, StorageError> {
        if submissions.is_empty() {
            return Err(StorageError::Validation(
                "event batch must contain at least one submission".to_owned(),
            ));
        }
        if submissions.len() > MAX_BATCH_EVENT_SUBMISSIONS {
            return Err(StorageError::Validation(format!(
                "event batch exceeds the maximum of {MAX_BATCH_EVENT_SUBMISSIONS} submissions"
            )));
        }
        for submission in submissions {
            twin_domain_sdk::validate_event_submission(submission, manifest)?;
        }

        let mut tx = self.pool.begin().await?;
        let mut receipts = Vec::with_capacity(submissions.len());
        for submission in submissions {
            receipts.push(Self::append_validated_pack_event(&mut tx, submission).await?);
        }
        tx.commit().await?;
        Ok(receipts)
    }

    /// Append one already-validated submission through the caller's
    /// transaction. The caller owns commit and rollback for both single and
    /// batch operations.
    async fn append_validated_pack_event(
        conn: &mut PgConnection,
        submission: &twin_domain_sdk::PackEventSubmission,
    ) -> Result<EventReceipt, StorageError> {
        let envelope = &submission.envelope;
        let digest = submission_digest(submission)?;
        let payload_json = serde_json::to_value(&envelope.event)
            .map_err(|e| StorageError::Serialization(e.to_string()))?;
        let outbox_json = serde_json::to_value(submission)
            .map_err(|e| StorageError::Serialization(e.to_string()))?;

        // 4. Advisory lock on producer + idempotency key
        let lock_key = advisory_key(
            envelope.producer_id.as_str(),
            envelope.idempotency_key.as_str(),
        );
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(lock_key)
            .execute(&mut *conn)
            .await?;

        // 5. Check for existing receipt
        let existing: Option<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT payload_digest, event_sequence \
             FROM idempotency_receipts \
             WHERE producer_id = $1 AND idempotency_key = $2",
        )
        .bind(envelope.producer_id.as_str())
        .bind(envelope.idempotency_key.as_str())
        .fetch_optional(&mut *conn)
        .await?;

        if let Some((existing_digest, event_seq)) = existing {
            if existing_digest.as_slice() == &digest[..] {
                let (event_id, recorded_at): (Uuid, OffsetDateTime) = sqlx::query_as(
                    "SELECT event_id, recorded_at FROM events WHERE ledger_sequence = $1",
                )
                .bind(event_seq)
                .fetch_one(&mut *conn)
                .await?;
                return Ok(EventReceipt {
                    event_id: EventId::from_uuid(event_id),
                    ledger_sequence: event_seq,
                    recorded_at,
                    duplicate: true,
                });
            }
            return Err(StorageError::IdempotencyConflict {
                producer: envelope.producer_id.as_str().to_owned(),
                key: envelope.idempotency_key.as_str().to_owned(),
            });
        }

        // 6. Upsert source
        let source_id: i64 = sqlx::query_scalar(
            "INSERT INTO sources (identity) VALUES ($1) \
             ON CONFLICT (identity) DO UPDATE SET identity = EXCLUDED.identity \
             RETURNING id",
        )
        .bind(envelope.source.as_str())
        .fetch_one(&mut *conn)
        .await?;

        // 7. Upsert source revision
        let source_revision_id: i64 = sqlx::query_scalar(
            "INSERT INTO source_revisions (source_id, revision) VALUES ($1, $2) \
             ON CONFLICT (source_id, revision) \
             DO UPDATE SET revision = EXCLUDED.revision \
             RETURNING id",
        )
        .bind(source_id)
        .bind(envelope.source_revision.as_str())
        .fetch_one(&mut *conn)
        .await?;

        // 8. Insert provenance
        let provenance_id: i64 = sqlx::query_scalar(
            "INSERT INTO provenance (actor, method, confidence) \
             VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(envelope.provenance.actor())
        .bind(envelope.provenance.method())
        .bind(envelope.provenance.confidence())
        .fetch_one(&mut *conn)
        .await?;

        // 10. Insert immutable event
        let (ledger_seq, recorded_at): (i64, OffsetDateTime) = sqlx::query_as(
            "INSERT INTO events ( \
               event_id, space_id, scope_id, entity_id, profile_namespace, \
               producer_id, idempotency_key, payload_digest, \
               event_type, payload_version, payload, occurred_at, \
               source_id, source_revision_id, provenance_id, \
               protocol_version, pack_id, pack_version \
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18) \
             RETURNING ledger_sequence, recorded_at",
        )
        .bind(envelope.event_id.as_uuid())
        .bind(envelope.space.as_uuid())
        .bind(envelope.scope.map(|s| s.as_uuid()))
        .bind(envelope.entity.map(|e| e.as_uuid()))
        .bind(envelope.profile.as_str())
        .bind(envelope.producer_id.as_str())
        .bind(envelope.idempotency_key.as_str())
        .bind(&digest[..])
        .bind(envelope.event.event_type())
        .bind(i32::from(envelope.event.payload_version()))
        .bind(&payload_json)
        .bind(envelope.occurred_at)
        .bind(source_id)
        .bind(source_revision_id)
        .bind(provenance_id)
        .bind(submission.protocol_version as i16)
        .bind(submission.pack_ref.pack_id.as_str())
        .bind(submission.pack_ref.pack_version.to_string())
        .fetch_one(&mut *conn)
        .await?;

        // 11. Insert idempotency receipt
        sqlx::query(
            "INSERT INTO idempotency_receipts \
             (producer_id, idempotency_key, payload_digest, event_sequence) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(envelope.producer_id.as_str())
        .bind(envelope.idempotency_key.as_str())
        .bind(&digest[..])
        .bind(ledger_seq)
        .execute(&mut *conn)
        .await?;

        // 12. Apply the generic KernelEvent synchronously
        Self::apply_event(conn, envelope, ledger_seq).await?;

        // 13. Insert outbox record
        sqlx::query("INSERT INTO outbox (event_sequence, payload) VALUES ($1, $2)")
            .bind(ledger_seq)
            .bind(&outbox_json)
            .execute(&mut *conn)
            .await?;

        // 14. Upsert canonical source watermark
        sqlx::query(
            "INSERT INTO source_watermarks \
             (space_id, profile_namespace, source_id, source_revision_id, last_event_seq) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (space_id, profile_namespace, source_id) \
             DO UPDATE SET source_revision_id = EXCLUDED.source_revision_id, \
                last_event_seq = EXCLUDED.last_event_seq, \
                recorded_at = clock_timestamp()",
        )
        .bind(envelope.space.as_uuid())
        .bind(envelope.profile.as_str())
        .bind(source_id)
        .bind(source_revision_id)
        .bind(ledger_seq)
        .execute(&mut *conn)
        .await?;

        // 15. Update projection watermarks
        touch_projection_watermarks(
            conn,
            envelope.space.as_uuid(),
            envelope.profile.as_str(),
            ledger_seq,
        )
        .await?;

        Ok(EventReceipt {
            event_id: envelope.event_id,
            ledger_sequence: ledger_seq,
            recorded_at,
            duplicate: false,
        })
    }

    // -----------------------------------------------------------------------
    // Synchronous event application
    // -----------------------------------------------------------------------

    /// Apply a kernel event's lifecycle history and projection changes within
    /// the caller's transaction.
    async fn apply_event(
        conn: &mut PgConnection,
        envelope: &EventEnvelope,
        ledger_seq: i64,
    ) -> Result<(), StorageError> {
        let space = envelope.space.as_uuid();
        let profile = envelope.profile.as_str();

        if !matches!(&envelope.event, KernelEvent::SpaceRegistered { .. }) {
            let registered: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM current_space_profiles \
                 WHERE space_id = $1 AND profile_namespace = $2)",
            )
            .bind(space)
            .bind(profile)
            .fetch_one(&mut *conn)
            .await?;
            if !registered {
                return Err(StorageError::NotFound(format!(
                    "space {space} profile {profile} is not registered"
                )));
            }
        }

        match &envelope.event {
            KernelEvent::SpaceRegistered { .. } => {
                sqlx::query(
                    "INSERT INTO current_space_profiles (space_id, profile_namespace) \
                     VALUES ($1, $2) \
                     ON CONFLICT (space_id, profile_namespace) DO NOTHING",
                )
                .bind(space)
                .bind(profile)
                .execute(&mut *conn)
                .await?;
            }

            KernelEvent::ScopeCreated { parent, label, .. } => {
                let parent = *parent;
                let scope = envelope.scope.ok_or_else(|| {
                    StorageError::Validation("scope creation requires envelope scope".into())
                })?;

                sqlx::query("SELECT pg_advisory_xact_lock($1)")
                    .bind(space_advisory_key(space.as_bytes()))
                    .execute(&mut *conn)
                    .await?;

                if let Some(pid) = parent {
                    let ok: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM current_scopes \
                         WHERE scope_id = $1 AND space_id = $2 AND profile_namespace = $3",
                    )
                    .bind(pid.as_uuid())
                    .bind(space)
                    .bind(profile)
                    .fetch_one(&mut *conn)
                    .await?;
                    if ok == 0 {
                        return Err(StorageError::NotFound(format!(
                            "parent scope {pid} not in this space and profile"
                        )));
                    }
                }

                sqlx::query(
                    "INSERT INTO containment_history \
                     (space_id, profile_namespace, scope_id, parent_scope_id, \
                      valid_from_seq, opened_event) \
                     VALUES ($1, $2, $3, $4, $5, $5)",
                )
                .bind(space)
                .bind(profile)
                .bind(scope.as_uuid())
                .bind(parent.map(|p| p.as_uuid()))
                .bind(ledger_seq)
                .execute(&mut *conn)
                .await?;

                sqlx::query(
                    "INSERT INTO current_scopes \
                     (scope_id, space_id, profile_namespace, parent_scope_id, label) \
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(scope.as_uuid())
                .bind(space)
                .bind(profile)
                .bind(parent.map(|p| p.as_uuid()))
                .bind(label.as_str())
                .execute(&mut *conn)
                .await?;

                upsert_search_doc_scope(conn, space, profile, scope.as_uuid(), label.as_str())
                    .await?;
            }

            KernelEvent::ScopeMoved {
                scope,
                new_parent,
                old_parent,
                ..
            } => {
                let scope = *scope;
                let new_parent = *new_parent;
                let old_parent = *old_parent;

                sqlx::query("SELECT pg_advisory_xact_lock($1)")
                    .bind(space_advisory_key(space.as_bytes()))
                    .execute(&mut *conn)
                    .await?;

                let current: Option<Option<Uuid>> = sqlx::query_scalar(
                    "SELECT parent_scope_id FROM current_scopes \
                     WHERE scope_id = $1 AND space_id = $2 AND profile_namespace = $3",
                )
                .bind(scope.as_uuid())
                .bind(space)
                .bind(profile)
                .fetch_optional(&mut *conn)
                .await?;

                let current_parent = current.ok_or_else(|| {
                    StorageError::NotFound(format!("scope {scope} not in current_scopes"))
                })?;

                let expected = old_parent.map(|p| p.as_uuid());
                if current_parent != expected {
                    return Err(StorageError::InvalidLifecycleTransition(format!(
                        "old_parent mismatch for scope {scope}: expected {expected:?}, found {current_parent:?}"
                    )));
                }

                if new_parent == Some(scope) {
                    return Err(StorageError::ScopeCycle {
                        scope: scope.to_string(),
                        descendant: scope.to_string(),
                    });
                }

                if let Some(np) = new_parent {
                    let cycle: i64 = sqlx::query_scalar(
                        "WITH RECURSIVE descendants AS ( \
                           SELECT scope_id FROM current_scopes \
                           WHERE scope_id = $1 AND space_id = $3 AND profile_namespace = $4 \
                           UNION ALL \
                           SELECT cs.scope_id FROM current_scopes cs \
                           JOIN descendants d ON cs.parent_scope_id = d.scope_id \
                           WHERE cs.space_id = $3 AND cs.profile_namespace = $4 \
                         ) \
                         SELECT COUNT(*) FROM descendants WHERE scope_id = $2",
                    )
                    .bind(scope.as_uuid())
                    .bind(np.as_uuid())
                    .bind(space)
                    .bind(profile)
                    .fetch_one(&mut *conn)
                    .await?;
                    if cycle > 0 {
                        return Err(StorageError::ScopeCycle {
                            scope: scope.to_string(),
                            descendant: np.to_string(),
                        });
                    }

                    let ok: i64 = sqlx::query_scalar(
                        "SELECT COUNT(*) FROM current_scopes \
                         WHERE scope_id = $1 AND space_id = $2 AND profile_namespace = $3",
                    )
                    .bind(np.as_uuid())
                    .bind(space)
                    .bind(profile)
                    .fetch_one(&mut *conn)
                    .await?;
                    if ok == 0 {
                        return Err(StorageError::NotFound(format!(
                            "new parent scope {np} not in same space and profile"
                        )));
                    }
                }

                let closed = sqlx::query(
                    "UPDATE containment_history \
                     SET valid_to_seq = $1, closed_event = $1 \
                     WHERE scope_id = $2 AND space_id = $3 \
                       AND profile_namespace = $4 AND valid_to_seq IS NULL",
                )
                .bind(ledger_seq)
                .bind(scope.as_uuid())
                .bind(space)
                .bind(profile)
                .execute(&mut *conn)
                .await?;
                if closed.rows_affected() != 1 {
                    return Err(StorageError::InvalidLifecycleTransition(format!(
                        "scope {scope} has no single open containment interval"
                    )));
                }

                sqlx::query(
                    "INSERT INTO containment_history \
                     (space_id, profile_namespace, scope_id, parent_scope_id, \
                      valid_from_seq, opened_event) \
                     VALUES ($1, $2, $3, $4, $5, $5)",
                )
                .bind(space)
                .bind(profile)
                .bind(scope.as_uuid())
                .bind(new_parent.map(|p| p.as_uuid()))
                .bind(ledger_seq)
                .execute(&mut *conn)
                .await?;

                let updated = sqlx::query(
                    "UPDATE current_scopes SET parent_scope_id = $1 \
                     WHERE scope_id = $2 AND space_id = $3 AND profile_namespace = $4",
                )
                .bind(new_parent.map(|p| p.as_uuid()))
                .bind(scope.as_uuid())
                .bind(space)
                .bind(profile)
                .execute(&mut *conn)
                .await?;
                if updated.rows_affected() != 1 {
                    return Err(StorageError::NotFound(format!(
                        "scope {scope} disappeared during move"
                    )));
                }
            }

            KernelEvent::EntityRegistered { scope, label, .. } => {
                let scope = *scope;
                let entity = envelope.entity.ok_or_else(|| {
                    StorageError::Validation("entity registration requires envelope entity".into())
                })?;

                let scope_exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM current_scopes \
                     WHERE scope_id = $1 AND space_id = $2 AND profile_namespace = $3)",
                )
                .bind(scope.as_uuid())
                .bind(space)
                .bind(profile)
                .fetch_one(&mut *conn)
                .await?;
                if !scope_exists {
                    return Err(StorageError::NotFound(format!(
                        "scope {scope} is not in space {space} profile {profile}"
                    )));
                }

                sqlx::query(
                    "INSERT INTO current_entities \
                     (entity_id, space_id, profile_namespace, scope_id, label) \
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(entity.as_uuid())
                .bind(space)
                .bind(profile)
                .bind(scope.as_uuid())
                .bind(label.as_str())
                .execute(&mut *conn)
                .await?;

                upsert_search_doc_entity(conn, space, profile, entity.as_uuid(), label.as_str())
                    .await?;
            }

            KernelEvent::EntityStateFacetSet {
                entity,
                facet,
                value,
                ..
            } => {
                let entity = *entity;
                ensure_entity(
                    conn,
                    entity.as_uuid(),
                    space,
                    profile,
                    "state-facet subject",
                )
                .await?;

                sqlx::query(
                    "INSERT INTO current_state_facets \
                     (entity_id, space_id, profile_namespace, facet, value, set_seq) \
                     VALUES ($1, $2, $3, $4, $5, $6) \
                     ON CONFLICT (entity_id, facet) DO UPDATE SET \
                       value = EXCLUDED.value, set_seq = EXCLUDED.set_seq",
                )
                .bind(entity.as_uuid())
                .bind(space)
                .bind(profile)
                .bind(facet.as_str())
                .bind(value)
                .bind(ledger_seq)
                .execute(&mut *conn)
                .await?;

                upsert_search_doc_facet(
                    conn,
                    space,
                    profile,
                    entity.as_uuid(),
                    facet.as_str(),
                    value,
                )
                .await?;
            }

            KernelEvent::AssertionProposed {
                assertion,
                subject,
                predicate,
                object,
                ..
            } => {
                let assertion = *assertion;
                let subject = *subject;
                ensure_entity(conn, subject.as_uuid(), space, profile, "assertion subject").await?;

                sqlx::query(
                    "INSERT INTO assertion_lifecycle_history \
                     (space_id, profile_namespace, assertion_id, subject_id, predicate, \
                      object_value, lifecycle, valid_from_seq, opened_event) \
                     VALUES ($1, $2, $3, $4, $5, $6, 'candidate', $7, $7)",
                )
                .bind(space)
                .bind(profile)
                .bind(assertion.as_uuid())
                .bind(subject.as_uuid())
                .bind(predicate.as_str())
                .bind(object)
                .bind(ledger_seq)
                .execute(&mut *conn)
                .await?;

                sqlx::query(
                    "INSERT INTO active_assertions \
                     (assertion_id, space_id, profile_namespace, subject_id, predicate, \
                      object_value, lifecycle) \
                     VALUES ($1, $2, $3, $4, $5, $6, 'candidate') \
                     ON CONFLICT (assertion_id) DO UPDATE SET \
                       lifecycle = EXCLUDED.lifecycle, \
                       predicate = EXCLUDED.predicate, \
                       object_value = EXCLUDED.object_value",
                )
                .bind(assertion.as_uuid())
                .bind(space)
                .bind(profile)
                .bind(subject.as_uuid())
                .bind(predicate.as_str())
                .bind(object)
                .execute(&mut *conn)
                .await?;

                upsert_search_doc_assertion(
                    conn,
                    space,
                    profile,
                    subject.as_uuid(),
                    assertion.as_uuid(),
                    predicate.as_str(),
                    object,
                )
                .await?;
            }

            KernelEvent::AssertionPromoted { assertion, .. } => {
                promote_assertion(conn, space, profile, assertion.as_uuid(), ledger_seq).await?;
            }

            KernelEvent::AssertionRetired { assertion, .. } => {
                terminate_assertion(
                    conn,
                    space,
                    profile,
                    assertion.as_uuid(),
                    ledger_seq,
                    "retired",
                )
                .await?;
            }

            KernelEvent::AssertionRetracted { assertion, .. } => {
                terminate_assertion(
                    conn,
                    space,
                    profile,
                    assertion.as_uuid(),
                    ledger_seq,
                    "retracted",
                )
                .await?;
            }

            KernelEvent::RelationActivated {
                relation,
                subject,
                predicate,
                object,
                object_space,
                object_profile,
                ..
            } => {
                let relation = *relation;
                let subject = *subject;
                let object = *object;
                let object_space = *object_space;
                ensure_entity(conn, subject.as_uuid(), space, profile, "relation subject").await?;
                ensure_entity(
                    conn,
                    object.as_uuid(),
                    object_space.as_uuid(),
                    object_profile.as_str(),
                    "relation object",
                )
                .await?;

                sqlx::query(
                    "INSERT INTO relation_lifecycle_history \
                     (space_id, profile_namespace, relation_id, subject_id, predicate, \
                      object_id, object_space_id, object_profile_namespace, \
                      valid_from_seq, opened_event) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
                )
                .bind(space)
                .bind(profile)
                .bind(relation.as_uuid())
                .bind(subject.as_uuid())
                .bind(predicate.as_str())
                .bind(object.as_uuid())
                .bind(object_space.as_uuid())
                .bind(object_profile.as_str())
                .bind(ledger_seq)
                .execute(&mut *conn)
                .await?;

                sqlx::query(
                    "INSERT INTO active_relations \
                     (relation_id, space_id, profile_namespace, subject_id, predicate, \
                      object_id, object_space_id, object_profile_namespace) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
                     ON CONFLICT (relation_id) DO UPDATE SET \
                       predicate = EXCLUDED.predicate, \
                       object_id = EXCLUDED.object_id, \
                       object_space_id = EXCLUDED.object_space_id, \
                       object_profile_namespace = EXCLUDED.object_profile_namespace",
                )
                .bind(relation.as_uuid())
                .bind(space)
                .bind(profile)
                .bind(subject.as_uuid())
                .bind(predicate.as_str())
                .bind(object.as_uuid())
                .bind(object_space.as_uuid())
                .bind(object_profile.as_str())
                .execute(&mut *conn)
                .await?;
            }

            KernelEvent::RelationRetired { relation, .. } => {
                let relation = *relation;

                let closed = sqlx::query(
                    "UPDATE relation_lifecycle_history \
                     SET valid_to_seq = $1, closed_event = $1 \
                     WHERE relation_id = $2 AND space_id = $3 \
                       AND profile_namespace = $4 AND valid_to_seq IS NULL",
                )
                .bind(ledger_seq)
                .bind(relation.as_uuid())
                .bind(space)
                .bind(profile)
                .execute(&mut *conn)
                .await?;
                if closed.rows_affected() != 1 {
                    return Err(StorageError::NotFound(format!(
                        "active relation {relation} is not in space {space} profile {profile}"
                    )));
                }

                sqlx::query(
                    "DELETE FROM active_relations \
                     WHERE relation_id = $1 AND space_id = $2 AND profile_namespace = $3",
                )
                .bind(relation.as_uuid())
                .bind(space)
                .bind(profile)
                .execute(&mut *conn)
                .await?;
            }
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Private helpers
// ---------------------------------------------------------------------------

/// Require an entity to exist inside the expected space and profile boundary.
async fn ensure_entity(
    conn: &mut PgConnection,
    entity: Uuid,
    space: Uuid,
    profile: &str,
    role: &str,
) -> Result<(), StorageError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM current_entities \
         WHERE entity_id = $1 AND space_id = $2 AND profile_namespace = $3)",
    )
    .bind(entity)
    .bind(space)
    .bind(profile)
    .fetch_one(&mut *conn)
    .await?;
    if !exists {
        return Err(StorageError::NotFound(format!(
            "{role} entity {entity} is not in space {space} profile {profile}"
        )));
    }
    Ok(())
}

/// Promote a candidate assertion to canonical within the transaction.
async fn promote_assertion(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    assertion: Uuid,
    ledger_seq: i64,
) -> Result<(), StorageError> {
    let current_lc: Option<String> = sqlx::query_scalar(
        "SELECT lifecycle FROM active_assertions \
             WHERE assertion_id = $1 AND space_id = $2 AND profile_namespace = $3",
    )
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .fetch_optional(&mut *conn)
    .await?;

    match current_lc.as_deref() {
        Some("candidate") => {}
        Some(other) => {
            return Err(StorageError::InvalidLifecycleTransition(format!(
                "cannot promote assertion in '{other}' state; must be 'candidate'"
            )));
        }
        None => {
            return Err(StorageError::NotFound(format!(
                "assertion {assertion} not in active_assertions"
            )));
        }
    }

    let (subject_id, predicate, object_value): (Uuid, String, serde_json::Value) = sqlx::query_as(
        "SELECT subject_id, predicate, object_value \
         FROM assertion_lifecycle_history \
         WHERE assertion_id = $1 AND space_id = $2 AND profile_namespace = $3 \
           AND valid_to_seq IS NULL",
    )
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .fetch_one(&mut *conn)
    .await
    .map_err(not_found(format!(
        "no open interval for assertion {assertion}"
    )))?;

    close_open_assertion_interval(conn, space, profile, assertion, ledger_seq).await?;

    sqlx::query(
        "INSERT INTO assertion_lifecycle_history \
         (space_id, profile_namespace, assertion_id, subject_id, predicate, \
          object_value, lifecycle, valid_from_seq, opened_event) \
         VALUES ($1, $2, $3, $4, $5, $6, 'canonical', $7, $7)",
    )
    .bind(space)
    .bind(profile)
    .bind(assertion)
    .bind(subject_id)
    .bind(&predicate)
    .bind(&object_value)
    .bind(ledger_seq)
    .execute(&mut *conn)
    .await?;

    sqlx::query(
        "UPDATE active_assertions SET lifecycle = 'canonical' \
         WHERE assertion_id = $1 AND space_id = $2 AND profile_namespace = $3",
    )
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .execute(&mut *conn)
    .await?;

    Ok(())
}

/// Close the current assertion interval and open a terminal one, then remove
/// the assertion from the active projection.
async fn terminate_assertion(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    assertion: Uuid,
    ledger_seq: i64,
    terminal: &str,
) -> Result<(), StorageError> {
    let current_lc: Option<String> = sqlx::query_scalar(
        "SELECT lifecycle FROM active_assertions \
         WHERE assertion_id = $1 AND space_id = $2 AND profile_namespace = $3",
    )
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .fetch_optional(&mut *conn)
    .await?;
    match current_lc.as_deref() {
        Some("candidate" | "canonical") => {}
        Some(other) => {
            return Err(StorageError::InvalidLifecycleTransition(format!(
                "cannot terminate assertion in '{other}' state"
            )));
        }
        None => {
            return Err(StorageError::NotFound(format!(
                "assertion {assertion} is not active in space {space} profile {profile}"
            )));
        }
    }

    let (subject_id, predicate, object_value): (Uuid, String, serde_json::Value) = sqlx::query_as(
        "SELECT subject_id, predicate, object_value \
         FROM assertion_lifecycle_history \
         WHERE assertion_id = $1 AND space_id = $2 AND profile_namespace = $3 \
           AND valid_to_seq IS NULL",
    )
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .fetch_one(&mut *conn)
    .await
    .map_err(not_found(format!(
        "no open interval for assertion {assertion}"
    )))?;

    close_open_assertion_interval(conn, space, profile, assertion, ledger_seq).await?;

    sqlx::query(
        "INSERT INTO assertion_lifecycle_history \
         (space_id, profile_namespace, assertion_id, subject_id, predicate, \
          object_value, lifecycle, valid_from_seq, opened_event) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)",
    )
    .bind(space)
    .bind(profile)
    .bind(assertion)
    .bind(subject_id)
    .bind(&predicate)
    .bind(&object_value)
    .bind(terminal)
    .bind(ledger_seq)
    .execute(&mut *conn)
    .await?;

    sqlx::query(
        "DELETE FROM active_assertions \
         WHERE assertion_id = $1 AND space_id = $2 AND profile_namespace = $3",
    )
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .execute(&mut *conn)
    .await?;

    sqlx::query(
        "DELETE FROM search_documents \
         WHERE space_id = $1 AND profile_namespace = $2 \
           AND doc_type = 'assertion' AND doc_key = $3",
    )
    .bind(space)
    .bind(profile)
    .bind(assertion.to_string())
    .execute(&mut *conn)
    .await?;

    Ok(())
}

/// Close the currently open assertion interval.
async fn close_open_assertion_interval(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    assertion: Uuid,
    ledger_seq: i64,
) -> Result<(), StorageError> {
    let closed = sqlx::query(
        "UPDATE assertion_lifecycle_history \
         SET valid_to_seq = $1, closed_event = $1 \
         WHERE assertion_id = $2 AND space_id = $3 AND profile_namespace = $4 \
           AND valid_to_seq IS NULL",
    )
    .bind(ledger_seq)
    .bind(assertion)
    .bind(space)
    .bind(profile)
    .execute(&mut *conn)
    .await?;
    if closed.rows_affected() != 1 {
        return Err(StorageError::InvalidLifecycleTransition(format!(
            "assertion {assertion} has no single open lifecycle interval"
        )));
    }
    Ok(())
}

/// Upsert a scope search document.  Body is plain label text.
async fn upsert_search_doc_scope(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    scope: Uuid,
    label: &str,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO search_documents \
         (space_id, profile_namespace, entity_id, scope_id, doc_type, doc_key, body) \
         VALUES ($1, $2, NULL, $3, 'scope', $3::text, $4) \
         ON CONFLICT (space_id, profile_namespace, doc_type, doc_key) \
         DO UPDATE SET scope_id = EXCLUDED.scope_id, body = EXCLUDED.body",
    )
    .bind(space)
    .bind(profile)
    .bind(scope)
    .bind(label)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Upsert an entity search document.  Body is plain label text.
async fn upsert_search_doc_entity(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    entity: Uuid,
    label: &str,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO search_documents \
         (space_id, profile_namespace, entity_id, scope_id, doc_type, doc_key, body) \
         VALUES ($1, $2, $3, NULL, 'entity', $3::text, $4) \
         ON CONFLICT (space_id, profile_namespace, doc_type, doc_key) \
         DO UPDATE SET entity_id = EXCLUDED.entity_id, body = EXCLUDED.body",
    )
    .bind(space)
    .bind(profile)
    .bind(entity)
    .bind(label)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Upsert a state-facet search document.  The body is built in SQL so the
/// JSONB-to-text formatting matches exactly what the rebuild path produces.
async fn upsert_search_doc_facet(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    entity: Uuid,
    facet: &str,
    value: &serde_json::Value,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO search_documents \
         (space_id, profile_namespace, entity_id, scope_id, doc_type, doc_key, body) \
         VALUES ($1, $2, $3, NULL, 'state_facet', \
                 'facet:' || $3::text || ':' || $4, \
                 $4 || ' ' || $5::text) \
         ON CONFLICT (space_id, profile_namespace, doc_type, doc_key) \
         DO UPDATE SET entity_id = EXCLUDED.entity_id, body = EXCLUDED.body",
    )
    .bind(space)
    .bind(profile)
    .bind(entity)
    .bind(facet)
    .bind(value)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Upsert an assertion search document.  The body is built in SQL so the
/// JSONB-to-text formatting matches exactly what the rebuild path produces.
async fn upsert_search_doc_assertion(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    subject: Uuid,
    assertion: Uuid,
    predicate: &str,
    object: &serde_json::Value,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO search_documents \
         (space_id, profile_namespace, entity_id, scope_id, doc_type, doc_key, body) \
         VALUES ($1, $2, $3, NULL, 'assertion', \
                 $4::text, \
                 $5 || ' ' || $6::text) \
         ON CONFLICT (space_id, profile_namespace, doc_type, doc_key) \
         DO UPDATE SET entity_id = EXCLUDED.entity_id, body = EXCLUDED.body",
    )
    .bind(space)
    .bind(profile)
    .bind(subject)
    .bind(assertion)
    .bind(predicate)
    .bind(object)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Update all seven rebuildable-projection watermarks for a space and profile.
async fn touch_projection_watermarks(
    conn: &mut PgConnection,
    space: Uuid,
    profile: &str,
    ledger_seq: i64,
) -> Result<(), StorageError> {
    for proj in [
        "current_space_profiles",
        "current_scopes",
        "current_entities",
        "current_state_facets",
        "active_assertions",
        "active_relations",
        "search_documents",
    ] {
        sqlx::query(
            "INSERT INTO projection_watermarks \
             (projection_name, space_id, profile_namespace, \
              canonical_ledger_seq, projected_ledger_seq) \
             VALUES ($1, $2, $3, $4, $4) \
             ON CONFLICT (projection_name, space_id, profile_namespace) \
             DO UPDATE SET canonical_ledger_seq = EXCLUDED.canonical_ledger_seq, \
               projected_ledger_seq = EXCLUDED.projected_ledger_seq, \
               updated_at = clock_timestamp()",
        )
        .bind(proj)
        .bind(space)
        .bind(profile)
        .bind(ledger_seq)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Build an error-mapping closure that converts [`sqlx::Error::RowNotFound`]
/// into [`StorageError::NotFound`].
fn not_found(msg: String) -> impl FnOnce(sqlx::Error) -> StorageError {
    move |e| match e {
        sqlx::Error::RowNotFound => StorageError::NotFound(msg),
        other => StorageError::Query(other),
    }
}
