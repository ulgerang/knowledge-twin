# Phase 1 - Kernel and PostgreSQL Authority

Status: Implemented

Depends on: Accepted foundation OpenSpec and decision 0002

## Goal

Prove an append-only temporal kernel, recursive scope model, provenance contract, and PostgreSQL as the sole canonical authority.

## Scope

- implementation language, PostgreSQL driver, migration, and test-harness decision
- stable identity and idempotent transactional events
- scope containment and cycle rejection
- candidate and canonical assertion lifecycle
- versioned relations
- deterministic replay, transactional outbox, and projection watermarks

## Related Documents

- CONTEXT.md
- TASKS.md
- ACCEPTANCE.md

## Implemented Code

- root workspace manifest
- crates/twin-core/
- crates/twin-storage-postgres/

`apps/twin-api/` remains deferred because foundation acceptance does not need a
network process boundary. Deterministic fixtures live in crate tests.
