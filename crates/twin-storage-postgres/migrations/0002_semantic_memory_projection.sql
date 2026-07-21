-- Rebuildable semantic memory projection. These rows are derived from the
-- canonical event ledger and may be deleted without losing canonical data.

CREATE TABLE semantic_memory_units (
    unit_id                 BYTEA       PRIMARY KEY,
    space_id                UUID        NOT NULL,
    profile_namespace       TEXT        NOT NULL,
    entity_id               UUID        NOT NULL,
    source_facet            TEXT        NOT NULL,
    source_set_seq          BIGINT      NOT NULL REFERENCES events (ledger_sequence),
    source_input_digest     BYTEA       NOT NULL,
    projector_version       TEXT        NOT NULL,
    memory_unit_policy      TEXT        NOT NULL,
    unit_kind               TEXT        NOT NULL,
    unit_ordinal            INTEGER     NOT NULL,
    body                    TEXT        NOT NULL,
    input_digest            BYTEA       NOT NULL,
    occurred_at             TIMESTAMPTZ NOT NULL,
    projected_ledger_seq    BIGINT      NOT NULL,
    CHECK (octet_length(unit_id) = 32),
    CHECK (btrim(profile_namespace) <> ''),
    CHECK (btrim(source_facet) <> ''),
    CHECK (octet_length(source_input_digest) = 32),
    CHECK (btrim(projector_version) <> ''),
    CHECK (btrim(memory_unit_policy) <> ''),
    CHECK (btrim(unit_kind) <> ''),
    CHECK (unit_ordinal >= 0),
    CHECK (btrim(body) <> ''),
    CHECK (octet_length(input_digest) = 32),
    CHECK (projected_ledger_seq >= source_set_seq),
    UNIQUE (
        space_id,
        profile_namespace,
        entity_id,
        source_set_seq,
        projector_version,
        memory_unit_policy,
        unit_kind,
        unit_ordinal
    )
);

CREATE INDEX semantic_memory_units_entity_idx
    ON semantic_memory_units (
        space_id, profile_namespace, entity_id, projector_version,
        memory_unit_policy, source_set_seq
    );

CREATE TABLE semantic_memory_embeddings (
    unit_id                 BYTEA   NOT NULL REFERENCES semantic_memory_units (unit_id)
                                    ON DELETE CASCADE,
    model_provider          TEXT    NOT NULL,
    model_name              TEXT    NOT NULL,
    model_revision          TEXT    NOT NULL,
    dimension               INTEGER NOT NULL,
    normalized              BOOLEAN NOT NULL,
    embedding               REAL[]  NOT NULL,
    input_digest            BYTEA   NOT NULL,
    projected_ledger_seq    BIGINT  NOT NULL,
    CHECK (btrim(model_provider) <> ''),
    CHECK (btrim(model_name) <> ''),
    CHECK (btrim(model_revision) <> ''),
    CHECK (dimension BETWEEN 1 AND 4096),
    CHECK (normalized),
    CHECK (cardinality(embedding) = dimension),
    CHECK (NOT ('NaN'::REAL = ANY (embedding))),
    CHECK (NOT ('Infinity'::REAL = ANY (embedding))),
    CHECK (NOT ('-Infinity'::REAL = ANY (embedding))),
    CHECK (octet_length(input_digest) = 32),
    PRIMARY KEY (unit_id, model_provider, model_name, model_revision)
);

CREATE INDEX semantic_memory_embeddings_model_idx
    ON semantic_memory_embeddings (
        model_provider, model_name, model_revision, dimension, unit_id
    );
