# Start Here

This is the mandatory entry point after AGENTS.md.

## Current Project State

Knowledge Twin has an implemented Rust 2024 foundation: a domain-neutral
kernel, PostgreSQL 17 authority layer, public Domain Pack SDK, coding and
fiction reference fixtures, and deterministic hybrid query execution. A
loopback-only API is installed on this host with an isolated PostgreSQL 17
container; there is no externally exposed API or specialized ontology, graph,
or vector database. The current source adds atomic batch ingest, any-term FTS,
query timing, disposable Evidence Slice/Referent/Claim and Lens-coverage
projections, typed-fact compatibility, bounded read-only Working Memory,
restricted candidate-projection endpoints, an experimental exact semantic
lane, and a streaming/resumable LongMemEval retrieval runner. Deployment of a
changed binary remains a separate operational action.

The foundation and local service installation have direct evidence. The
10k/20k PostgreSQL decision workload missed its latency targets, so performance
optimization, production source reconcilers, external authentication, and any
comparative specialized-projection evaluation remain explicit follow-up. The
semantic adoption gate is also open: completed 500-question comparisons remain
below the required four-metric threshold, and full build/resume/storage/query
measurements have not been recorded.

## Read Order

1. ../AGENTS.md
2. decisions/0001-new-product-boundary.md
3. decisions/0002-postgresql-storage-authority.md
4. architecture/knowledge-twin.md
5. architecture/domain-pack-protocol.md
6. architecture/query-and-consistency.md
7. architecture/longmemeval-obligation-reranker-next-steps.md (when continuing
   the experimental LongMemEval reranker)
8. decisions/0003-rust-postgresql-implementation-stack.md
9. architecture/postgresql-implementation.md
10. initiatives/knowledge-twin-foundation/README.md
11. acceptance/knowledge-twin-foundation.feature.md
12. ../openspec/changes/define-knowledge-twin-foundation/proposal.md
13. ../openspec/changes/define-knowledge-twin-foundation/design.md
14. ../openspec/changes/define-knowledge-twin-foundation/tasks.md
15. ../openspec/changes/install-knowledge-twin-service/
16. ../deploy/OPERATIONS.md

## Preflight

Run from the project root:

~~~powershell
git status --short --branch
openspec list --json
openspec validate define-knowledge-twin-foundation --strict
~~~

If OpenSpec is unavailable, record that limitation and continue reviewing tracked contracts. Do not invent replacement requirements.

## Implemented Foundation Decision

The foundation established:

1. PostgreSQL schema ownership, SQLx migration tooling, and isolated integration tests.
2. Canonical tables, the atomic append boundary, and deterministic projection rebuild.
3. PostgreSQL recursive SQL, JSONB, and FTS primitives for the foundation fixtures.
4. Rust domain types with no coding or fiction vocabulary in `twin-core`.
5. Public protocol ingestion for coding and fiction fixtures without direct
   producer storage access.
6. Exact, tag, FTS, graph, Fast, Fresh, and AsOf query behavior with visible
   budgets, evidence, and watermarks.

The ontology-store decision gate is recorded in Decision 0004. PostgreSQL
missed the declared latency targets, but no second authority was added because
no candidate has passed the comparative and operational safety gate.

Decision 0003 selects Rust, SQLx, and PostgreSQL 17 for the project-owned
implementation. No OmniLite runtime or code dependency is permitted.

## Implemented Vertical Slices

Both fixtures run through the same kernel and public storage API:

- Coding: request -> design node -> observed change -> verified test -> current and historical query.
- Fiction: character -> scene event -> canon promotion -> supersession or contradiction -> current and historical query.

Vector search remains deferred; the slices pass deterministic tag, lexical,
and graph correctness tests.

GDC and GDC Sentinel remain separate. The coding fixture uses the public Domain Pack protocol expected from an external adapter; it does not create a GDC package in this repository.

## Continuation Handoff

When ending work, leave:

- active OpenSpec change and completed task checkboxes
- exact Git revision and dirty state
- commands run and their results
- proposed paths that became real
- unresolved decisions and stop conditions
- fixture and evidence paths

Never describe a proposed package as implemented.
