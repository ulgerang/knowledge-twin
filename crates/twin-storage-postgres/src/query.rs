//! Rebuildable projection rebuild, as-of queries, and recursive descendants.

use serde_json::Value;
use twin_core::{EntityId, ProfileNamespace, ScopeId, SpaceId};
use uuid::Uuid;

use crate::digest::advisory_key;
use crate::error::StorageError;
use crate::store::PostgresStore;

// ---------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------

/// Report returned after a deterministic projection rebuild.
#[derive(Debug, Clone, PartialEq)]
pub struct RebuildReport {
    /// Total events in the canonical ledger (unchanged by rebuild).
    pub canonical_events: i64,
    /// Rows in `current_scopes` after rebuild.
    pub scopes_rebuilt: i64,
    /// Rows in `current_entities` after rebuild.
    pub entities_rebuilt: i64,
    /// Rows in `current_state_facets` after rebuild.
    pub state_facets_rebuilt: i64,
    /// Rows in `active_assertions` after rebuild.
    pub assertions_rebuilt: i64,
    /// Rows in `active_relations` after rebuild.
    pub relations_rebuilt: i64,
    /// Rows in `search_documents` after rebuild.
    pub search_docs_rebuilt: i64,
}

/// An as-of state-facet value with full provenance and watermark metadata.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct StateFacetAsOf {
    pub entity_id: Uuid,
    pub facet: String,
    pub value: Value,
    /// The ledger sequence at which this value was set.
    pub ledger_sequence: i64,
    pub source_identity: String,
    pub source_revision: String,
    pub provenance_actor: String,
    pub provenance_method: String,
    pub provenance_confidence: Option<f64>,
    /// Event-derived canonical boundary: MAX(events.ledger_sequence) for this space+profile.
    pub canonical_ledger_seq: i64,
    /// Projected boundary from the current_state_facets watermark (missing ⇒ 0).
    pub projected_ledger_seq: i64,
    /// `true` when `projected < canonical`.
    pub stale: bool,
}

/// A scope in the recursive descendant tree.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct ScopeDescendant {
    pub scope_id: Uuid,
    /// 1-based depth from the root scope.
    pub depth: i32,
    /// Path of scope UUIDs from the root (inclusive) down to this scope.
    pub path: Vec<Uuid>,
    pub label: String,
}

/// Per-source freshness boundary within a space and profile.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct SourceBoundary {
    pub source_identity: String,
    pub source_revision: String,
    pub last_event_seq: i64,
    /// `true` when this source has events beyond the projected boundary.
    pub ahead_of_projection: bool,
}

/// Freshness report for a projection within a space and profile.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionFreshness {
    pub projection_name: String,
    pub space_id: Uuid,
    pub profile_namespace: String,
    pub canonical_ledger_seq: i64,
    pub projected_ledger_seq: i64,
    /// `true` when `projected < canonical`.
    pub stale: bool,
    pub source_boundaries: Vec<SourceBoundary>,
}

/// An active relation with provenance, validity, and freshness metadata.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct ActiveRelationResult {
    pub relation_id: Uuid,
    pub subject_id: Uuid,
    pub predicate: String,
    pub object_id: Uuid,
    pub object_space_id: Uuid,
    pub object_profile_namespace: String,
    pub valid_from_seq: i64,
    pub source_identity: String,
    pub source_revision: String,
    pub provenance_actor: String,
    pub provenance_method: String,
    pub provenance_confidence: Option<f64>,
    pub canonical_ledger_seq: i64,
    pub projected_ledger_seq: i64,
    pub stale: bool,
}

// ---------------------------------------------------------------------------
// PostgresStore methods
// -----------------------------------------------------------------------

