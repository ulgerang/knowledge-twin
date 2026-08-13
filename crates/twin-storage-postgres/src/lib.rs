//! PostgreSQL canonical persistence for Knowledge Twin.
//!
//! Owns SQL migrations, SQLx transaction boundaries, replay, projections, and
//! PostgreSQL integration-test support. Uses runtime SQLx queries so that
//! `cargo build` and `cargo check` never require a compile-time `DATABASE_URL`.
//!
//! Migrations live in [`migrations/`] and are embedded at compile time by the
//! [`sqlx::migrate!`] macro.

mod claim_projection;
mod digest;
mod error;
mod hybrid;
mod hybrid_asof;
mod lens_projection;
mod query;
mod semantic_projection;
mod store;
mod typed_fact_projection;
mod working_memory;

pub use claim_projection::{
    ClaimInput, ClaimProjectionBatch, ClaimProjectionReceipt, ClaimProjectionSink,
    ClaimProjectionStore, EvidenceSliceInput, ReferentInput, evidence_slice_id, referent_id,
};
pub use error::StorageError;
pub use hybrid::SourceReconciler;
pub use lens_projection::{
    LensProjectionCoverageSink, LensProjectionRunInput, LensProjectionRunReceipt,
    LensProjectionStore, lens_projection_run_id,
};
pub use query::{
    ActiveRelationResult, ProjectionFreshness, RebuildReport, ScopeDescendant, SourceBoundary,
    StateFacetAsOf,
};
pub use semantic_projection::{
    SemanticMemoryUnitInput, SemanticProjectionBatch, SemanticProjectionReceipt,
    SemanticProjectionSink, SemanticProjectionStore, semantic_projection_name,
    semantic_query_projection_name,
};
pub use store::{EventReceipt, MAX_BATCH_EVENT_SUBMISSIONS, PostgresStore};
pub use typed_fact_projection::{
    FactInput, FactProjectionBatch, FactProjectionReceipt,
    TYPED_FACT_COMPAT_INPUT_CONTRACT_VERSION, TYPED_FACT_COMPAT_LENS_ID,
    TYPED_FACT_COMPAT_LENS_VERSION, TYPED_FACT_COMPAT_OUTPUT_CONTRACT_VERSION,
    TYPED_FACT_SEGMENTATION_VERSION, TypedFactProjectionSink, TypedFactProjectionStore,
    typed_fact_generator_version, typed_fact_projection_name,
};

use sqlx::PgPool;
use sqlx::migrate::Migrator;

/// The embedded set of canonical SQL migrations.
///
/// Both tests and runtime bootstrap use this same [`Migrator`] to ensure
/// identical schema. No `DATABASE_URL` is required to compile this crate.
pub static MIGRATOR: Migrator = sqlx::migrate!();

/// Apply all pending canonical migrations to the given pool.
///
/// This is the single entry point for schema bootstrap. It creates or upgrades
/// the canonical event ledger, lifecycle history tables, and rebuildable
/// projections defined in `migrations/0001_foundation.sql`.
///
/// # Errors
///
/// Returns [`StorageError::Migration`] if any migration step fails.
pub async fn migrate(pool: &PgPool) -> Result<(), StorageError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Metadata unit tests — inspect embedded migration SQL without a database.
// These enforce the architect-corrected invariants and must fail on the old
// broken patterns.
// ---------------------------------------------------------------------------

#[cfg(test)]
fn migration_sql() -> &'static str {
    &MIGRATOR.migrations[0].sql
}

#[cfg(test)]
fn semantic_migration_sql() -> &'static str {
    &MIGRATOR.migrations[1].sql
}
#[cfg(test)]
fn typed_fact_migration_sql() -> &'static str {
    &MIGRATOR.migrations[2].sql
}

