-- Knowledge Twin Foundation Schema (Phase 1)
-- Target: PostgreSQL 17 minimum. No extensions required.
--
-- Canonical tables store immutable authority data and are never deleted by
-- projection rebuild operations. Projection tables are disposable and
-- reconstructed from the event ledger. All UUIDs are application-generated.

-- ===========================================================================
-- 1. Normalized canonical reference tables
-- ===========================================================================

-- External source identities.
CREATE TABLE sources (
    id        BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    identity  TEXT NOT NULL,
    CHECK (btrim(identity) <> '')
);

CREATE UNIQUE INDEX sources_identity_uidx ON sources (identity);

-- Revisions of a given source.
CREATE TABLE source_revisions (
    id            BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source_id     BIGINT NOT NULL REFERENCES sources (id),
    revision      TEXT NOT NULL,
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CHECK (btrim(revision) <> '')
);

CREATE UNIQUE INDEX source_revisions_source_revision_uidx
    ON source_revisions (source_id, revision);

-- Composite unique key enabling events FK that binds revision to its source.
CREATE UNIQUE INDEX source_revisions_id_source_uidx
    ON source_revisions (id, source_id);

-- Provenance rows: actor, authority method, optional confidence.
CREATE TABLE provenance (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor      TEXT NOT NULL,
    method     TEXT NOT NULL,
    confidence DOUBLE PRECISION,
    CHECK (btrim(actor) <> ''),
    CHECK (btrim(method) <> ''),
    CHECK (confidence IS NULL OR (confidence >= 0.0 AND confidence <= 1.0))
);

-- ===========================================================================
-- 2. Immutable event ledger
-- ===========================================================================

CREATE TABLE events (
    ledger_sequence     BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_id            UUID        NOT NULL,
    space_id            UUID        NOT NULL,
    scope_id            UUID,
    entity_id           UUID,
    profile_namespace   TEXT        NOT NULL,
    producer_id         TEXT        NOT NULL,
    idempotency_key     TEXT        NOT NULL,
    payload_digest      BYTEA       NOT NULL,
    event_type          TEXT        NOT NULL,
    payload_version     INTEGER     NOT NULL,
    payload             JSONB       NOT NULL,
    occurred_at         TIMESTAMPTZ NOT NULL,
    recorded_at         TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    source_id           BIGINT      NOT NULL REFERENCES sources (id),
    source_revision_id  BIGINT      NOT NULL,
    provenance_id       BIGINT      NOT NULL REFERENCES provenance (id),
    protocol_version    SMALLINT    NOT NULL CHECK (protocol_version > 0),
    pack_id             TEXT        NOT NULL CHECK (btrim(pack_id) <> ''),
    pack_version        TEXT        NOT NULL CHECK (btrim(pack_version) <> ''),
    FOREIGN KEY (source_revision_id, source_id)
        REFERENCES source_revisions (id, source_id),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(producer_id) <> ''),
    CHECK (btrim(idempotency_key) <> ''),
    CHECK (btrim(event_type) <> ''),
    CHECK (payload_version > 0),
    CHECK (octet_length(payload_digest) = 32)
);

CREATE UNIQUE INDEX events_event_id_uidx ON events (event_id);
CREATE INDEX events_producer_idempotency_idx ON events (producer_id, idempotency_key);
CREATE INDEX events_space_profile_idx ON events (space_id, profile_namespace);
CREATE INDEX events_space_scope_idx ON events (space_id, scope_id);

-- ===========================================================================
-- 3. Idempotency receipts (canonical, immutable)
-- ===========================================================================

CREATE TABLE idempotency_receipts (
    id              BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    producer_id     TEXT        NOT NULL,
    idempotency_key TEXT        NOT NULL,
    payload_digest  BYTEA       NOT NULL,
    event_sequence  BIGINT      NOT NULL REFERENCES events (ledger_sequence),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CHECK (btrim(producer_id) <> ''),
    CHECK (btrim(idempotency_key) <> ''),
    CHECK (octet_length(payload_digest) = 32)
);