impl PostgresStore {
    /// Atomically rebuild every rebuildable Phase 1 projection from intact
    /// canonical history.
    ///
    /// The rebuild runs in a single transaction: it acquires a global advisory
    /// lock, `TRUNCATE`s all rebuildable tables, reconstructs them from the
    /// canonical event ledger and lifecycle history tables, then commits. If
    /// any step fails the transaction rolls back and prior projections are
    /// restored.
    ///
    /// Canonical tables (events, receipts, sources, provenance, lifecycle
    /// histories, outbox) are never modified.
    pub async fn rebuild_projections(&self) -> Result<RebuildReport, StorageError> {
        let mut tx = self.pool.begin().await?;

        let lock_key = advisory_key("__twin_rebuild__", "global");
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(lock_key)
            .execute(&mut *tx)
            .await?;

        sqlx::query(
            "TRUNCATE current_space_profiles, current_scopes, current_entities, \
             current_state_facets, active_assertions, active_relations, \
             search_documents, projection_watermarks",
        )
        .execute(&mut *tx)
        .await?;

        // 1. current_space_profiles
        sqlx::query(
            "INSERT INTO current_space_profiles (space_id, profile_namespace) \
             SELECT DISTINCT space_id, profile_namespace \
             FROM events WHERE event_type = 'space_registered'",
        )
        .execute(&mut *tx)
        .await?;

        // 2. current_scopes — open containment intervals + label filtered by space/profile
        sqlx::query(
            "INSERT INTO current_scopes \
               (scope_id, space_id, profile_namespace, parent_scope_id, label) \
             SELECT ch.scope_id, ch.space_id, ch.profile_namespace, \
                    ch.parent_scope_id, lbl.label \
             FROM containment_history ch \
             JOIN LATERAL ( \
                 SELECT payload->>'label' AS label \
                 FROM events \
                 WHERE event_type = 'scope_created' \
                   AND scope_id = ch.scope_id \
                   AND space_id = ch.space_id \
                   AND profile_namespace = ch.profile_namespace \
                 ORDER BY ledger_sequence LIMIT 1 \
             ) lbl ON true \
             WHERE ch.valid_to_seq IS NULL",
        )
        .execute(&mut *tx)
        .await?;

        // 3. current_entities — latest registration per entity within its space/profile
        sqlx::query(
            "INSERT INTO current_entities \
               (entity_id, space_id, profile_namespace, scope_id, label) \
             SELECT DISTINCT ON (entity_id, space_id, profile_namespace) \
                    entity_id, space_id, profile_namespace, scope_id, \
                    payload->>'label' \
             FROM events \
             WHERE event_type = 'entity_registered' \
             ORDER BY entity_id, space_id, profile_namespace, ledger_sequence DESC",
        )
        .execute(&mut *tx)
        .await?;

        // 4. current_state_facets — latest value per entity+facet within its space/profile
        sqlx::query(
            "INSERT INTO current_state_facets \
               (entity_id, space_id, profile_namespace, facet, value, set_seq) \
             SELECT DISTINCT ON (entity_id, space_id, profile_namespace, payload->>'facet') \
                    entity_id, space_id, profile_namespace, \
                    payload->>'facet', payload->'value', ledger_sequence \
             FROM events \
             WHERE event_type = 'entity_state_facet_set' \
             ORDER BY entity_id, space_id, profile_namespace, payload->>'facet', \
                      ledger_sequence DESC",
        )
        .execute(&mut *tx)
        .await?;

        // 5. active_assertions — open candidate/canonical intervals
        sqlx::query(
            "INSERT INTO active_assertions \
               (assertion_id, space_id, profile_namespace, subject_id, \
                predicate, object_value, lifecycle) \
             SELECT assertion_id, space_id, profile_namespace, subject_id, \
                    predicate, object_value, lifecycle \
             FROM assertion_lifecycle_history \
             WHERE valid_to_seq IS NULL \
               AND lifecycle IN ('candidate', 'canonical')",
        )
        .execute(&mut *tx)
        .await?;

        // 6. active_relations — open relation intervals
        sqlx::query(
            "INSERT INTO active_relations \
               (relation_id, space_id, profile_namespace, subject_id, predicate, \
                object_id, object_space_id, object_profile_namespace) \
             SELECT relation_id, space_id, profile_namespace, subject_id, predicate, \
                    object_id, object_space_id, object_profile_namespace \
             FROM relation_lifecycle_history \
             WHERE valid_to_seq IS NULL",
        )
        .execute(&mut *tx)
        .await?;

        // 7. search_documents — deterministic reconstruction matching append path
        sqlx::query(
            "INSERT INTO search_documents \
               (space_id, profile_namespace, entity_id, scope_id, doc_type, doc_key, body) \
             SELECT space_id, profile_namespace, entity_id, NULL, 'entity', \
                    entity_id::text, label FROM current_entities \
             UNION ALL \
             SELECT space_id, profile_namespace, NULL, scope_id, 'scope', \
                    scope_id::text, label FROM current_scopes \
             UNION ALL \
             SELECT space_id, profile_namespace, entity_id, NULL, 'state_facet', \
                    'facet:' || entity_id::text || ':' || facet, \
                    facet || ' ' || value::text \
             FROM current_state_facets \
             UNION ALL \
             SELECT space_id, profile_namespace, subject_id, NULL, 'assertion', \
                    assertion_id::text, predicate || ' ' || object_value::text \
             FROM active_assertions",
        )
        .execute(&mut *tx)
        .await?;

        // 8. projection_watermarks — 7 keys, per-space/profile MAX
        sqlx::query(
            "INSERT INTO projection_watermarks \
               (projection_name, space_id, profile_namespace, \
                canonical_ledger_seq, projected_ledger_seq) \
             SELECT proj.proj_name, sp.space_id, sp.profile_namespace, \
                    mx.max_seq, mx.max_seq \
             FROM (VALUES ('current_space_profiles'), ('current_scopes'), \
                          ('current_entities'), ('current_state_facets'), \
                          ('active_assertions'), ('active_relations'), \
                          ('search_documents')) AS proj(proj_name) \
             CROSS JOIN current_space_profiles sp \
             CROSS JOIN LATERAL ( \
                 SELECT COALESCE(MAX(ledger_sequence), 0) AS max_seq \
                 FROM events \
                 WHERE space_id = sp.space_id \
                   AND profile_namespace = sp.profile_namespace \
             ) mx",
        )
        .execute(&mut *tx)
        .await?;

        let canonical_events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
            .fetch_one(&mut *tx)
            .await?;
        let scopes_rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM current_scopes")
            .fetch_one(&mut *tx)
            .await?;
        let entities_rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM current_entities")
            .fetch_one(&mut *tx)
            .await?;
        let state_facets_rebuilt: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM current_state_facets")
                .fetch_one(&mut *tx)
                .await?;
        let assertions_rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM active_assertions")
            .fetch_one(&mut *tx)
            .await?;
        let relations_rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM active_relations")
            .fetch_one(&mut *tx)
            .await?;
        let search_docs_rebuilt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM search_documents")
            .fetch_one(&mut *tx)
            .await?;

        tx.commit().await?;

        Ok(RebuildReport {
            canonical_events,
            scopes_rebuilt,
            entities_rebuilt,
            state_facets_rebuilt,
            assertions_rebuilt,
            relations_rebuilt,
            search_docs_rebuilt,
        })
    }

