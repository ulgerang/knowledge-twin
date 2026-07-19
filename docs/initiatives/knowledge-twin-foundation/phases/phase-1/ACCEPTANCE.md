# Phase 1 Acceptance

## Automated Checks

- [ ] Duplicate idempotency keys do not append duplicate events.
- [ ] An interrupted canonical transaction leaves no partial event, receipt, or outbox state.
- [ ] Corrections append new events and preserve the original.
- [ ] A containment cycle is rejected.
- [ ] A scope move preserves the prior parent interval.
- [ ] Candidate assertions do not appear in canonical-only projection.
- [ ] Projection rebuild matches pre-rebuild canonical state and active graph.
- [ ] As-of queries reconstruct earlier state.
- [ ] Migrations and integration tests run against the minimum supported PostgreSQL version.

## Manual Scenarios

- [ ] Inspect one entity timeline and trace every state to source revision and provenance.
- [ ] Stop and restart the local process and confirm committed events replay correctly.
- [ ] Delete only derived projection data and confirm PostgreSQL canonical events remain intact.

## Phase Done Criteria

- [ ] Decision 0002 remains satisfied and the implementation-stack decision is recorded.
- [ ] PostgreSQL is the sole canonical authority.
- [ ] The kernel contains no coding or fiction vocabulary.
- [ ] Event replay and projection rebuild are deterministic.
- [ ] No OmniLite dependency or copied source exists.
- [ ] Foundation OpenSpec remains strict-valid.

## Carry-Forward Risks

- production throughput and long-history partitioning are not proven
- access control is limited to the minimum needed for fixtures
- schema migration compatibility across deployed versions needs later operational proof
