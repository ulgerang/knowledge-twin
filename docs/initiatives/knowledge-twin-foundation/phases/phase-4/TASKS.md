# Phase 4 Tasks

## 1. Query Protocol

- [ ] Create proposed crates/twin-query/ with structured query and result envelopes.
- [ ] Define lane protocol, hard filters, budgets, watermarks, and explanation levels.
- [ ] Keep Pack vocabulary behind a query-policy interface.
- [ ] Define PostgreSQL final-result revalidation for every candidate source.

## 2. Candidate Lanes

- [ ] Implement exact identity and tag lookup.
- [ ] Implement deterministic PostgreSQL FTS retrieval.
- [ ] Implement direct and bounded PostgreSQL graph traversal.
- [ ] Do not implement vector search; define only the extension boundary if required.

## 3. Fusion and Evidence

- [ ] Implement deterministic rank fusion with a versioned policy.
- [ ] Apply authority, freshness, canonical status, and derivation depth after hard filters.
- [ ] Return minimal explanation for every result.
- [ ] Return detailed graph paths and per-lane ranks only in detailed mode.

## 4. Consistency Modes

- [ ] Implement fast mode with visible watermarks.
- [ ] Implement fresh mode with bounded source reconciliation and explicit failure.
- [ ] Implement as-of mode over event or source revision boundaries.

## 5. Specialized Projection Decision Gate

- [ ] Define a representative recursive and ontology-oriented benchmark workload.
- [ ] Compare PostgreSQL-only behavior with candidate ontology or graph stores only if PostgreSQL misses an explicit target.
- [ ] Require one-way outbox ingestion, visible lag, full deletion/rebuild, and no canonical-write path for any accepted projection.
- [ ] Require all external candidate IDs to be revalidated against PostgreSQL.
- [ ] Record a decision to adopt or defer; do not add a database merely to complete the phase.

## 6. Verification

- [ ] Add coding, fiction, and mixed query golden tests.
- [ ] Add budget truncation and permission leakage tests.
- [ ] Run all workspace tests.
- [ ] Run openspec validate define-knowledge-twin-foundation --strict.

## Handoff Check

- [ ] Record query policy versions, known scale limits, and the ontology, graph, or vector projection decision evidence.