    /// Look up the latest state-facet value for an entity at or before the
    /// given ledger sequence, scoped to a specific space and profile, returning
    /// full provenance, source, and projection watermark metadata.
    pub async fn state_facet_as_of(
        &self,
        entity: EntityId,
        facet: &str,
        as_of_ledger: i64,
        space: SpaceId,
        profile: &ProfileNamespace,
    ) -> Result<Option<StateFacetAsOf>, StorageError> {
        let row = sqlx::query_as::<_, StateFacetAsOf>(
            "SELECT e.entity_id, \
                    e.payload->>'facet' AS facet, \
                    e.payload->'value' AS value, \
                    e.ledger_sequence, \
                    s.identity AS source_identity, \
                    sr.revision AS source_revision, \
                    p.actor AS provenance_actor, \
                    p.method AS provenance_method, \
                    p.confidence AS provenance_confidence, \
                    (SELECT COALESCE(MAX(e2.ledger_sequence), 0) FROM events e2 \
                     WHERE e2.space_id = e.space_id \
                       AND e2.profile_namespace = e.profile_namespace) AS canonical_ledger_seq, \
                    COALESCE(pw.projected_ledger_seq, 0) AS projected_ledger_seq, \
                    (COALESCE(pw.projected_ledger_seq, 0) < \
                     (SELECT COALESCE(MAX(e2.ledger_sequence), 0) FROM events e2 \
                      WHERE e2.space_id = e.space_id \
                        AND e2.profile_namespace = e.profile_namespace)) AS stale \
             FROM events e \
             JOIN sources s ON e.source_id = s.id \
             JOIN source_revisions sr \
               ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
             JOIN provenance p ON e.provenance_id = p.id \
             LEFT JOIN projection_watermarks pw \
               ON pw.projection_name = 'current_state_facets' \
              AND pw.space_id = e.space_id \
              AND pw.profile_namespace = e.profile_namespace \
             WHERE e.event_type = 'entity_state_facet_set' \
               AND e.entity_id = $1 \
               AND e.payload->>'facet' = $2 \
               AND e.ledger_sequence <= $3 \
               AND e.space_id = $4 \
               AND e.profile_namespace = $5 \
             ORDER BY e.ledger_sequence DESC \
             LIMIT 1",
        )
        .bind(entity.as_uuid())
        .bind(facet)
        .bind(as_of_ledger)
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Look up the latest state-facet value visible at the boundary of a
    /// specific source identity and revision, scoped to a space and profile.
    pub async fn state_facet_as_of_source(
        &self,
        entity: EntityId,
        facet: &str,
        source_identity: &str,
        source_revision: &str,
        space: SpaceId,
        profile: &ProfileNamespace,
    ) -> Result<Option<StateFacetAsOf>, StorageError> {
        let boundary: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(e.ledger_sequence) FROM events e \
             JOIN sources s ON e.source_id = s.id \
             JOIN source_revisions sr \
               ON e.source_revision_id = sr.id AND e.source_id = sr.source_id \
             WHERE s.identity = $1 AND sr.revision = $2 \
               AND e.space_id = $3 AND e.profile_namespace = $4",
        )
        .bind(source_identity)
        .bind(source_revision)
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .fetch_one(&self.pool)
        .await?;

        self.state_facet_as_of(entity, facet, boundary.unwrap_or(0), space, profile)
            .await
    }

