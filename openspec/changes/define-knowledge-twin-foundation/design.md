## Context

The product must answer:

- What is entity A's current state?
- How did A change over time and why?
- Which recursive groups, projects, components, and external relations are connected to A?
- What source revision, authority, provenance, and freshness support the answer?
- Can the same kernel serve coding, fiction, and mixed projects without domain leakage?

The initial deployment target is a local single-user or small-team system backed by PostgreSQL. Distributed multi-writer operation is not required.

## Goals

- preserve immutable history and reconstructable current state
- use one canonical storage authority
- support recursive scope and explicit cross-project relations
- keep agent inference visibly non-canonical
- provide deterministic external coding and reference fiction vertical slices
- keep indexes and current views rebuildable
- combine deterministic retrieval lanes without bypassing hard filters
- report freshness and evidence honestly
- keep integrations independent from kernel and storage internals

## Non-Goals

- an OmniLite-compatible runtime or migration
- a general RDF or OWL reasoner
- automatic ontology expansion
- an ontology or graph database as a second authority
- distributed replication
- vector-first retrieval
- a web UI
- autonomous approval
- query-time Markdown scanning
- embedding or replacing GDC or GDC Sentinel

## Decisions

### 1. Independent product-owned core

Knowledge Twin is a new project. It MAY restate useful prior-art ideas as explicit project contracts, but SHALL NOT depend on or copy OmniLite libraries, source trees, schema, daemon behavior, or recall APIs.

### 2. PostgreSQL is the sole canonical authority

Canonical events, idempotency receipts, assertions, relations, provenance, source revisions, lifecycle transitions, and relevant watermarks are owned by PostgreSQL.

No Domain Pack, producer, adapter, ontology store, graph store, or vector store may bypass the kernel transaction and write canonical state directly.

### 3. Structure in the kernel, meaning in Packs

The kernel owns identity, events, state-facet mechanics, scopes, assertions, relations, provenance, projection, and query execution.

Domain Packs own vocabulary, validation, authority, promotion, state semantics, and query policy through the public protocol. Concrete source adapters may live with the producer or in a separate adapter repository.

Desired, observed, verified, draft, and canon are Pack-defined state facets, not mandatory kernel columns.

### 4. Append-only event authority

Events cannot be rewritten. Corrections append retraction, replacement, retirement, or supersession events.

Current state and active graph are projections.

### 5. Canonical containment and explicit association

Containment is a cycle-free forest with one canonical parent.

Secondary membership, dependency, equivalence, and cross-project links are explicit versioned relations. They do not alter containment implicitly.

### 6. Candidate and canonical separation

Agent inference and unreviewed extraction create candidates.

Canonical promotion requires an explicit human approval event or a Pack-declared deterministic verification event accepted by the kernel policy.

### 7. Strong ledger and rebuildable read models

Event append, idempotency, canonical lifecycle, provenance, and outbox behavior use documented PostgreSQL transaction boundaries.

Current views, FTS, graph closure, vector indexes, ontology closure, and aggregates are rebuildable projections with visible watermarks and lag.

### 8. Specialized databases are optional read projections

PostgreSQL recursive queries, closure strategies, JSON data, temporal types, and FTS are evaluated first.

A specialized ontology or graph database may be adopted only after a reproducible workload demonstrates material value. It must ingest one-way from PostgreSQL events or outbox records, accept no canonical writes, expose lag, support full deletion and rebuild, and return only candidates that are revalidated against PostgreSQL.

### 9. Deterministic retrieval first

The foundation implements exact, tag, FTS, and graph lanes using PostgreSQL-backed data.

Vector search, learned reranking, and advanced ontology reasoning are deferred until the external coding and reference fiction vertical slices pass.

### 10. Hard filters and final revalidation bound fusion

Space, permission, scope, time, active status, and namespace constraints run before candidate fusion when the lane supports pushdown.

No retrieval lane can reintroduce a filtered record. Candidates from a secondary projection are revalidated against PostgreSQL before they become results.

### 11. Minimal explanation always, detailed explanation on demand

Every result returns match summary, source, authority, profile, and freshness.

Detailed paths, per-lane ranks, fusion calculations, and conflict lineage are bounded and opt-in.

### 12. OpenSpec and OKF stay outside the query path

Adapters compile or ingest OpenSpec and OKF sources into events and projections.

Runtime queries do not scan Markdown or infer approval from file presence. OpenSpec remains the normative product and acceptance contract, not the event ledger.

## Data Model Direction

The initial conceptual records are:

- Space
- Scope
- Entity
- Event
- Assertion
- Relation
- Provenance
- SourceRevision
- ProjectionWatermark
- IdempotencyReceipt
- OutboxRecord

Exact PostgreSQL schemas are Phase 1 outputs and require tests for transaction atomicity, replay, cycles, promotion, retirement, and as-of reconstruction.

## Integration Direction

External producers submit versioned envelopes containing producer identity, contract version, source revision, payload version, idempotency, provenance, and namespaced domain data.

GDC and GDC Sentinel remain independent. A concrete coding adapter belongs in a producer repository or a separate adapter repository. Knowledge Twin owns only the public protocol, compatibility checks, and representative external coding fixtures.

## Query Direction

The planner:

1. parses structured or Pack vocabulary
2. resolves permissions, scope, time, and active-state hard filters
3. applies bounded Pack type expansion
4. runs configured deterministic candidate lanes
5. fuses ranks with a versioned policy
6. revalidates candidates against PostgreSQL authority
7. applies authority, freshness, canonical status, and derivation policy
8. returns bounded evidence and watermarks

## Risks and Mitigations

### The kernel becomes a universal database

Mitigation: enforce non-goals and require two-domain evidence before adding abstractions.

### A secondary store becomes a second authority

Mitigation: one-way outbox ingestion, no canonical-write credentials or API, visible lag, deletion/rebuild tests, and PostgreSQL result revalidation.

### External product coupling leaks into the kernel

Mitigation: public versioned envelopes, producer-owned adapters, compatibility fixtures, and no direct database or package dependency.

### Candidate data appears canonical

Mitigation: separate lifecycle types, canonical-only defaults for authority queries, and explicit promotion events.

### Scope or graph expansion becomes unbounded

Mitigation: cycle checks, canonical parent, explicit edges, depth and node budgets.

### Freshness is overstated

Mitigation: source and projection watermark sets, fast/fresh/as-of modes, and explicit reconciliation failure.

### Multi-profile identities collide

Mitigation: mandatory namespaces and explicit bridge relations.

### Explanation cost grows without bound

Mitigation: minimal default evidence and bounded detailed mode.

## Migration Direction

There is no in-place migration and no OmniLite compatibility requirement in the foundation.

Future imports from any prior system use the same external producer protocol:

1. read-only source audit
2. deterministic event-envelope conversion
3. candidate or explicitly authorized canonical classification
4. shadow projection and comparison report
5. explicit cutover approval if a cutover exists

Raw OKF, OpenSpec, or other Markdown is not automatically canonical.

## Open Questions

- Which implementation language, PostgreSQL driver, migration tool, and test harness best satisfy Windows and CI requirements?
- What minimum access-control model is required for cross-project fixtures?
- Which source-revision form is canonical for non-Git fiction data?
- What measured latency, traversal, or reasoning threshold justifies a specialized ontology or graph read projection?
- What evidence threshold justifies vector search?