/// Collapse runs of whitespace so column-type patterns can be matched without
/// worrying about alignment spacing.
#[cfg(test)]
fn normalized(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- Basic metadata ---------------------------------------------------

    #[test]
    fn migrator_embeds_all_migrations() {
        assert_eq!(MIGRATOR.migrations.len(), 3);
    }

    #[test]
    fn foundation_migration_has_version_one() {
        assert_eq!(MIGRATOR.migrations[0].version, 1);
    }

    #[test]
    fn semantic_projection_migration_has_version_two() {
        assert_eq!(MIGRATOR.migrations[1].version, 2);
        let sql = semantic_migration_sql();
        assert!(sql.contains("CREATE TABLE semantic_memory_units"));
        assert!(sql.contains("CREATE TABLE semantic_memory_embeddings"));
        assert!(sql.contains("REFERENCES events (ledger_sequence)"));
        assert!(sql.contains("ON DELETE CASCADE"));
        assert!(!sql.contains("CREATE EXTENSION"));
    }
    #[test]
    fn evidence_claim_migration_is_source_bound() {
        assert_eq!(MIGRATOR.migrations[2].version, 3);
        let sql = typed_fact_migration_sql();
        assert!(sql.contains("CREATE TABLE evidence_slices"));
        assert!(sql.contains("CREATE TABLE claims"));
        assert!(!sql.contains("CREATE TABLE typed_facts"));
        assert!(sql.contains("REFERENCES events (ledger_sequence)"));
        assert!(sql.contains("pack_id TEXT NOT NULL"));
        assert!(sql.contains("pack_version TEXT NOT NULL"));
        assert!(sql.contains("typed_fact_compatibility"));
    }

    #[test]
    fn foundation_migration_description_mentions_foundation() {
        assert!(MIGRATOR.migrations[0].description.contains("foundation"));
    }

    // -- (1) All nonblank checks use btrim --------------------------------

    #[test]
    fn all_nonblank_checks_use_btrim() {
        let sql = migration_sql();
        let total = sql.matches("<> ''").count();
        let with_btrim = sql.matches(") <> ''").count();
        assert_eq!(
            total, with_btrim,
            "every <> '' check must be preceded by ')' from btrim(...)"
        );
    }

    // -- (2) clock_timestamp not now() ------------------------------------

    #[test]
    fn uses_clock_timestamp_not_now() {
        let sql = migration_sql();
        let lower = sql.to_lowercase();
        assert!(
            lower.contains("clock_timestamp()"),
            "timestamps must default to clock_timestamp()"
        );
        assert!(
            !lower.contains("now()"),
            "must not use now(); use clock_timestamp()"
        );
    }

    // -- (3) Composite source/revision FK + first_seen_at -----------------

    #[test]
    fn events_have_composite_source_revision_fk() {
        let sql = migration_sql();
        assert!(
            sql.contains("FOREIGN KEY (source_revision_id, source_id)"),
            "events must enforce source_revision belongs to source via composite FK"
        );
        assert!(
            sql.contains("source_revisions_id_source_uidx"),
            "composite unique index on source_revisions (id, source_id) is required for the FK"
        );
    }

    #[test]
    fn source_revisions_have_first_seen_at() {
        let sql = migration_sql();
        assert!(
            sql.contains("first_seen_at"),
            "source_revisions must carry first_seen_at"
        );
    }

    // -- (4) profile_namespace on assertion and relation history -----------

    #[test]
    fn assertion_history_has_profile_namespace() {
        let norm = normalized(migration_sql());
        let segment = norm
            .split("CREATE TABLE assertion_lifecycle_history")
            .nth(1)
            .unwrap_or("")
            .split("CREATE UNIQUE INDEX")
            .next()
            .unwrap_or("");
        assert!(
            segment.contains("profile_namespace"),
            "assertion_lifecycle_history must carry profile_namespace"
        );
    }

    #[test]
    fn relation_history_has_profile_namespace() {
        let norm = normalized(migration_sql());
        let segment = norm
            .split("CREATE TABLE relation_lifecycle_history")
            .nth(1)
            .unwrap_or("")
            .split("CREATE UNIQUE INDEX")
            .next()
            .unwrap_or("");
        assert!(
            segment.contains("profile_namespace"),
            "relation_lifecycle_history must carry profile_namespace"
        );
    }

    // -- (5) current_space_profiles replaces current_spaces ---------------

    #[test]
    fn current_space_profiles_table_exists() {
        let sql = migration_sql();
        let lower = sql.to_lowercase();
        assert!(
            sql.contains("CREATE TABLE current_space_profiles"),
            "current_space_profiles table must exist"
        );
        assert!(
            !lower.contains("current_spaces"),
            "current_spaces must be replaced by current_space_profiles"
        );
    }

    // -- (6) Projections carry space and profile --------------------------

    #[test]
    fn projections_carry_space_and_profile() {
        let norm = normalized(migration_sql());
        for table in [
            "current_entities",
            "current_state_facets",
            "active_assertions",
            "active_relations",
            "search_documents",
        ] {
            let segment = norm
                .split(&format!("CREATE TABLE {table}"))
                .nth(1)
                .unwrap_or("")
                .split("CREATE")
                .next()
                .unwrap_or("");
            assert!(segment.contains("space_id"), "{table} must carry space_id");
            assert!(
                segment.contains("profile_namespace"),
                "{table} must carry profile_namespace"
            );
        }
    }

    // -- (7) Relations carry object_space_id and object_profile_namespace --

    #[test]
    fn relations_carry_object_space_and_profile() {
        let norm = normalized(migration_sql());
        for table in ["relation_lifecycle_history", "active_relations"] {
            let segment = norm
                .split(&format!("CREATE TABLE {table}"))
                .nth(1)
                .unwrap_or("")
                .split("CREATE")
                .next()
                .unwrap_or("");
            assert!(
                segment.contains("object_space_id"),
                "{table} must carry object_space_id"
            );
            assert!(
                segment.contains("object_profile_namespace"),
                "{table} must carry object_profile_namespace"
            );
        }
    }

    // -- (8) JSONB for assertion object and state-facet values ------------

    #[test]
    fn assertion_object_and_facet_value_are_jsonb() {
        let norm = normalized(migration_sql());
        assert!(
            norm.contains("object_value JSONB"),
            "assertion object_value must be JSONB"
        );
        assert!(
            !norm.contains("object_value TEXT"),
            "object_value must not be TEXT"
        );
        assert!(
            norm.contains("value JSONB"),
            "state-facet value must be JSONB"
        );
        assert!(
            !norm.contains("value TEXT"),
            "state-facet value must not be TEXT"
        );
    }

    // -- (9) active_assertions lifecycle only candidate/canonical ---------

    #[test]
    fn active_assertions_lifecycle_is_candidate_canonical_only() {
        let sql = migration_sql();
        assert!(
            sql.contains("'candidate', 'canonical')"),
            "active_assertions must permit only candidate and canonical"
        );
        assert!(
            sql.contains("'candidate', 'canonical', 'retired', 'retracted')"),
            "assertion_lifecycle_history must permit all four states"
        );
    }

    // -- (10) source_watermarks + projection_watermarks keyed -------------

    #[test]
    fn source_watermarks_table_exists() {
        assert!(
            migration_sql().contains("CREATE TABLE source_watermarks"),
            "missing canonical source_watermarks table"
        );
    }

    #[test]
    fn projection_watermarks_keyed_by_projection_space_profile() {
        let norm = normalized(migration_sql());
        let segment = norm
            .split("CREATE TABLE projection_watermarks")
            .nth(1)
            .unwrap_or("");
        assert!(
            segment.contains("canonical_ledger_seq"),
            "projection_watermarks must expose canonical ledger boundary"
        );
        assert!(
            segment.contains("projected_ledger_seq"),
            "projection_watermarks must expose projected ledger boundary"
        );
        assert!(
            segment.contains("projected_ledger_seq <= canonical_ledger_seq"),
            "projected must not exceed canonical ledger seq"
        );
    }

    // -- (11) search_documents unique by space/profile/type/key -----------

    #[test]
    fn search_documents_unique_by_space_profile_type_key() {
        assert!(
            migration_sql().contains("search_documents_space_profile_type_key_uidx"),
            "search_documents must be unique by space/profile/doc_type/doc_key"
        );
    }

    // -- (12) payload_digest is exactly 32 bytes --------------------------

    #[test]
    fn payload_digest_must_be_32_bytes() {
        let sql = migration_sql();
        assert!(
            sql.contains("octet_length(payload_digest) = 32"),
            "payload_digest CHECK must enforce octet_length = 32"
        );
    }

    // -- (13) opened_event = valid_from_seq; closed_event = valid_to_seq --

    #[test]
    fn opened_and_closed_event_constraints_present() {
        let sql = migration_sql();
        assert!(
            sql.contains("opened_event = valid_from_seq"),
            "opened_event must equal valid_from_seq"
        );
        assert!(
            sql.contains("closed_event IS NULL OR closed_event = valid_to_seq"),
            "closed_event must equal valid_to_seq when closed"
        );
    }

    // -- (14) Immutable triggers on events and idempotency_receipts -------

    #[test]
    fn immutable_triggers_protect_events_and_receipts() {
        let sql = migration_sql();
        assert!(
            sql.contains("twin_prevent_immutable_mutation"),
            "missing immutability trigger function"
        );
        assert!(
            sql.contains("BEFORE UPDATE OR DELETE ON events"),
            "events must have BEFORE UPDATE OR DELETE trigger"
        );
        assert!(
            sql.contains("BEFORE UPDATE OR DELETE ON idempotency_receipts"),
            "idempotency_receipts must have BEFORE UPDATE OR DELETE trigger"
        );
    }

    // -- (15) No domain-specific product names in SQL ---------------------

    #[test]
    fn no_domain_specific_product_names_in_sql() {
        let lower = migration_sql().to_lowercase();
        assert!(
            !lower.contains("gdc"),
            "no domain-specific product names in SQL"
        );
    }

    // -- Carry-forward invariant checks ------------------------------------

    #[test]
    fn foundation_migration_contains_all_canonical_tables() {
        let sql = migration_sql();
        for table in [
            "CREATE TABLE sources",
            "CREATE TABLE source_revisions",
            "CREATE TABLE provenance",
            "CREATE TABLE events",
            "CREATE TABLE idempotency_receipts",
            "CREATE TABLE outbox",
            "CREATE TABLE source_watermarks",
            "CREATE TABLE containment_history",
            "CREATE TABLE assertion_lifecycle_history",
            "CREATE TABLE relation_lifecycle_history",
        ] {
            assert!(sql.contains(table), "missing canonical table: {table}");
        }
    }

    #[test]
    fn foundation_migration_contains_projection_tables() {
        let sql = migration_sql();
        for table in [
            "CREATE TABLE current_space_profiles",
            "CREATE TABLE current_scopes",
            "CREATE TABLE current_entities",
            "CREATE TABLE current_state_facets",
            "CREATE TABLE active_assertions",
            "CREATE TABLE active_relations",
            "CREATE TABLE search_documents",
            "CREATE TABLE projection_watermarks",
        ] {
            assert!(sql.contains(table), "missing projection table: {table}");
        }
    }

    #[test]
    fn foundation_migration_has_fts_and_gin() {
        let sql = migration_sql();
        assert!(
            sql.contains("to_tsvector('simple'"),
            "expected simple-config tsvector"
        );
        assert!(sql.contains("USING gin"), "expected GIN index");
    }

    #[test]
    fn foundation_migration_has_partial_unique_indexes() {
        let sql = migration_sql();
        assert!(sql.contains("containment_one_open_uidx"));
        assert!(sql.contains("assertion_one_open_uidx"));
        assert!(sql.contains("relation_one_open_uidx"));
    }

    #[test]
    fn foundation_migration_has_no_extensions_or_db_uuids() {
        let lower = migration_sql().to_lowercase();
        assert!(!lower.contains("create extension"));
        assert!(!lower.contains("gen_random_uuid"));
    }

    #[test]
    fn foundation_migration_has_no_cascade_deletes() {
        let lower = migration_sql().to_lowercase();
        assert!(
            !lower.contains("on delete cascade"),
            "canonical FKs must not cascade delete"
        );
    }
}