    /// Return the current value of a state facet for an entity, using the
    /// `current_state_facets` projection as a candidate but revalidating
    /// against the canonical events row by `set_seq` and all
    /// entity/space/profile/facet conditions.
    ///
    /// Returns full source revision, provenance, event-derived canonical
    /// boundary, projected boundary, and stale flag.
    pub async fn current_state_facet(
        &self,
        entity: EntityId,
        facet: &str,
        space: SpaceId,
        profile: &ProfileNamespace,
    ) -> Result<Option<StateFacetAsOf>, StorageError> {
        let row = sqlx::query_as::<_, StateFacetAsOf>(
            "SELECT \
                csf.entity_id, \
                csf.facet, \
                e.payload->'value' AS value, \
                csf.set_seq AS ledger_sequence, \
                s.identity AS source_identity, \
                sr.revision AS source_revision, \
                p.actor AS provenance_actor, \
                p.method AS provenance_method, \
                p.confidence AS provenance_confidence, \
                (SELECT COALESCE(MAX(e2.ledger_sequence), 0) FROM events e2 \
                 WHERE e2.space_id = csf.space_id \
                   AND e2.profile_namespace = csf.profile_namespace) AS canonical_ledger_seq, \
                COALESCE(pw.projected_ledger_seq, 0) AS projected_ledger_seq, \
                (COALESCE(pw.projected_ledger_seq, 0) < \
                 (SELECT COALESCE(MAX(e2.ledger_sequence), 0) FROM events e2 \
                  WHERE e2.space_id = csf.space_id \
                    AND e2.profile_namespace = csf.profile_namespace)) AS stale \
             FROM current_state_facets csf \
             JOIN events e ON e.ledger_sequence = csf.set_seq \
               AND e.entity_id = csf.entity_id \
               AND e.space_id = csf.space_id \
               AND e.profile_namespace = csf.profile_namespace \
               AND e.event_type = 'entity_state_facet_set' \
               AND e.payload->>'facet' = csf.facet \
               AND e.payload->'value' = csf.value \
             JOIN sources s ON e.source_id = s.id \
             JOIN source_revisions sr \
               ON e.source_revision_id = sr.id \
              AND e.source_id = sr.source_id \
             JOIN provenance p ON e.provenance_id = p.id \
             LEFT JOIN projection_watermarks pw \
               ON pw.projection_name = 'current_state_facets' \
              AND pw.space_id = csf.space_id \
              AND pw.profile_namespace = csf.profile_namespace \
             WHERE csf.entity_id = $1 \
               AND csf.facet = $2 \
               AND csf.space_id = $3 \
               AND csf.profile_namespace = $4 \
             LIMIT 1",
        )
        .bind(entity.as_uuid())
        .bind(facet)
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// Return all descendant scopes of the given root, with their containment
    /// path (inclusive of the root), depth, and label, filtered to the same
    /// space and profile.  A cycle guard prevents infinite recursion.
    ///
    /// Results are ordered by depth then scope_id for deterministic output.
    pub async fn descendants(
        &self,
        scope: ScopeId,
        space: SpaceId,
        profile: &ProfileNamespace,
    ) -> Result<Vec<ScopeDescendant>, StorageError> {
        let rows = sqlx::query_as::<_, ScopeDescendant>(
            "WITH RECURSIVE descendant_tree AS ( \
               SELECT scope_id, 0 AS depth, ARRAY[scope_id]::uuid[] AS path \
               FROM current_scopes \
               WHERE scope_id = $1 AND space_id = $2 AND profile_namespace = $3 \
               UNION ALL \
               SELECT cs.scope_id, dt.depth + 1, dt.path || cs.scope_id \
               FROM current_scopes cs \
               JOIN descendant_tree dt ON cs.parent_scope_id = dt.scope_id \
               WHERE cs.space_id = $2 AND cs.profile_namespace = $3 \
                 AND NOT (cs.scope_id = ANY(dt.path)) \
             ) \
             SELECT dt.scope_id, dt.depth, dt.path, cs.label \
             FROM descendant_tree dt \
             JOIN current_scopes cs \
               ON cs.scope_id = dt.scope_id \
              AND cs.space_id = $2 \
              AND cs.profile_namespace = $3 \
             WHERE dt.scope_id <> $1 \
             ORDER BY dt.depth, dt.scope_id",
        )
        .bind(scope.as_uuid())
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// Return freshness metadata for a projection within a space and profile.
    ///
    /// A missing projection watermark honestly returns `projected_ledger_seq = 0`
    /// and `canonical_ledger_seq = MAX(events.ledger_sequence)` for that
    /// space+profile, never claiming current.
    pub async fn projection_freshness(
        &self,
        projection_name: &str,
        space: SpaceId,
        profile: &ProfileNamespace,
    ) -> Result<ProjectionFreshness, StorageError> {
        // Scalar subqueries guarantee exactly one row.
        let (canonical, projected): (i64, i64) = sqlx::query_as(
            "SELECT \
                COALESCE((SELECT MAX(e.ledger_sequence) FROM events e \
                          WHERE e.space_id = $2 \
                            AND e.profile_namespace = $3), 0) \
                    AS canonical_ledger_seq, \
                COALESCE( \
                    (SELECT pw.projected_ledger_seq FROM projection_watermarks pw \
                     WHERE pw.projection_name = $1 \
                       AND pw.space_id = $2 \
                       AND pw.profile_namespace = $3), \
                    0 \
                ) AS projected_ledger_seq",
        )
        .bind(projection_name)
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .fetch_one(&self.pool)
        .await?;

        let stale = projected < canonical;

        let source_boundaries: Vec<SourceBoundary> = sqlx::query_as(
            "SELECT \
                s.identity AS source_identity, \
                sr.revision AS source_revision, \
                sw.last_event_seq, \
                (sw.last_event_seq > $3) AS ahead_of_projection \
             FROM source_watermarks sw \
             JOIN sources s ON sw.source_id = s.id \
             JOIN source_revisions sr \
               ON sw.source_revision_id = sr.id \
              AND sw.source_id = sr.source_id \
             WHERE sw.space_id = $1 \
               AND sw.profile_namespace = $2 \
             ORDER BY s.identity",
        )
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .bind(projected)
        .fetch_all(&self.pool)
        .await?;

        Ok(ProjectionFreshness {
            projection_name: projection_name.to_string(),
            space_id: space.as_uuid(),
            profile_namespace: profile.as_str().to_string(),
            canonical_ledger_seq: canonical,
            projected_ledger_seq: projected,
            stale,
            source_boundaries,
        })
    }

    /// Return active relations where `subject` is the source entity, filtered
    /// to the given space and profile.
    ///
    /// Joins canonical `relation_lifecycle_history` (open intervals) with the
    /// opened event's provenance and source metadata.  The `active_relations`
    /// projection watermark provides freshness context.
    pub async fn active_relations_from(
        &self,
        subject: EntityId,
        space: SpaceId,
        profile: &ProfileNamespace,
    ) -> Result<Vec<ActiveRelationResult>, StorageError> {
        let rows = sqlx::query_as::<_, ActiveRelationResult>(
            "SELECT \
                rlh.relation_id, \
                rlh.subject_id, \
                rlh.predicate, \
                rlh.object_id, \
                rlh.object_space_id, \
                rlh.object_profile_namespace, \
                rlh.valid_from_seq, \
                s.identity AS source_identity, \
                sr.revision AS source_revision, \
                p.actor AS provenance_actor, \
                p.method AS provenance_method, \
                p.confidence AS provenance_confidence, \
                (SELECT COALESCE(MAX(e2.ledger_sequence), 0) FROM events e2 \
                 WHERE e2.space_id = rlh.space_id \
                   AND e2.profile_namespace = rlh.profile_namespace) AS canonical_ledger_seq, \
                COALESCE(pw.projected_ledger_seq, 0) AS projected_ledger_seq, \
                (COALESCE(pw.projected_ledger_seq, 0) \
                 < (SELECT COALESCE(MAX(e2.ledger_sequence), 0) FROM events e2 \
                    WHERE e2.space_id = rlh.space_id \
                      AND e2.profile_namespace = rlh.profile_namespace)) AS stale \
             FROM relation_lifecycle_history rlh \
             JOIN events e ON rlh.opened_event = e.ledger_sequence \
             JOIN sources s ON e.source_id = s.id \
             JOIN source_revisions sr \
               ON e.source_revision_id = sr.id \
              AND e.source_id = sr.source_id \
             JOIN provenance p ON e.provenance_id = p.id \
             LEFT JOIN projection_watermarks pw \
               ON pw.projection_name = 'active_relations' \
              AND pw.space_id = rlh.space_id \
              AND pw.profile_namespace = rlh.profile_namespace \
             WHERE rlh.valid_to_seq IS NULL \
               AND rlh.subject_id = $1 \
               AND rlh.space_id = $2 \
               AND rlh.profile_namespace = $3 \
             ORDER BY rlh.relation_id",
        )
        .bind(subject.as_uuid())
        .bind(space.as_uuid())
        .bind(profile.as_str())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }
}
