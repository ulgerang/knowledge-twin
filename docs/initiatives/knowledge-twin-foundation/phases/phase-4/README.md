# Phase 4 - Hybrid Query and Freshness

Status: Draft

Depends on: Phase 3

## Goal

Add bounded deterministic query fusion, freshness modes, and explainable evidence over PostgreSQL-backed coding and fiction projections.

## Scope

- PostgreSQL tag, exact, FTS, and graph lanes
- hard filter ordering
- deterministic rank fusion
- fast, fresh, and as-of modes
- minimal and detailed explanation
- query budgets
- measured decision gate for an optional ontology or graph read projection

## Related Documents

- CONTEXT.md
- TASKS.md
- ACCEPTANCE.md

## Proposed Code

- crates/twin-query/
- tests/fixtures/query/
