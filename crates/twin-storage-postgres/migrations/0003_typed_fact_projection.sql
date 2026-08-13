-- Disposable evidence and interpretation projections. Canonical tables never
-- refer here and no projection path may write canonical history.
CREATE TABLE evidence_slices (
    slice_id BYTEA PRIMARY KEY CHECK (octet_length(slice_id) = 32),
    space_id UUID NOT NULL, profile_namespace TEXT NOT NULL CHECK (btrim(profile_namespace) <> ''),
    entity_id UUID NOT NULL, source_facet TEXT NOT NULL CHECK (btrim(source_facet) <> '' AND source_facet LIKE '%:%'),
    source_set_seq BIGINT NOT NULL REFERENCES events (ledger_sequence),
    segmentation_version TEXT NOT NULL CHECK (btrim(segmentation_version) <> ''),
    segment_metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    byte_start INTEGER NOT NULL CHECK (byte_start >= 0), byte_end INTEGER NOT NULL CHECK (byte_end > byte_start),
    source_digest BYTEA NOT NULL CHECK (octet_length(source_digest) = 32),
    excerpt_digest BYTEA NOT NULL CHECK (octet_length(excerpt_digest) = 32),
    projected_ledger_seq BIGINT NOT NULL CHECK (projected_ledger_seq >= source_set_seq),
    UNIQUE(space_id, profile_namespace, entity_id, source_facet, source_set_seq, segmentation_version, segment_metadata, byte_start, byte_end)
);
CREATE TABLE referents (
    referent_id BYTEA PRIMARY KEY CHECK (octet_length(referent_id) = 32),
    space_id UUID NOT NULL, profile_namespace TEXT NOT NULL CHECK (btrim(profile_namespace) <> ''),
    slice_id BYTEA NOT NULL REFERENCES evidence_slices(slice_id) ON DELETE CASCADE,
    normalized_mention TEXT NOT NULL CHECK (btrim(normalized_mention) <> ''),
    candidate_entity_id UUID,
    UNIQUE(space_id, profile_namespace, slice_id, normalized_mention)
);
CREATE TABLE claims (
    claim_id BYTEA PRIMARY KEY CHECK (octet_length(claim_id) = 32),
    space_id UUID NOT NULL, profile_namespace TEXT NOT NULL CHECK (btrim(profile_namespace) <> ''),
    entity_id UUID NOT NULL,
    -- Endpoint tags are part of the projection contract; JSON values alone
    -- must never make a Referent, Entity, Concept, and Literal ambiguous.
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('entity', 'referent', 'concept', 'literal')),
    subject_payload JSONB NOT NULL,
    subject_value JSONB NOT NULL,
    predicate TEXT NOT NULL CHECK (btrim(predicate) <> '' AND predicate LIKE '%:%'),
    object_kind TEXT NOT NULL CHECK (object_kind IN ('entity', 'referent', 'concept', 'literal')),
    object_payload JSONB NOT NULL,
    object_value JSONB NOT NULL, role TEXT CHECK (btrim(role) <> '' AND role LIKE '%:%'),
    fact_state TEXT NOT NULL CHECK (fact_state IN ('affirmed', 'negated', 'uncertain')),
    event_time_start TIMESTAMPTZ, event_time_end TIMESTAMPTZ,
    source_facet TEXT NOT NULL CHECK (btrim(source_facet) <> '' AND source_facet LIKE '%:%'),
    source_set_seq BIGINT NOT NULL REFERENCES events (ledger_sequence),
    source_digest BYTEA NOT NULL CHECK (octet_length(source_digest) = 32),
    turn_ordinal INTEGER NOT NULL CHECK (turn_ordinal >= 0),
    turn_role TEXT NOT NULL CHECK (btrim(turn_role) <> ''),
    byte_start INTEGER NOT NULL CHECK (byte_start >= 0), byte_end INTEGER NOT NULL CHECK (byte_end > byte_start),
    excerpt_digest BYTEA NOT NULL CHECK (octet_length(excerpt_digest) = 32),
    projector_version TEXT NOT NULL CHECK (btrim(projector_version) <> ''),
    extraction_version TEXT NOT NULL CHECK (btrim(extraction_version) <> ''),
    normalization_version TEXT NOT NULL CHECK (btrim(normalization_version) <> ''),
    rule_set_version TEXT NOT NULL CHECK (btrim(rule_set_version) <> ''),
    lens_id TEXT NOT NULL CHECK (btrim(lens_id) <> '' AND lens_id LIKE '%:%'),
    lens_version TEXT NOT NULL CHECK (btrim(lens_version) <> '' AND lens_version LIKE '%:%'),
    generator_version TEXT NOT NULL CHECK (btrim(generator_version) <> ''),
    input_contract_version TEXT NOT NULL CHECK (btrim(input_contract_version) <> ''),
    output_contract_version TEXT NOT NULL CHECK (btrim(output_contract_version) <> ''),
    lens_contract_digest BYTEA NOT NULL CHECK (octet_length(lens_contract_digest) = 32),
    derivation_metadata JSONB NOT NULL DEFAULT '{}'::jsonb,
    confidence DOUBLE PRECISION NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    derivation_kind TEXT NOT NULL CHECK (derivation_kind IN ('extracted', 'derived')),
    derivation_depth INTEGER NOT NULL CHECK (derivation_depth >= 0),
    parent_fact_id BYTEA,
    rule_id TEXT,
    projected_ledger_seq BIGINT NOT NULL,
    CHECK (subject_payload = subject_value),
    CHECK (object_payload = object_value),
    CHECK (event_time_end IS NULL OR event_time_start < event_time_end),
    CHECK (projected_ledger_seq >= source_set_seq),
    CHECK ((derivation_kind = 'extracted' AND derivation_depth = 0 AND parent_fact_id IS NULL AND rule_id IS NULL)
        OR (derivation_kind = 'derived' AND derivation_depth > 0 AND octet_length(parent_fact_id) = 32 AND btrim(rule_id) <> '' AND rule_id LIKE '%:%')),
    CONSTRAINT claims_parent_fk FOREIGN KEY (parent_fact_id)
        REFERENCES claims (claim_id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
);
CREATE TABLE claim_evidence_links (
    claim_id BYTEA NOT NULL REFERENCES claims(claim_id) ON DELETE CASCADE,
    slice_id BYTEA NOT NULL REFERENCES evidence_slices(slice_id) ON DELETE CASCADE,
    PRIMARY KEY (claim_id, slice_id)
);
CREATE TABLE lens_projection_runs (
    run_id BYTEA PRIMARY KEY CHECK (octet_length(run_id) = 32), space_id UUID NOT NULL,
    profile_namespace TEXT NOT NULL CHECK (btrim(profile_namespace) <> ''),
    pack_id TEXT NOT NULL CHECK (btrim(pack_id) <> ''),
    pack_version TEXT NOT NULL CHECK (btrim(pack_version) <> ''),
    lens_id TEXT NOT NULL,
    lens_version TEXT NOT NULL CHECK (btrim(lens_version) <> ''),
    generator_version TEXT NOT NULL CHECK (btrim(generator_version) <> ''),
    input_contract_version TEXT NOT NULL CHECK (btrim(input_contract_version) <> ''),
    output_contract_version TEXT NOT NULL CHECK (btrim(output_contract_version) <> ''),
    lens_contract_digest BYTEA NOT NULL CHECK (octet_length(lens_contract_digest) = 32),
    declared_source_facets TEXT[] NOT NULL CHECK (cardinality(declared_source_facets) > 0),
    canonical_boundary_seq BIGINT NOT NULL CHECK (canonical_boundary_seq >= 0),
    complete BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE TABLE lens_projection_coverage (
    run_id BYTEA NOT NULL REFERENCES lens_projection_runs(run_id) ON DELETE CASCADE,
    source_set_seq BIGINT NOT NULL REFERENCES events(ledger_sequence), PRIMARY KEY(run_id, source_set_seq)
);
-- The reserved typed-fact writer freezes the exact normalized output set when
-- it records source coverage.  The generic Lens coverage table stays
-- domain-neutral; this compatibility proof is deliberately typed-only.
CREATE TABLE typed_fact_source_coverage (
    run_id BYTEA NOT NULL,
    source_set_seq BIGINT NOT NULL,
    output_count INTEGER NOT NULL CHECK (output_count >= 0 AND output_count <= 10000),
    output_claim_ids BYTEA[] NOT NULL,
    PRIMARY KEY (run_id, source_set_seq),
    FOREIGN KEY (run_id, source_set_seq)
        REFERENCES lens_projection_coverage(run_id, source_set_seq) ON DELETE CASCADE,
    CHECK (cardinality(output_claim_ids) = output_count),
    CHECK (array_position(output_claim_ids, NULL) IS NULL)
);
CREATE TABLE typed_fact_source_membership (
    run_id BYTEA NOT NULL,
    source_set_seq BIGINT NOT NULL,
    claim_id BYTEA NOT NULL CHECK (octet_length(claim_id) = 32),
    slice_id BYTEA NOT NULL CHECK (octet_length(slice_id) = 32),
    PRIMARY KEY (run_id, source_set_seq, claim_id),
    FOREIGN KEY (run_id, source_set_seq)
        REFERENCES typed_fact_source_coverage(run_id, source_set_seq) ON DELETE CASCADE,
    FOREIGN KEY (claim_id, slice_id)
        REFERENCES claim_evidence_links(claim_id, slice_id) ON DELETE RESTRICT
);
CREATE INDEX lens_projection_runs_lookup_idx ON lens_projection_runs
    (space_id, profile_namespace, pack_id, pack_version, lens_id, lens_version, canonical_boundary_seq);
CREATE INDEX lens_projection_coverage_source_idx ON lens_projection_coverage (source_set_seq);
CREATE INDEX typed_fact_source_membership_claim_idx
    ON typed_fact_source_membership (claim_id, slice_id);
CREATE INDEX claims_query_idx ON claims (space_id, profile_namespace, entity_id, predicate, source_set_seq, derivation_depth);
CREATE INDEX claims_source_idx ON claims (space_id, profile_namespace, entity_id, source_facet, source_set_seq);
CREATE INDEX claim_evidence_links_slice_idx ON claim_evidence_links (slice_id, claim_id);
CREATE VIEW typed_facts AS SELECT claim_id AS fact_id, space_id, profile_namespace, entity_id, subject_value, predicate, object_value, role, fact_state, event_time_start, event_time_end, source_facet, source_set_seq, source_digest, turn_ordinal, turn_role, byte_start, byte_end, excerpt_digest, projector_version, extraction_version, normalization_version, rule_set_version, lens_contract_digest, confidence, derivation_kind, derivation_depth, parent_fact_id, rule_id, projected_ledger_seq FROM claims WHERE lens_id = 'compat:typed-fact' AND lens_version = 'compat:v1' AND derivation_metadata @> '{"typed_fact_compatibility": true}'::jsonb;

-- Reads must not trust a sticky `complete` bit after a disposable projection
-- was only partly removed.  This view recomputes coverage and, for the
-- reserved compatibility Lens, proves that the frozen output set still
-- equals both its protected Claim/Slice membership and the exact persisted
-- Claims for the source/run contract.
CREATE VIEW lens_projection_run_readiness AS
SELECT r.run_id,
       r.complete
       AND (
           SELECT COUNT(*)
           FROM events e
           WHERE e.space_id=r.space_id
             AND e.profile_namespace=r.profile_namespace
             AND e.ledger_sequence <= r.canonical_boundary_seq
             AND e.event_type='entity_state_facet_set'
             AND e.entity_id IS NOT NULL
             AND jsonb_typeof(e.payload->'value')='string'
             AND e.payload->>'facet'=ANY(r.declared_source_facets)
             AND e.pack_id=r.pack_id
             AND e.pack_version=r.pack_version
       ) = (
           SELECT COUNT(*)
           FROM lens_projection_coverage lpc
           JOIN events e ON e.ledger_sequence=lpc.source_set_seq
             AND e.space_id=r.space_id
             AND e.profile_namespace=r.profile_namespace
             AND e.ledger_sequence <= r.canonical_boundary_seq
             AND e.event_type='entity_state_facet_set'
             AND e.entity_id IS NOT NULL
             AND jsonb_typeof(e.payload->'value')='string'
             AND e.payload->>'facet'=ANY(r.declared_source_facets)
             AND e.pack_id=r.pack_id
             AND e.pack_version=r.pack_version
           WHERE lpc.run_id=r.run_id
       )
       AND (
           r.lens_id <> 'compat:typed-fact'
           OR (
             r.lens_version = 'compat:v1'
             AND r.input_contract_version = 'compat:typed-fact-input-v1'
             AND r.output_contract_version = 'compat:typed-fact-output-v1'
             AND NOT EXISTS (
               SELECT 1
               FROM lens_projection_coverage lpc
               LEFT JOIN typed_fact_source_coverage proof
                 ON proof.run_id=lpc.run_id
                AND proof.source_set_seq=lpc.source_set_seq
               WHERE lpc.run_id=r.run_id
                 AND (
                     proof.run_id IS NULL
                     OR proof.output_count <> (
                         SELECT COUNT(*)
                         FROM typed_fact_source_membership member
                         WHERE member.run_id=lpc.run_id
                           AND member.source_set_seq=lpc.source_set_seq
                     )
                     OR proof.output_claim_ids <> ARRAY(
                         SELECT member.claim_id
                         FROM typed_fact_source_membership member
                         WHERE member.run_id=lpc.run_id
                           AND member.source_set_seq=lpc.source_set_seq
                         ORDER BY member.claim_id
                     )
                     OR EXISTS (
                         SELECT 1
                         FROM typed_fact_source_membership member
                         WHERE member.run_id=lpc.run_id
                           AND member.source_set_seq=lpc.source_set_seq
                           AND (SELECT COUNT(*) FROM claim_evidence_links link
                                WHERE link.claim_id=member.claim_id) <> 1
                     )
                     OR proof.output_claim_ids <> ARRAY(
                         SELECT c.claim_id
                         FROM claims c
                         WHERE c.space_id=r.space_id
                           AND c.profile_namespace=r.profile_namespace
                           AND c.source_set_seq=lpc.source_set_seq
                           AND c.lens_id=r.lens_id
                           AND c.lens_version=r.lens_version
                           AND c.generator_version=r.generator_version
                           AND c.input_contract_version=r.input_contract_version
                           AND c.output_contract_version=r.output_contract_version
                           AND c.lens_contract_digest=r.lens_contract_digest
                         ORDER BY c.claim_id
                     )
                 )
             )
           )
       ) AS ready
FROM lens_projection_runs r;
