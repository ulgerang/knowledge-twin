## ADDED Requirements

### Requirement: PostgreSQL SHALL be the sole canonical authority

The kernel SHALL store canonical events, idempotency receipts, assertions, relations, provenance, lifecycle transitions, and relevant watermarks in PostgreSQL, and SHALL NOT delegate canonical writes to a Domain Pack, producer, adapter, or secondary projection store.

#### Scenario: A canonical event is committed

- **WHEN** a validated event changes canonical state
- **THEN** the event, idempotency receipt, provenance, and documented outbox effects commit within their PostgreSQL transaction boundary
- **AND** an interrupted transaction leaves no partial canonical state

#### Scenario: A secondary projection is unavailable

- **WHEN** an ontology, graph, vector, or other read projection is deleted or offline
- **THEN** canonical history remains intact in PostgreSQL
- **AND** the projection can be rebuilt without accepting canonical writes

### Requirement: The kernel SHALL persist immutable domain events

The kernel SHALL append idempotent events with stable identity, payload version, occurrence time, recording time, source revision, and provenance, and SHALL NOT rewrite an accepted prior event.

#### Scenario: A correction is recorded

- **WHEN** a source corrects a prior assertion
- **THEN** the kernel appends a retraction, replacement, retirement, or supersession event
- **AND** the original event remains queryable

#### Scenario: An adapter retries an event

- **WHEN** the same idempotency key and payload are submitted again
- **THEN** the kernel returns the original receipt
- **AND** no duplicate event is appended

### Requirement: The kernel SHALL rebuild current and historical state

The kernel SHALL derive current entity state and active assertions from the event ledger and SHALL reconstruct state at an explicit event, source revision, or time boundary.

#### Scenario: Current projections are removed

- **WHEN** rebuildable projections are deleted and replayed from intact events
- **THEN** canonical state and active relations match the pre-rebuild result

#### Scenario: A historical boundary is queried

- **WHEN** a user queries an entity before a later supersession event
- **THEN** the state active at that boundary is returned
- **AND** later state is excluded

### Requirement: The kernel SHALL separate candidate and canonical assertions

The kernel SHALL store candidate, canonical, retired, and retracted assertion lifecycle explicitly, and SHALL require an explicit promotion or deterministic verification event before a candidate becomes canonical.

#### Scenario: An agent proposes a relation

- **WHEN** an agent-derived relation has no promotion or verification evidence
- **THEN** canonical-only queries exclude it
- **AND** candidate-inclusive queries label it as candidate

### Requirement: The kernel SHALL support recursive cycle-free scopes

The kernel SHALL represent recursive scope containment with one canonical parent per non-root scope, SHALL reject containment cycles, and SHALL preserve prior containment intervals when a scope moves.

#### Scenario: A project is queried recursively

- **WHEN** a project contains nested groups and components
- **THEN** every descendant is returned once with its containment path

#### Scenario: A cycle is proposed

- **WHEN** an adapter proposes making an ancestor a descendant
- **THEN** the kernel rejects the containment update

### Requirement: The kernel SHALL preserve versioned cross-scope relations

The kernel SHALL store typed cross-scope and cross-project relations independently from containment with validity, profile namespace, provenance, and retirement history.

#### Scenario: A component depends on another project

- **WHEN** the dependency is active and visible to the caller
- **THEN** the dependency edge is returned with validity and provenance
- **AND** the target project does not become a containment child

### Requirement: The kernel SHALL expose provenance and freshness

Every canonical result SHALL expose its source identity, source revision, authority method, active profile, and projection watermark, and SHALL identify stale or unreconciled sources.

#### Scenario: A source is ahead of its projection

- **WHEN** a fast query reads the latest known projection
- **THEN** the result is marked stale
- **AND** both source and projection revisions are visible

### Requirement: The kernel SHALL remain independent from prior and coding products

The kernel SHALL implement its contracts within Knowledge Twin, SHALL NOT require OmniLite libraries, schemas, daemons, or recall APIs, and SHALL NOT embed GDC or GDC Sentinel runtime packages or databases.

#### Scenario: External coding evidence is accepted

- **WHEN** a versioned external adapter submits coding evidence through the public event protocol
- **THEN** the kernel validates and stores the generic envelope without GDC-specific kernel types
- **AND** the adapter remains deployable outside the Knowledge Twin kernel
