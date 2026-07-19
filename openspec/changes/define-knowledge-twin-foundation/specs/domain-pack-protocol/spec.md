## ADDED Requirements

### Requirement: Domain Packs SHALL be versioned and namespaced

Every Domain Pack SHALL declare a stable ID, version, namespaces, kernel compatibility range, migrations, and domain-specific entity, event, relation, state-facet, authority, and query policy.

#### Scenario: Two profiles use similar names

- **WHEN** coding and fiction profiles declare entities named Quest
- **THEN** their identities remain distinct by namespace
- **AND** equivalence or implementation is represented by an explicit bridge relation

### Requirement: Domain Packs SHALL use the kernel event protocol

Domain Packs and external adapters SHALL submit idempotent, versioned event envelopes through the public kernel API and SHALL NOT write PostgreSQL or secondary projection tables, mutate prior events, or depend on storage-internal APIs.

#### Scenario: A Pack ingests an external record

- **WHEN** the adapter maps the record
- **THEN** it includes source revision, payload version, provenance, and idempotency
- **AND** the kernel validates the envelope before commit

#### Scenario: A producer attempts direct storage access

- **WHEN** a Domain Pack or adapter attempts to bypass the public protocol
- **THEN** it has no supported canonical-write path
- **AND** the integration is rejected as incompatible

### Requirement: Concrete producer adapters SHALL remain outside the kernel

Knowledge Twin SHALL own the public Domain Pack, event, and query contracts, while concrete adapters for independent products such as GDC or GDC Sentinel SHALL live with the producer or in a separate adapter boundary and SHALL NOT become kernel runtime dependencies.

#### Scenario: Coding producer compatibility is tested

- **WHEN** representative GDC, OpenSpec, Git, and test envelopes are ingested
- **THEN** compatibility is proven through versioned fixtures and public contracts
- **AND** no GDC or GDC Sentinel package or database is embedded in the kernel

### Requirement: Domain Packs SHALL own domain meaning

Domain Packs SHALL define domain vocabulary, state facets, validation, authority, promotion, and query policy without requiring the kernel to embed coding or fiction types.

#### Scenario: External coding and fiction fixtures run

- **WHEN** both fixtures use the same kernel API
- **THEN** external coding states and fiction canon states are interpreted by their profiles
- **AND** no kernel schema change is required for domain vocabulary

### Requirement: Agent inference SHALL remain candidate evidence

A Domain Pack SHALL classify agent extraction or inference as candidate unless an explicit human promotion or Pack-declared deterministic verification event exists.

#### Scenario: Inferred fiction canon is queried

- **WHEN** an agent infers a world rule from notes
- **THEN** the rule is not returned as approved canon
- **AND** its candidate source remains queryable

### Requirement: Mixed profiles SHALL isolate authority

A space MAY enable multiple compatible Domain Packs, but each Pack SHALL remain within its namespaces and authority policy and SHALL NOT promote or retire another Pack's assertions without an explicit bridge policy.

#### Scenario: A game project enables coding and fiction

- **WHEN** a fiction quest links to a code implementation
- **THEN** the edge records both namespaced identities and provenance
- **AND** neither Pack gains implicit authority over the other

### Requirement: Domain Packs SHALL not require Markdown at query time

Domain Packs MAY ingest OpenSpec, OKF, manuscript, or other document sources, but SHALL compile them into events and projections and SHALL NOT scan source Markdown during runtime query execution.

#### Scenario: An approved OpenSpec requirement is queried

- **WHEN** a query filters for approved intent
- **THEN** it reads the compiled canonical assertion and provenance
- **AND** it does not infer approval from the presence of a Markdown file
