# Plan

## Direction

Build a small event-sourced kernel with PostgreSQL as the sole canonical authority. Treat current state, graph closure, FTS, and any future vector, ontology, or graph index as derived projections. Prove canonical transactions and rebuild behavior before broadening packages.

Use two independent domain integrations as the architectural test. An external coding adapter must map request, design, code, test, and verification evidence through the public protocol without embedding GDC or GDC Sentinel. A reference fiction pack must map character, scene, story event, canon, contradiction, and supersession. A mixed fixture connects both through explicit namespaced relations.

Add hybrid retrieval only after deterministic history and graph queries pass. Evaluate a specialized ontology or graph database only through a benchmark and decision gate; it cannot become a second source of truth.

## In Scope

- stable identity and idempotent PostgreSQL event append
- temporal state and assertion lifecycle
- recursive canonical scope containment
- versioned cross-scope relations
- provenance, authority, source revision, and freshness
- rebuildable projections, transactional outbox, and watermarks
- Domain Pack registration and namespace isolation through a public SDK or protocol
- external coding fixture and reference fiction vertical slice
- PostgreSQL tag, FTS, and graph query lanes
- deterministic fusion and minimal explanation
- benchmark criteria for an optional ontology or graph read projection

## Out Of Scope

- OmniLite runtime, schema, source, daemon, or recall integration
- embedding GDC or GDC Sentinel packages in this repository
- direct access to GDC or Sentinel databases
- distributed multi-authority replication
- general RDF or OWL compatibility
- automatic ontology expansion
- learned reranking
- vector search in the first three phases
- autonomous canonicalization of agent output
- query-time OKF or OpenSpec scanning
- a web UI
- editing external repositories

## Implemented and Deferred Code Boundaries

Phase 1 created:

- a root workspace manifest after the implementation-language decision
- crates/twin-core/: event, scope, relation, projection, and provenance APIs
- crates/twin-storage-postgres/: schema, migrations, transactions, and projection persistence
- crate-local deterministic integration fixtures

Phase 2 created:

- crates/twin-domain-sdk/: versioned event, pack, and query contracts
- examples/domain-packs/coding-external/: external request-to-verification envelopes

Phase 3 created:

- examples/domain-packs/fiction/: reference fiction manifest and policy
- PostgreSQL integration evidence for fiction and the mixed bridge

Phase 4 created:

- crates/twin-query/: planner, lane protocol, fusion, and explanation
- crate tests with deterministic retrieval expectations
- benchmark artifacts for a possible ontology or graph read projection

Rust and the implemented paths above are established by Decision 0003 and the
active OpenSpec tasks. `apps/twin-api/` remains deferred; it was not required
for foundation acceptance.

## Delivery Order

1. Phase 1 - prove PostgreSQL authority, transactions, and the kernel event model.
2. Phase 2 - prove the public Domain Pack protocol with external coding envelopes.
3. Phase 3 - prove the reference Fiction Pack and mixed-profile identity.
4. Phase 4 - add bounded hybrid retrieval and freshness modes.
5. Decide whether a specialized ontology, graph, or vector projection is justified by measured evidence.

## Decision Gates

### Gate 1 - PostgreSQL foundation

Choose the implementation language, PostgreSQL driver, migration approach, and test harness. Prove atomic append, idempotency, replay, recursive scope queries, and projection rebuild before accepting the storage layer.

### Gate 2 - Domain neutrality

Reject the shared kernel abstraction if external coding data and fiction data require incompatible event, identity, or relation semantics.

### Gate 3 - Query readiness

Do not add vector search or an ontology store until current, historical, recursive graph, and PostgreSQL FTS queries are correct, bounded, and explainable.

### Gate 4 - Specialized projection

Adopt an ontology or graph database only if a reproducible workload shows material value over PostgreSQL and the design proves one-way ingestion, visible lag, deletion/rebuild, and PostgreSQL revalidation. Otherwise remain PostgreSQL-only.
