# Phase 1 Tasks

## 1. Implementation Decision

- [ ] Compare candidate implementation languages against PostgreSQL driver maturity, migrations, JSON support, async behavior, Windows development, and CI.
- [ ] Select and record the language, PostgreSQL driver, migration tool, integration-test isolation, and minimum supported PostgreSQL version.
- [ ] Define local and CI database bootstrap without making SQLite a fallback authority.
- [ ] Amend decision 0002 only if evidence changes its accepted constraints.

## 2. Workspace

- [ ] Create the root workspace manifest after the implementation decision.
- [ ] Create proposed crates/twin-core/ with no coding or fiction vocabulary.
- [ ] Create proposed crates/twin-storage-postgres/ as the canonical persistence implementation.
- [ ] Create proposed apps/twin-api/ only if a process boundary is needed for acceptance.

## 3. Kernel and Schema Contracts

- [ ] Implement stable IDs and idempotent event append.
- [ ] Implement occurred time, recorded time, source revision, payload version, and producer identity.
- [ ] Implement candidate, canonical, retracted, and retired assertion events.
- [ ] Implement one-parent containment, cycle rejection, scope move history, and secondary membership relations.
- [ ] Implement versioned relation activation and retirement.
- [ ] Implement provenance, authority, source watermark, and projection watermark types.
- [ ] Add versioned migrations for canonical events, receipts, scopes, assertions, relations, provenance, and outbox records.

## 4. Transaction, Projection, and Replay

- [ ] Prove event append, idempotency receipt, canonical updates, and outbox behavior at their documented transaction boundaries.
- [ ] Implement current state, recursive scope, and active relation projections using PostgreSQL.
- [ ] Evaluate recursive CTE, closure-table, JSONB, range-type, and FTS choices with fixture evidence.
- [ ] Add tests that delete projections, replay events, and compare canonical output.
- [ ] Add crash, retry, and duplicate-ingest tests around idempotency.
- [ ] Add as-of event and as-of time reconstruction tests.

## 5. Verification

- [ ] Run the selected workspace format check.
- [ ] Run unit and PostgreSQL integration tests.
- [ ] Run the selected lint or static analysis check.
- [ ] Run migration, rollback-policy, and rebuild tests.
- [ ] Run `openspec validate define-knowledge-twin-foundation --strict`.

## Handoff Check

- [ ] Record PostgreSQL version, driver and migration versions, bootstrap commands, schema contract, transaction boundaries, and remaining risks.