-- Serializes concurrent attempts for the same producer + key.
CREATE UNIQUE INDEX idempotency_receipts_producer_key_uidx
    ON idempotency_receipts (producer_id, idempotency_key);

-- ===========================================================================
-- 4. Transactional outbox (canonical; processed_at remains mutable)
-- ===========================================================================

CREATE TABLE outbox (
    id             BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    event_sequence BIGINT      NOT NULL REFERENCES events (ledger_sequence),
    payload        JSONB       NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    processed_at   TIMESTAMPTZ
);

CREATE UNIQUE INDEX outbox_event_sequence_uidx ON outbox (event_sequence);

-- ===========================================================================
-- 5. Immutability protection for events and idempotency_receipts
--    Outbox.processed_at and lifecycle history closeable columns remain
--    mutable. Events and receipts are append-only.
-- ===========================================================================

CREATE OR REPLACE FUNCTION twin_prevent_immutable_mutation()
RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    RAISE EXCEPTION
        'table % is append-only; UPDATE and DELETE are not permitted',
        TG_TABLE_NAME;
END;
$$;

CREATE TRIGGER events_immutable
    BEFORE UPDATE OR DELETE ON events
    FOR EACH ROW EXECUTE FUNCTION twin_prevent_immutable_mutation();

CREATE TRIGGER idempotency_receipts_immutable
    BEFORE UPDATE OR DELETE ON idempotency_receipts
    FOR EACH ROW EXECUTE FUNCTION twin_prevent_immutable_mutation();

-- ===========================================================================
-- 6. Canonical source watermarks
--    Tracks the latest source revision ingested per space and profile.
-- ===========================================================================

CREATE TABLE source_watermarks (
    space_id            UUID        NOT NULL,
    profile_namespace   TEXT        NOT NULL,
    source_id           BIGINT      NOT NULL REFERENCES sources (id),
    source_revision_id  BIGINT      NOT NULL,
    last_event_seq      BIGINT      NOT NULL REFERENCES events (ledger_sequence),
    recorded_at         TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (source_revision_id, source_id)
        REFERENCES source_revisions (id, source_id),
    CHECK (btrim(profile_namespace) <> ''),
    PRIMARY KEY (space_id, profile_namespace, source_id)
);

-- ===========================================================================
-- 7. Canonical containment history
--    One canonical parent per scope; prior intervals preserved on move.
-- ===========================================================================

CREATE TABLE containment_history (
    id                BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    space_id          UUID   NOT NULL,
    profile_namespace TEXT   NOT NULL,
    scope_id          UUID   NOT NULL,
    parent_scope_id   UUID,
    valid_from_seq    BIGINT NOT NULL REFERENCES events (ledger_sequence),
    valid_to_seq      BIGINT REFERENCES events (ledger_sequence),
    opened_event      BIGINT NOT NULL REFERENCES events (ledger_sequence),
    closed_event      BIGINT REFERENCES events (ledger_sequence),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (opened_event = valid_from_seq),
    CHECK (closed_event IS NULL OR closed_event = valid_to_seq),
    CHECK (valid_to_seq IS NULL OR valid_to_seq > valid_from_seq),
    CHECK (parent_scope_id IS NULL OR parent_scope_id <> scope_id)
);

CREATE UNIQUE INDEX containment_one_open_uidx
    ON containment_history (scope_id)
    WHERE valid_to_seq IS NULL;

CREATE INDEX containment_space_profile_idx
    ON containment_history (space_id, profile_namespace);
CREATE INDEX containment_parent_idx ON containment_history (parent_scope_id);
CREATE INDEX containment_scope_idx ON containment_history (scope_id);

-- ===========================================================================
-- 8. Canonical assertion lifecycle history
-- ===========================================================================

