# Knowledge Twin

Status: Foundation complete; loopback service installed and validated

Knowledge Twin is a domain-neutral, queryable digital twin for entities, state transitions, recursive scopes, versioned relationships, and provenance-backed retrieval.

## Product Boundary

This is a new product boundary. It is not a fork of OmniLiteDB, GDC, or GDC Sentinel.

- OmniLiteDB is prior art only. Knowledge Twin does not depend on its crates, daemon, database, or recall workflow.
- PostgreSQL is the initial canonical storage authority.
- A specialized ontology or graph database may be added only as a rebuildable read projection after a measured decision gate.
- GDC and GDC Sentinel remain separate products and may integrate as external clients.
- OpenSpec remains the normative product and acceptance contract.

See docs/decisions/0001-new-product-boundary.md and docs/decisions/0002-postgresql-storage-authority.md.

## Current State

The Rust 2024 workspace implements the domain-neutral kernel, PostgreSQL 17
canonical store, public Domain Pack SDK, and structured hybrid-query protocol.
Checked-in coding and fiction Packs pass through the same public append API and
prove historical state, recursive containment, assertion lifecycle,
cross-profile isolation, and explicit provenance-bound bridge relations.

PostgreSQL executes exact, tag, FTS, and bounded graph lanes with deterministic
fusion, explanations, permission-first hard filters, final canonical
revalidation, and Fast, Fresh, and AsOf consistency outcomes. A loopback-only
HTTP API now exposes health, event append, and structured hybrid-query routes;
it is installed on this host with a dedicated PostgreSQL 17 container managed
by systemd. The source API also supports bounded atomic event batches,
any-term natural-language FTS, secret-safe query timing, restricted candidate
projection ingress, and bounded read-only Working Memory. Disposable Evidence
Slices, Referents, Claims, Lens coverage, typed-fact compatibility, and an
experimental exact semantic lane are implemented without adding a canonical
write path. The LongMemEval runner streams large datasets, resumes flushed
JSONL output, and includes opt-in candidate-Claim and adaptive evidence
experiments. Approximate or external vector retrieval and specialized
ontology/graph stores remain deferred. The 10k-entity/20k-relation decision
benchmark missed its latency targets; see
`docs/decisions/0004-specialized-projection-benchmark.md`. Deploying these
source changes to the installed service remains a separate operational action.

## Start Here

Read in this order:

1. AGENTS.md
2. docs/START-HERE.md
3. docs/decisions/0001-new-product-boundary.md
4. docs/decisions/0002-postgresql-storage-authority.md
5. docs/architecture/knowledge-twin.md
6. docs/architecture/domain-pack-protocol.md
7. docs/architecture/query-and-consistency.md
8. docs/initiatives/knowledge-twin-foundation/README.md
9. openspec/changes/define-knowledge-twin-foundation/

## Code Layout

Implemented:

- crates/twin-core/: identity, events, temporal state, relations, and provenance
- crates/twin-storage-postgres/: project-owned schema, migrations, and PostgreSQL repository
- crates/twin-domain-sdk/: versioned Domain Pack event, query, namespace,
  authority, migration, and compatibility contracts
- crates/twin-query/: storage-independent query envelopes, validation,
  deterministic fusion, explanations, budgets, and consistency outcomes
- apps/twin-api/: loopback health, canonical append, and hybrid-query HTTP API
- deploy/: idempotent systemd/PostgreSQL 17 installation and operations guide
- examples/domain-packs/: coding-external and fiction reference fixtures
- crates/twin-storage-postgres/tests/: PostgreSQL integration, coding, fiction,
  mixed-profile, hybrid-query, and ignored benchmark evidence

Deferred rather than required for current acceptance:

- production source reconciliation workers
- automatic or learned Lens routing, schema induction, and Referent resolution
- adoption of the experimental semantic policy until its complete quality and
  operational gates pass
- approximate/external vector, ontology-reasoning, and specialized graph read
  projections

Decision 0003 selects Rust 2024, SQLx 0.8.6, PostgreSQL 17, versioned SQL
migrations, and isolated PostgreSQL integration tests. BDD evidence is mapped
in `docs/acceptance/knowledge-twin-foundation-evidence.md`.

## Validation Commands

After Git and OpenSpec are available:

~~~powershell
git status --short --branch
openspec list --json
openspec validate define-knowledge-twin-foundation --strict
openspec validate install-knowledge-twin-service --strict
openspec validate improve-longmemeval-readiness --strict
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
~~~

Installed operation and trust-boundary instructions are in
`deploy/OPERATIONS.md`. The API is intentionally reachable only from this host
at `http://127.0.0.1:8787`.
