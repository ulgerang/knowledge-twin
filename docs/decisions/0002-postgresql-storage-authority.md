# Decision 0002 - PostgreSQL Is the Canonical Storage Authority

Status: Accepted

Date: 2026-07-17

## Context

Knowledge Twin requires:

- append-only event commits and idempotency
- temporal assertions and versioned relations
- recursive scopes and cross-project edges
- provenance and source revisions
- projection watermarks and rebuild
- tags, lexical retrieval, and later vector or ontology projections

Using an existing OmniLite database was rejected. SQLite is also not the preferred foundation for the expected multi-project, background-worker, recursive-query, and future service workload.

An ontology-specialized database may offer stronger semantic traversal or standards support, but using it as a second writable authority would split event history, canonical promotion, validity, and permissions.

## Decision

PostgreSQL is the initial and sole canonical storage authority.

The project owns:

- schema and migrations
- event and idempotency transactions
- scopes and direct containment
- assertions and relation validity
- provenance and source revisions
- canonical promotion and retirement
- projection watermarks

The first implementation evaluates PostgreSQL recursive CTEs, closure projections, JSONB, range or validity columns, indexes, and full-text search before adding another database.

A specialized ontology or graph database may be introduced only as a read projection when a measured workload proves PostgreSQL insufficient.

That projection:

- receives one-way updates from PostgreSQL events or an outbox
- cannot accept canonical writes
- reports its source watermark and lag
- is disposable and fully rebuildable
- returns candidate identities that are revalidated against PostgreSQL permissions, validity, and canonical state

## Consequences

Positive:

- one transaction and one authority govern history and canonical state
- recursive scope and temporal queries start with standard SQL
- migrations, backup, restore, and operational tooling are explicit
- optional ontology technology can be evaluated without locking the kernel

Costs:

- the project must design and test its own schema
- PostgreSQL becomes a required service for runtime and integration tests
- semantic graph workloads may later require a projection
- local zero-service operation is not a foundation goal

## Ontology Store Decision Gate

Do not select a product by preference alone.

The evaluation must define:

- queries PostgreSQL cannot meet within the accepted latency or complexity budget
- required ontology features such as typed inference, constraints, SPARQL, or standards interchange
- rebuild time and storage cost
- projection lag and failure behavior
- license, deployment, backup, and Windows development requirements
- how every returned identity is revalidated against PostgreSQL

Adopt a specialized store only if the benchmark and operational review pass.

## GDC and Sentinel Boundary

GDC and GDC Sentinel remain separate.

- They do not share the Knowledge Twin database.
- They do not write PostgreSQL tables directly.
- A future integration uses the public event and query protocol.
- Adapter implementation belongs in the GDC/Sentinel repository or a separate adapter project.

## Rejected Alternatives

### OmniLite storage or code dependency

Rejected by explicit product direction.

### SQLite as the canonical service database

Rejected as the initial target because PostgreSQL better matches the expected service, concurrency, recursive query, indexing, and operational requirements.

### Ontology database as the first and only authority

Deferred because the event, temporal, permission, idempotency, and operational contracts must be proven first. It may become a projection after evidence.

### PostgreSQL and ontology database as equal authorities

Rejected because dual writes would make canonical truth and replay ambiguous.

## Revisit Conditions

Revisit when:

- measured PostgreSQL workloads fail an accepted requirement
- an ontology store projection passes its decision gate
- deployment constraints make PostgreSQL infeasible
- the user changes the single-authority decision
