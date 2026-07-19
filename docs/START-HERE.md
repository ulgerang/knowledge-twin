# Start Here

This is the mandatory entry point after AGENTS.md.

## Current Project State

Knowledge Twin is at documentation bootstrap. There is no runtime implementation, implementation workspace, database schema, or service process yet.

The active goal is to review and implement the foundation contract without overfitting the kernel to coding or fiction.

## Read Order

1. ../AGENTS.md
2. decisions/0001-new-product-boundary.md
3. decisions/0002-postgresql-storage-authority.md
4. architecture/knowledge-twin.md
5. architecture/domain-pack-protocol.md
6. architecture/query-and-consistency.md
7. initiatives/knowledge-twin-foundation/README.md
8. acceptance/knowledge-twin-foundation.feature.md
9. ../openspec/changes/define-knowledge-twin-foundation/proposal.md
10. ../openspec/changes/define-knowledge-twin-foundation/design.md
11. ../openspec/changes/define-knowledge-twin-foundation/tasks.md

## Preflight

Run from the project root:

~~~powershell
git status --short --branch
openspec list --json
openspec validate define-knowledge-twin-foundation --strict
~~~

If OpenSpec is unavailable, record that limitation and continue reviewing tracked contracts. Do not invent replacement requirements.

## First Implementation Decision

Before creating a workspace manifest or any package:

1. Confirm PostgreSQL schema ownership, migration tooling, and integration-test strategy.
2. Define the canonical tables, transaction boundary, and rebuild contract.
3. Evaluate whether recursive SQL, closure projections, JSONB, and PostgreSQL FTS cover the first vertical slices.
4. Define an ontology-store benchmark and decision gate without adding a second authority.
5. Confirm the implementation language after the PostgreSQL spike.

The provisional direction is a project-owned implementation with PostgreSQL authority. No OmniLite runtime or code dependency is permitted.

## First Vertical Slices

The first implementation must support both fixtures through the same kernel API:

- Coding: request -> design node -> observed change -> verified test -> current and historical query.
- Fiction: character -> scene event -> canon promotion -> supersession or contradiction -> current and historical query.

Do not add vector search until these slices pass with deterministic tag, lexical, and graph retrieval.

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
