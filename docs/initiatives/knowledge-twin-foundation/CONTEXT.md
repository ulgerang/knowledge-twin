# Context

## Current Behaviour

- The repository has an implemented Rust foundation and PostgreSQL 17 runtime
  authority. PostgreSQL is provided externally or by isolated testcontainers;
  no repository-local database file is an authority.
- OmniLiteDB demonstrates useful prior-art concepts, but no OmniLite library, daemon, schema, or source code is part of this product.
- GDC and GDC Sentinel expose useful coding evidence, but remain separate products.
- Decisions 0001–0004 establish the product boundary, PostgreSQL authority,
  Rust/SQLx stack, and specialized-projection benchmark outcome.

## Problems To Solve

- Current state and historical state are often mixed in documents or chat.
- Agent inference can be mistaken for approved or verified truth.
- Project, group, component, and cross-project relations need recursive queries.
- Graph, tags, lexical text, embeddings, ontology, OKF, time, authority, and provenance need one bounded query contract.
- Coding and fiction require different meanings without separate canonical databases or a domain-specific kernel.
- Background synchronization must report what source and projection revision is actually current.

## Accepted Direction

- Build a new, project-owned product and implementation.
- Restate useful prior-art ideas as Knowledge Twin contracts; do not depend on or copy OmniLite.
- Use PostgreSQL as the only canonical event, assertion, relation, provenance, and watermark authority.
- Treat every secondary index, including a future ontology or graph database, as a rebuildable read projection.
- Keep the kernel structural and domain-neutral.
- Put domain vocabulary and policy in Domain Packs using a public protocol.
- Keep GDC and GDC Sentinel outside this repository and integrate only through versioned event/query contracts.
- Keep OpenSpec as normative product intent and acceptance, not runtime history.
- Start with deterministic event, scope, relation, PostgreSQL FTS, and graph behavior.
- Defer vector search and a specialized ontology store until measured workloads justify them.

## Constraints

- Events are immutable.
- Canonical writes and idempotency receipts commit atomically in PostgreSQL.
- Projections are rebuildable from canonical events.
- No secondary store may accept canonical writes or become an independent authority.
- Candidate and canonical data remain distinct.
- Containment cannot cycle.
- Cross-project relations require explicit provenance and access checks.
- Runtime queries cannot scan Markdown.
- External projection candidates must be revalidated against PostgreSQL permissions, validity, and canonical status.
- Detailed explanation is bounded and optional; minimal evidence is always returned.
- A query cannot claim freshness without source and projection watermarks.

## Relevant Paths

Existing project paths:

- AGENTS.md: governing workflow and invariants
- docs/START-HERE.md: mandatory intake and continuation contract
- docs/decisions/0001-new-product-boundary.md: product boundary
- docs/decisions/0002-postgresql-storage-authority.md: storage authority
- docs/architecture/: architecture contracts
- docs/acceptance/knowledge-twin-foundation.feature.md: observable scenarios
- openspec/changes/define-knowledge-twin-foundation/: active normative change

Proposed implementation paths:

- crates/twin-core/
- crates/twin-query/
- crates/twin-storage-postgres/
- crates/twin-domain-sdk/
- apps/twin-api/
- examples/domain-packs/fiction/
- tests/fixtures/

## Terms

- Knowledge Twin: queryable current state, history, relations, and evidence for a changing domain
- Event ledger: append-only PostgreSQL authority for changes learned by the kernel
- Projection: rebuildable current or indexed view derived from canonical events
- State facet: Pack-defined state dimension such as verification or canon
- Candidate assertion: inferred or unapproved claim
- Canonical assertion: explicitly promoted or deterministically verified claim
- Scope: recursive container with one canonical parent
- Domain Pack: versioned domain vocabulary, constraints, authority policy, and query policy using the public protocol
- Watermark: source and projection revision used by a result

## Assumptions To Verify

- The implementation language, PostgreSQL driver, migration tool, and integration-test strategy are suitable on Windows and CI.
- PostgreSQL recursive queries, closure projections, JSONB, range types, and FTS meet the first vertical-slice workloads.
- The public event/query protocol can represent coding and fiction without a universal state vocabulary.
- GDC and GDC Sentinel can publish through an external adapter without changing Knowledge Twin core semantics.
- A specialized ontology or graph read projection adds enough measured value to justify its operational cost.
