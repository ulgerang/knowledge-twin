## ADDED Requirements

### Requirement: The planner SHALL apply hard filters before retrieval fusion

The planner SHALL apply space, permission, recursive scope, time, active status, profile namespace, and explicit type constraints before candidate ranks are fused, and no lane SHALL reintroduce a filtered candidate.

#### Scenario: A semantically similar private entity exists

- **WHEN** the entity is outside the caller's permitted scope
- **THEN** it is absent from every result
- **AND** similarity cannot override the permission filter

### Requirement: The planner SHALL support deterministic retrieval lanes

The foundation planner SHALL support PostgreSQL-backed exact identity, tag, FTS, and bounded graph lanes through a versioned lane protocol and deterministic fusion policy.

#### Scenario: Multiple lanes find the same entity

- **WHEN** exact, FTS, and graph lanes return the entity
- **THEN** it is deduplicated by stable identity
- **AND** its fused rank is reproducible under the same policy version

### Requirement: The planner SHALL report evidence and watermarks

Every result SHALL include minimal matched-by, source, authority, profile, freshness, and watermark information, while detailed paths, lane ranks, fusion calculations, and conflict lineage MAY be returned in a bounded detailed mode.

#### Scenario: Default explanation is requested

- **WHEN** a normal query returns a result
- **THEN** minimal evidence and freshness are present
- **AND** detailed graph paths are omitted unless requested

### Requirement: The planner SHALL support fast, fresh, and as-of consistency modes

The planner SHALL return latest-known watermarks in fast mode, SHALL reconcile configured sources or report failure in fresh mode, and SHALL reconstruct an explicit historical boundary in as-of mode.

#### Scenario: Fresh reconciliation is unavailable

- **WHEN** a requested source cannot be reconciled
- **THEN** the response explains the failure
- **AND** it does not claim current freshness

### Requirement: Query execution SHALL be bounded

The planner SHALL enforce visible budgets for elapsed time, results, graph depth, graph nodes and edges, type expansion, reconciliation, and explanation size.

#### Scenario: A graph expansion reaches its budget

- **WHEN** the query reaches its configured node or depth limit
- **THEN** the returned result is marked truncated
- **AND** the applied budget is visible

### Requirement: Vector and advanced ontology lanes SHALL remain optional

The foundation SHALL NOT require vector retrieval, learned reranking, a specialized graph database, or general ontology reasoning for acceptance. Any later secondary lane SHALL be a rebuildable read projection with one-way PostgreSQL-derived ingestion, visible watermarks, no canonical-write path, and the same hard-filter, evidence, freshness, and budget invariants.

#### Scenario: No vector engine is configured

- **WHEN** a coding or fiction foundation query runs
- **THEN** exact, tag, FTS, and graph behavior remains complete for the defined acceptance scenarios

#### Scenario: An ontology projection returns candidates

- **WHEN** an optional ontology or graph projection contributes candidate identities
- **THEN** every candidate is revalidated against PostgreSQL permission, scope, time, validity, and canonical-status rules
- **AND** stale or rejected candidates cannot enter the result set

#### Scenario: A specialized projection is proposed

- **WHEN** PostgreSQL has not failed a documented representative workload target
- **THEN** the specialized database remains deferred
- **AND** foundation acceptance does not depend on its presence
