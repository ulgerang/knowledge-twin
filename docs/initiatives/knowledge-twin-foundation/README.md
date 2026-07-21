# Knowledge Twin Foundation

Status: Foundation implemented and validated

Owner: Unassigned

Area: Kernel, PostgreSQL authority, Domain Packs, query, and provenance

## Goal

Deliver a small, rebuildable temporal knowledge kernel and prove that coding and fiction data can use the same event, scope, relation, provenance, and query contracts without domain leakage.

## Scope

- PostgreSQL-backed append-only events and temporal state projections
- recursive scopes and versioned cross-scope relations
- candidate and canonical assertion lifecycle
- source revision, authority, provenance, and freshness
- public Domain Pack and external adapter protocol
- external coding integration and a reference Fiction Domain Pack
- deterministic tag, lexical, and graph retrieval
- minimal result explanation
- a measured decision gate for an optional ontology or graph read projection

## Related Existing Systems

- `D:/works/26/omnilitedb`: prior-art concepts only; not a dependency or storage engine
- `D:/git/26/gdc`: separate coding structure producer
- `D:/works/26/gdc-sentinel`: separate coding event producer and reconciler

These repositories remain independent. Knowledge Twin accepts versioned events and queries through public contracts; it neither embeds their packages nor reads their databases.

## Documents

- CONTEXT.md
- PLAN.md
- TASKS.md
- ACCEPTANCE.md
- phases/phase-1/
- phases/phase-2/
- phases/phase-3/
- phases/phase-4/
- ../../acceptance/knowledge-twin-foundation.feature.md
- ../../../openspec/changes/define-knowledge-twin-foundation/

## Current Status

Decisions 0001–0004 record the product boundary, PostgreSQL authority,
implementation stack, and specialized-projection benchmark. Phases 1–4 are
implemented. Completion evidence is mapped under `docs/acceptance/`; the
active OpenSpec task list is the authoritative completion checklist.
