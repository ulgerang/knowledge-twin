# Decision 0003 - Rust and SQLx Implementation Stack

Status: Accepted

Date: 2026-07-19

## Context

Phase 1 requires a project-owned implementation language, PostgreSQL driver,
migration mechanism, integration-test isolation strategy, and minimum
PostgreSQL version before a workspace is created.

The implementation must support asynchronous PostgreSQL transactions,
structured JSON payloads, deterministic domain types, Windows development, and
CI without introducing SQLite or another canonical authority.

## Decision

Use the following Phase 1 stack:

- Rust 2024 edition with Rust 1.88 as the minimum supported toolchain
- Tokio as the asynchronous runtime
- SQLx 0.8.6 with PostgreSQL, migration, JSON, UUID, and time support
- project-owned versioned SQL migrations embedded by
  `twin-storage-postgres`
- PostgreSQL 17 as the minimum supported server version
- `testcontainers` 0.27.3 with the official PostgreSQL 17 image for local and
  CI integration tests

The root workspace initially contains `twin-core` and
`twin-storage-postgres`. A `twin-api` process is deferred until an acceptance
scenario requires a network process boundary.

Rust domain code uses explicit newtypes and enums for identities and lifecycle
state. SQLx is used as a driver and migration runner; storage-specific row
types and SQL remain inside `twin-storage-postgres`.

## Migration Ownership

`twin-storage-postgres/migrations/` is the canonical migration source.
Migrations are append-only after release. Tests and runtime bootstrap execute
the same embedded migrations. SQLite is not a fallback for tests or local
execution.

## Test Isolation

Database integration tests use PostgreSQL 17 in one of two modes:

1. `TEST_DATABASE_URL` points to an explicitly supplied PostgreSQL service.
2. Otherwise, the test harness starts an ephemeral PostgreSQL 17 container.

Each test receives an isolated database or schema name, runs the canonical
migrations, and removes only its own isolated database or schema afterward.
Tests that prove crash and retry behavior use explicit transaction aborts and
fresh connections rather than mocks.

## Transaction Boundary

One accepted kernel event transaction includes:

- the immutable event row
- the idempotency receipt
- normalized provenance and source-revision references
- any synchronous canonical lifecycle transition
- the corresponding outbox record
- any watermark explicitly documented as atomic with the commit

An interruption before commit leaves none of these effects visible. A retry
with the same producer, idempotency key, and payload returns the original
receipt. Reusing the key with a different payload is a conflict.

Current-state, containment, relation, tag, FTS, and query projections remain
rebuildable and cannot replace the event ledger as authority.

## Consequences

Positive:

- one typed, memory-safe workspace owns kernel and storage contracts
- SQL migrations and real PostgreSQL tests exercise production semantics
- no ORM model becomes a second domain authority
- Windows and CI use the same PostgreSQL contract through Docker or an
  explicitly supplied service

Costs:

- PostgreSQL and, by default, Docker are required for integration tests
- Rust 1.88 and PostgreSQL 17 become explicit compatibility commitments
- SQLx 0.8 compatibility must be maintained or upgraded through a later
  recorded decision

## Revisit Conditions

Revisit when the stack cannot satisfy a foundation acceptance scenario, when
Windows or CI evidence invalidates the isolation strategy, or when a supported
dependency requires raising the minimum toolchain or PostgreSQL version.
