# Knowledge Twin Architecture

Status: Proposed

## Objective

Represent a changing domain as a queryable digital twin whose current state, history, recursive scope, relations, provenance, and freshness can be inspected without treating search indexes or agent inference as authority.

## System Shape

~~~mermaid
flowchart TB
    Sources[Sources and agents] --> Adapters[Domain Pack adapters]
    Adapters --> Ledger[PostgreSQL append-only event ledger]
    Ledger --> Projector[Deterministic projector]
    Projector --> Current[Current state projection]
    Projector --> Relations[Versioned relation graph]
    Projector --> Indexes[Rebuildable retrieval indexes]
    Current --> Planner[Hybrid query planner]
    Relations --> Planner
    Indexes --> Planner
    Projector --> SemanticProjection[Optional semantic or graph read projection]
    SemanticProjection --> Planner
    Planner --> Result[Result plus evidence and freshness]
~~~

## Canonical Concepts

### Scope

A recursive container such as organization, workspace, project, group, or component.

- containment has one canonical parent and cannot form a cycle
- additional membership is represented by a normal versioned relation
- scope movement is recorded as an event
- access and freshness can be evaluated per scope

### Entity

A stable identity for something that can have facts, states, relations, and history.

The kernel does not require a universal desired, observed, or verified field. Domain Packs define state facets and transitions.

### Event

An immutable record of an occurrence, observation, proposal, approval, retraction, or reconciliation.

Minimum fields:

- event ID and idempotency key
- space and scope identity
- entity identity
- event type and payload version
- occurred time and recorded time
- source identity and source revision
- provenance and authority method

### Assertion

A typed subject-predicate-value claim.

Assertions are either:

- candidate: inferred, unreviewed, or not deterministically verified
- canonical: explicitly promoted or deterministically verified
- retired: no longer active but preserved in history

### Relation

A typed, directed, versioned edge between entities or scopes.

Minimum fields:

- subject, predicate, and object
- valid-from and valid-to bounds
- created and retired event IDs
- provenance
- profile namespace

### Projection

A rebuildable view derived from the event ledger.

Examples:

- latest state per entity
- direct and transitive scope membership
- active relation graph
- tags and lexical documents
- vector embeddings
- Pack-declared typed-vocabulary expansion
- project health rollups

## Temporal Model

Knowledge Twin distinguishes:

- occurred time: when the domain event happened
- recorded time: when the system learned about it
- source revision: the external authority revision
- validity interval: when an assertion or relation is considered active

Historical queries must use these fields explicitly. A correction does not rewrite earlier events.

## Consistency Model

Strongly consistent within one kernel commit:

- event append
- idempotency receipt
- canonical promotion or retirement
- direct containment update
- projection watermark update when committed atomically

These canonical commits occur in PostgreSQL.

Eventually consistent and rebuildable:

- FTS
- vector embeddings
- transitive graph closure
- Pack-declared typed-vocabulary expansion
- aggregate health views

Every query reports the source and projection watermarks it used.

Candidates returned by any optional semantic or graph projection are revalidated against PostgreSQL permission, validity, profile, and canonical-state filters.

## Recursive Scope and Cross-Project Graph

Containment is a canonical forest:

~~~text
organization
  workspace
    project
      group
        component
~~~

Cross-project and secondary membership relationships are ordinary versioned edges. They do not alter containment or access inheritance implicitly.

A project query may:

- traverse all descendants
- aggregate declared state facets
- expand explicit cross-project edges within a budget
- return per-source freshness
- reconstruct an as-of view

## Authority and Promotion

The kernel records authority metadata but does not invent domain authority.

Example external coding profile authority order:

1. approved OpenSpec and GDC contracts
2. Git code at a verified revision
3. tests and runtime observations
4. agent inference

Example Fiction Pack order:

1. author-approved canon
2. current manuscript
3. planning notes
4. agent inference

Promotion is always an event with evidence.

## Storage Boundary

PostgreSQL is the sole canonical storage authority.

The proposed twin-storage-postgres package owns:

- schema migrations
- event and idempotency transactions
- scopes and direct containment
- assertions and versioned relations
- provenance and source revisions
- canonical promotion and retirement
- outbox and projection watermarks
- tag and full-text indexes needed by foundation queries

Initial recursive queries use direct edges, recursive CTEs, and measured closure projections.

Knowledge Twin does not depend on OmniLite crates, daemon, database, or recall.

## Evidence-Backed Dynamic Memory

Knowledge Twin is not organized around one global ontology. Its primary memory
model is immutable source events, exact Evidence Slices, versioned candidate
Referents and Claims, and bounded Working Memory assembled for a task. Multiple
Lenses may interpret the same source differently; those interpretations can be
added, retired, or replaced without rewriting the source or silently becoming
canonical.

Each Lens coverage proof is scoped to an exact Pack version and full
declaration digest and includes zero-output sources. Working Memory requires
callers to select exact Pack/Lens versions, then revalidates Claim evidence and
Referent backing slices against PostgreSQL before applying bounded, visible
result and explanation limits. Multiple batches cannot bypass cumulative Lens
fan-out limits.
One Pack/Lens natural key admits only one Lens-run declaration digest globally
across spaces and profiles. Claims with another digest remain distinguishable
candidate rows but cannot acquire or borrow completeness. Working Memory
recomputes Slice, Referent, Claim, and reserved typed-Fact identities from
their normalized persisted fields rather than trusting stored ID shape.

Domain Packs may still declare typed concepts, predicates, constraints, and
interchange mappings. These are optional vocabulary owned by a profile, not a
universal product schema. Query routing may select several exact Pack/Lens versions
and a bounded evidence-adjudication policy from the question, but model output
remains a disposable task view unless a separate canonical event explicitly
promotes verified information.

## Optional Specialized Semantic Projection

A specialized semantic, ontology, or graph database is not a second authority.

It may be added only after the accepted decision gate proves a workload that PostgreSQL cannot meet. It consumes one-way events or outbox records, reports lag, and can be deleted and rebuilt.

All identities returned from this projection are revalidated against PostgreSQL before the query result is assembled.

## OpenSpec Boundary

OpenSpec is:

- a normative product requirement and acceptance surface
- human-reviewable and Git-versioned
- linked to verified events by a Domain Pack

OpenSpec is not:

- the event ledger
- a current-state database
- a search index
- raw execution history

## Initial Non-Goals

- distributed multi-writer operation
- unbounded automatic canonical schema growth
- a general RDF or OWL reasoner
- vector-first retrieval
- an OmniLite runtime, storage, or source dependency
- two writable database authorities
- selecting an ontology database before a measured decision gate
- silent canonicalization of agent output
- query-time Markdown scanning
- copying external repositories
- a universal state vocabulary for all domains