CREATE TABLE assertion_lifecycle_history (
    id                BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    space_id          UUID   NOT NULL,
    profile_namespace TEXT   NOT NULL,
    assertion_id      UUID   NOT NULL,
    subject_id        UUID   NOT NULL,
    predicate         TEXT   NOT NULL,
    object_value      JSONB  NOT NULL,
    lifecycle         TEXT   NOT NULL,
    valid_from_seq    BIGINT NOT NULL REFERENCES events (ledger_sequence),
    valid_to_seq      BIGINT REFERENCES events (ledger_sequence),
    opened_event      BIGINT NOT NULL REFERENCES events (ledger_sequence),
    closed_event      BIGINT REFERENCES events (ledger_sequence),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(predicate) <> ''),
    CHECK (lifecycle IN ('candidate', 'canonical', 'retired', 'retracted')),
    CHECK (opened_event = valid_from_seq),
    CHECK (closed_event IS NULL OR closed_event = valid_to_seq),
    CHECK (valid_to_seq IS NULL OR valid_to_seq > valid_from_seq)
);

CREATE UNIQUE INDEX assertion_one_open_uidx
    ON assertion_lifecycle_history (assertion_id)
    WHERE valid_to_seq IS NULL;

CREATE INDEX assertion_subject_idx ON assertion_lifecycle_history (subject_id);
CREATE INDEX assertion_space_profile_idx
    ON assertion_lifecycle_history (space_id, profile_namespace);

-- ===========================================================================
-- 9. Canonical relation lifecycle history
--    Carries object_space_id and object_profile_namespace so cross-project
--    and cross-profile edges are explicit.
-- ===========================================================================

CREATE TABLE relation_lifecycle_history (
    id                       BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    space_id                 UUID   NOT NULL,
    profile_namespace        TEXT   NOT NULL,
    relation_id              UUID   NOT NULL,
    subject_id               UUID   NOT NULL,
    predicate                TEXT   NOT NULL,
    object_id                UUID   NOT NULL,
    object_space_id          UUID   NOT NULL,
    object_profile_namespace TEXT   NOT NULL,
    valid_from_seq           BIGINT NOT NULL REFERENCES events (ledger_sequence),
    valid_to_seq             BIGINT REFERENCES events (ledger_sequence),
    opened_event             BIGINT NOT NULL REFERENCES events (ledger_sequence),
    closed_event             BIGINT REFERENCES events (ledger_sequence),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(predicate) <> ''),
    CHECK (btrim(object_profile_namespace) <> ''),
    CHECK (opened_event = valid_from_seq),
    CHECK (closed_event IS NULL OR closed_event = valid_to_seq),
    CHECK (valid_to_seq IS NULL OR valid_to_seq > valid_from_seq)
);

CREATE UNIQUE INDEX relation_one_open_uidx
    ON relation_lifecycle_history (relation_id)
    WHERE valid_to_seq IS NULL;

CREATE INDEX relation_subject_idx ON relation_lifecycle_history (subject_id);
CREATE INDEX relation_object_idx ON relation_lifecycle_history (object_id);
CREATE INDEX relation_space_profile_idx
    ON relation_lifecycle_history (space_id, profile_namespace);

-- ===========================================================================
-- 10. Rebuildable projection tables
--     Disposable and reconstructed from the event ledger.
--     All carry space_id and profile_namespace for isolation.
-- ===========================================================================

CREATE TABLE current_space_profiles (
    space_id          UUID NOT NULL,
    profile_namespace TEXT NOT NULL,
    PRIMARY KEY (space_id, profile_namespace),
    CHECK (btrim(profile_namespace) <> '')
);

CREATE TABLE current_scopes (
    scope_id          UUID NOT NULL,
    space_id          UUID NOT NULL,
    profile_namespace TEXT NOT NULL,
    parent_scope_id   UUID,
    label             TEXT NOT NULL,
    PRIMARY KEY (scope_id),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(label) <> '')
);

CREATE INDEX current_scopes_space_profile_idx
    ON current_scopes (space_id, profile_namespace);
CREATE INDEX current_scopes_parent_idx ON current_scopes (parent_scope_id);

CREATE TABLE current_entities (
    entity_id         UUID NOT NULL,
    space_id          UUID NOT NULL,
    profile_namespace TEXT NOT NULL,
    scope_id          UUID NOT NULL,
    label             TEXT NOT NULL,
    PRIMARY KEY (entity_id),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(label) <> '')
);

