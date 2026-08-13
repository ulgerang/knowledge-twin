# AGENTS.md - Knowledge Twin Agent Guide

This file is the governing entry contract for AI coding agents working in this project.

## 1. Project Purpose

Knowledge Twin is a domain-neutral temporal knowledge system for:

- immutable events and reconstructable entity state
- recursive organization, workspace, project, group, and component scopes
- versioned relations across scopes and projects
- provenance, source revisions, authority, and freshness
- explainable hybrid retrieval over tags, lexical text, graph paths, embeddings, declared typed constraints, and task-scoped candidate interpretations
- optional domain packs for coding, fiction, and mixed projects

The project is a new product boundary. It does not depend on OmniLiteDB libraries, daemon, storage, or recall. Useful ideas must be restated as project-owned contracts and implemented here without copying a source tree. GDC-specific meaning also remains outside the kernel.

## 2. Mandatory Read Order

Before planning or implementation:

1. Read this file completely.
2. Read docs/START-HERE.md.
3. Read docs/decisions/0001-new-product-boundary.md.
4. Read docs/decisions/0002-postgresql-storage-authority.md.
5. Read the active OpenSpec change and its tasks.
6. Read the relevant architecture document.
7. Read docs/acceptance/knowledge-twin-foundation.feature.md.
8. Inspect existing code and tests if they exist.

The repository contains implemented Rust code through Phase 4. All paths referenced below are implemented unless explicitly marked as deferred or proposed.

## 3. Authority Order

When sources disagree, use this order:

1. The user's explicit current instruction.
2. Active OpenSpec requirements and accepted decisions.
3. BDD acceptance scenarios under docs/acceptance/.
4. Accepted decision records under docs/decisions/.
5. Architecture and initiative documents.
6. Implemented code and tests, interpreted as observed evidence.
7. External repository behavior, after verifying the exact revision.
8. Agent inference or recalled memory.

OpenSpec describes approved product intent and acceptance. It is not the runtime event history.

## 4. Core Invariants

All implementations must preserve these invariants:

1. Events are append-only. Corrections use retraction, replacement, or supersession events.
2. Current state is a rebuildable projection, not hidden authority.
3. Candidate assertions and canonical assertions are visibly distinct.
4. Agent inference cannot become canonical without an explicit promotion or deterministic verification event.
5. Containment is recursive and cycle-free. A scope has one canonical parent; additional memberships are ordinary versioned relations.
6. Cross-project relations are explicit, versioned, provenance-bound, and permission-checked.
7. Every canonical assertion records a source, source revision, authority method, and freshness information.
8. Search indexes are rebuildable projections. FTS, vector, graph closure, and tag indexes are not authority.
9. OKF is an import, export, and human-review surface. Runtime queries must not scan Markdown files.
10. Domain meaning belongs in Domain Packs. The kernel stores structure and executes declared constraints.
11. Profile namespaces are mandatory. Mixed coding and fiction profiles must not collide.
12. Detailed explanation may be opt-in, but every result must expose minimal match, source, authority, and freshness metadata.
13. PostgreSQL is the canonical event, assertion, relation, provenance, and watermark authority.
14. A specialized ontology or graph database is a disposable read projection. It cannot accept canonical writes or become a second authority.
15. Candidates returned by any external projection must be revalidated against PostgreSQL hard filters and active validity before use.

## 5. External Repository Boundaries

The following repositories are external prior art or optional integration products:

- D:/works/26/omnilitedb
- D:/git/26/gdc
- D:/works/26/gdc-sentinel

Rules:

- Treat their tracked contracts and current code as external authority for their own behavior.
- Verify their Git revision and dirty state before relying on exact behavior.
- Do not edit those repositories from a Knowledge Twin task unless the user explicitly expands scope.
- Do not copy their source trees into this repository.
- Do not add an OmniLite package, crate, daemon, database, or recall dependency.
- OmniLite may be cited as prior art only after reopening the relevant tracked source.
- GDC and GDC Sentinel integrate only through an external versioned API, event, or machine contract.
- GDC and Sentinel adapters belong in their own repositories or a separately authorized adapter project.

## 6. OpenSpec Workflow

Before changing behavior:

- Run openspec list --json.
- Read the active change proposal, design, specs, and tasks.
- Add or revise a change when behavior, API, architecture, authority, or acceptance changes.
- Use SHALL or MUST in normative requirements.
- Validate touched changes strictly before completion.

Do not update OpenSpec for raw logs, timestamps, generated projections, or routine status history.

## 7. BDD Acceptance Workflow

Treat docs/acceptance/**/*.feature.md as implementation contracts.

- Given defines scope, source revisions, fixtures, and initial authority.
- When defines an ingest, transition, reconciliation, or query action.
- Then defines observable state, history, graph, freshness, or explanation.

Executable Cucumber is not required unless later adopted explicitly. Map each scenario to the repository's actual test approach.

Before completion:

1. Restate the scenarios implemented.
2. Map each scenario to test or runtime evidence.
3. Verify the evidence directly.
4. Update the scenario when behavior intentionally changes.

## 8. Implementation Workflow

Use the smallest change that satisfies the active contract.

1. Confirm the current Git status and preserve unrelated work.
2. Inspect the exact files and external APIs involved.
3. Write or update tests before or with implementation.
4. Implement one bounded vertical slice.
5. Run focused tests, then workspace validation.
6. Update OpenSpec and architecture only when behavior or decisions changed.
7. Record remaining risks and freshness limitations.

If Phase 1 selects Rust, use these commands after the workspace exists:

~~~powershell
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
~~~

If Phase 1 selects another language, record and use the equivalent format, test, lint, migration, and PostgreSQL integration commands instead.

Current documentation command:

~~~powershell
openspec validate define-knowledge-twin-foundation --strict
~~~

## 9. Tool Selection

- Use OpenSpec for intended behavior and acceptance.
- Keep GDC and GDC Sentinel out of the Knowledge Twin runtime. If this repository later opts into GDC as development tooling, it remains a separate tool and requires its own explicit contract.
- Use Graphify only for unfamiliar or significant architecture, or when explicitly requested.
- Prefer deterministic tests and runtime evidence over graph or documentation checks.
- Do not add a vector engine, ontology database, ontology reasoner, distributed system, or plugin runtime before the foundation acceptance contract and measured storage gate require it.

## 10. Proposed Package Rule

Paths in planning documents are proposals until created by an accepted task.

When creating the initial workspace:

- keep twin-core free of coding and fiction vocabulary
- put canonical persistence and migrations behind twin-storage-postgres
- put the public event and query protocol in twin-domain-sdk
- keep GDC and Sentinel adapters outside this repository
- put any repository-local reference Pack under examples/domain-packs/
- keep query lane implementations replaceable

## 11. Completion Criteria

Work is complete only when:

- the active OpenSpec requirements are satisfied
- relevant BDD scenarios have direct evidence
- current and historical state remain distinguishable
- provenance and freshness are observable
- projections can be rebuilt from authority data
- PostgreSQL remains the only canonical data authority
- any ontology or graph projection can be discarded and rebuilt from PostgreSQL
- no cross-scope or cross-profile leakage is introduced
- documentation matches implemented behavior
- remaining assumptions and limitations are explicit

## 12. Stop Rules

Stop and report rather than guessing when:

- an external repository revision or contract cannot be verified
- a change would make candidate data canonical implicitly
- a scope cycle or namespace collision is possible
- a query cannot report its freshness boundary
- a design would create two writable authorities
- a specialized ontology store cannot be rebuilt from PostgreSQL watermarks
- implementation would require editing another repository without user authorization
- current dirty work cannot be separated from the requested change
