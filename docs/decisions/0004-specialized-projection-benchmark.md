# Decision 0004: Specialized Projection Benchmark (Phase 4.7)

**Date:** 2026-07-20
**Status:** PostgreSQL target missed; specialized stores remain deferred pending a comparative gate

## Decision

The foundation does not adopt an ontology, graph, or vector database. The
representative PostgreSQL workload missed every declared latency target, so
PostgreSQL query optimization and a comparative specialized-projection
evaluation are now justified follow-up work. Adoption is still prohibited
until a candidate also passes the operational parts of Decision 0002:
one-way PostgreSQL-derived ingestion, visible lag, full deletion and rebuild,
no canonical-write path, and PostgreSQL revalidation of every returned ID.

This is an adopt-or-defer decision, not a claim that PostgreSQL met the gate.
The result is foundation evidence and is not production capacity proof.

## Declared Workload and Targets

The ignored integration benchmark seeds deterministic canonical event rows and
their rebuildable PostgreSQL projections, runs `ANALYZE`, warms each request
three times, and then measures the real `execute_fast_hybrid_query` path. Every
request includes the `bench:status = active` Pack-owned type constraint and the
normal permission, validity, watermark, and canonical-event revalidation.

| Workload | Request | p95 target |
|---|---|---:|
| Exact | Three active entity IDs | <100 ms |
| Tag | Active status facet | <200 ms |
| FTS | `entity active` | <200 ms |
| Graph | Active start entity, bounded depth 3 | <500 ms |
| Combined | Exact, tag, FTS, and graph with deterministic fusion | <500 ms |

The targets are foundation interactive-query budgets, declared in the
benchmark before the representative run. The executor also enforces its normal
5-second request budget; a timeout is a failed result rather than a discarded
sample.

## Measured Environment

- PostgreSQL 17 using the unmodified `postgres:17-alpine` testcontainer
- 10,000 entities, 20,000 active relations, one recursive root scope, one
  profile namespace
- three warmups and five measured iterations per lane
- default PostgreSQL container configuration; `ANALYZE` after seeding
- Rust test profile on the shared development host

Command:

```bash
BENCH_ENTITIES=10000 BENCH_RELATIONS=20000 BENCH_ITERATIONS=5 \
  cargo test -p twin-storage-postgres --test bench_hybrid -- --ignored --nocapture
```

## Results

| Workload | p50 | p95 | Target | Result |
|---|---:|---:|---:|---|
| Exact (3 IDs) | 2,792.0 ms | 3,186.7 ms | <100 ms | FAIL |
| Tag (active) | 4,213.8 ms | 5,199.8 ms | <200 ms | FAIL |
| FTS (`entity active`) | — | — | <200 ms | FAIL: 5 s warmup timeout |
| Graph depth 3 | 3,905.1 ms | 4,178.4 ms | <500 ms | FAIL |
| Combined four-lane | — | — | <500 ms | FAIL: 5 s warmup timeout |

The ignored test intentionally exits unsuccessfully when a target is missed.
Normal `cargo test --workspace` does not run it. A prior 500-entity diagnostic
run was discarded as decision evidence because it was not representative.

## Interpretation and Required Follow-up

The measured executor first builds and revalidates the permitted entity set,
including Pack-owned type constraints, before lane execution. The current
queries therefore scale poorly even for exact lookup. This identifies a
PostgreSQL query-plan/indexing problem; it does not by itself prove that a
specialized database is preferable, because any external candidate would
still require the same PostgreSQL hard-filter and validity revalidation.

Before proposing adoption:

1. capture `EXPLAIN (ANALYZE, BUFFERS)` for eligibility and lane queries;
2. optimize PostgreSQL indexes and query shape without weakening canonical
   revalidation;
3. rerun this exact workload in a release build and on a deployment-like host;
4. only if the target still fails, benchmark a disposable candidate projection
   including ingestion lag, rebuild time, storage, operations, and final
   PostgreSQL revalidation cost.

## Known Limits

- Five measured samples make p95 noisy; timeout results are nevertheless
  unambiguous failures.
- The shared host, Docker networking, and debug Rust profile add overhead.
- One scope and one profile do not establish multi-tenant production capacity.
- Typed facet filtering is covered; general ontology inference and SPARQL are
  intentionally outside foundation acceptance.
