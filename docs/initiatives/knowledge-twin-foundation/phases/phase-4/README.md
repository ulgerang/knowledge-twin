# Phase 4 - Hybrid Query and Freshness

Status: Implemented; PostgreSQL performance target missed and recorded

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

## Implemented Code and Evidence

- crates/twin-query/
- crates/twin-storage-postgres/src/hybrid.rs
- crates/twin-storage-postgres/src/hybrid_asof.rs
- crates/twin-storage-postgres/tests/hybrid_exact.rs
- crates/twin-storage-postgres/tests/bench_hybrid.rs
- docs/decisions/0004-specialized-projection-benchmark.md