CREATE INDEX current_entities_scope_idx ON current_entities (scope_id);
CREATE INDEX current_entities_space_profile_idx
    ON current_entities (space_id, profile_namespace);

CREATE TABLE current_state_facets (
    entity_id         UUID   NOT NULL,
    space_id          UUID   NOT NULL,
    profile_namespace TEXT   NOT NULL,
    facet             TEXT   NOT NULL,
    value             JSONB  NOT NULL,
    set_seq           BIGINT NOT NULL,
    PRIMARY KEY (entity_id, facet),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(facet) <> '')
);

CREATE INDEX current_state_facets_space_profile_idx
    ON current_state_facets (space_id, profile_namespace);

CREATE TABLE active_assertions (
    assertion_id      UUID   NOT NULL,
    space_id          UUID   NOT NULL,
    profile_namespace TEXT   NOT NULL,
    subject_id        UUID   NOT NULL,
    predicate         TEXT   NOT NULL,
    object_value      JSONB  NOT NULL,
    lifecycle         TEXT   NOT NULL,
    PRIMARY KEY (assertion_id),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(predicate) <> ''),
    CHECK (lifecycle IN ('candidate', 'canonical'))
);

CREATE INDEX active_assertions_subject_idx ON active_assertions (subject_id);
CREATE INDEX active_assertions_space_profile_idx
    ON active_assertions (space_id, profile_namespace);
CREATE INDEX active_assertions_lifecycle_idx ON active_assertions (lifecycle);

CREATE TABLE active_relations (
    relation_id              UUID   NOT NULL,
    space_id                 UUID   NOT NULL,
    profile_namespace        TEXT   NOT NULL,
    subject_id               UUID   NOT NULL,
    predicate                TEXT   NOT NULL,
    object_id                UUID   NOT NULL,
    object_space_id          UUID   NOT NULL,
    object_profile_namespace TEXT   NOT NULL,
    PRIMARY KEY (relation_id),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(predicate) <> ''),
    CHECK (btrim(object_profile_namespace) <> '')
);

CREATE INDEX active_relations_subject_idx ON active_relations (subject_id);
CREATE INDEX active_relations_object_idx ON active_relations (object_id);
CREATE INDEX active_relations_space_profile_idx
    ON active_relations (space_id, profile_namespace);

-- ===========================================================================
-- 11. Full-text search projection (rebuildable)
-- ===========================================================================

CREATE TABLE search_documents (
    id                BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    space_id          UUID   NOT NULL,
    profile_namespace TEXT   NOT NULL,
    entity_id         UUID,
    scope_id          UUID,
    doc_type          TEXT   NOT NULL,
    doc_key           TEXT   NOT NULL,
    body              TEXT   NOT NULL,
    search_tsv        tsvector GENERATED ALWAYS AS (to_tsvector('simple', body)) STORED,
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(doc_type) <> ''),
    CHECK (btrim(doc_key) <> ''),
    CHECK (btrim(body) <> '')
);

CREATE UNIQUE INDEX search_documents_space_profile_type_key_uidx
    ON search_documents (space_id, profile_namespace, doc_type, doc_key);

CREATE INDEX search_documents_tsv_gin ON search_documents USING gin (search_tsv);
CREATE INDEX search_documents_space_profile_idx
    ON search_documents (space_id, profile_namespace);

-- ===========================================================================
-- 12. Projection watermarks (rebuildable)
--     Keyed by projection + space + profile with visible canonical and
--     projected ledger sequence boundaries.
-- ===========================================================================

CREATE TABLE projection_watermarks (
    projection_name       TEXT        NOT NULL,
    space_id              UUID        NOT NULL,
    profile_namespace     TEXT        NOT NULL,
    canonical_ledger_seq  BIGINT      NOT NULL,
    projected_ledger_seq  BIGINT      NOT NULL,
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CHECK (btrim(projection_name) <> ''),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (projected_ledger_seq <= canonical_ledger_seq),
    PRIMARY KEY (projection_name, space_id, profile_namespace)
);
