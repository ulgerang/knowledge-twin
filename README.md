# Knowledge Twin

Status: Documentation bootstrap

Knowledge Twin is a proposed domain-neutral, queryable digital twin for entities, state transitions, recursive scopes, versioned relationships, and provenance-backed retrieval.

## Product Boundary

This is a new product boundary. It is not a fork of OmniLiteDB, GDC, or GDC Sentinel.

- OmniLiteDB is prior art only. Knowledge Twin does not depend on its crates, daemon, database, or recall workflow.
- PostgreSQL is the initial canonical storage authority.
- A specialized ontology or graph database may be added only as a rebuildable read projection after a measured decision gate.
- GDC and GDC Sentinel remain separate products and may integrate as external clients.
- OpenSpec remains the normative product and acceptance contract.

See docs/decisions/0001-new-product-boundary.md and docs/decisions/0002-postgresql-storage-authority.md.

## Current State

Only contracts and implementation guidance exist. No runtime code, database schema, API, or package layout has been implemented yet. Paths under Proposed Code Layout are proposals, not existing modules.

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

## Proposed Code Layout

The initial implementation plan proposes, but does not yet create:

- crates/twin-core/: identity, events, temporal state, relations, and provenance
- crates/twin-query/: query planning, candidate fusion, and explanation
- crates/twin-storage-postgres/: project-owned schema, migrations, and PostgreSQL repository
- crates/twin-domain-sdk/: versioned client and Domain Pack protocol
- apps/twin-api/: API, workers, projection rebuild, and background reconciliation
- examples/domain-packs/fiction/: reference character, scene, timeline, canon, and continuity adapter
- tests/fixtures/: coding, fiction, and mixed-domain golden fixtures

Rust remains a provisional implementation language, not an accepted storage dependency decision. Phase 1 must confirm the language, PostgreSQL driver, migration tooling, and test strategy before creating the workspace.

## Immediate Command

After Git and OpenSpec are available:

~~~powershell
git status --short --branch
openspec list --json
openspec validate define-knowledge-twin-foundation --strict
~~~

Do not create runtime packages until the active OpenSpec change, PostgreSQL authority decision, and acceptance scenarios have been reviewed.
