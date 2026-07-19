# Phase 1 Context

## Current Behaviour

- No project-local runtime or database schema exists.
- Decision 0002 establishes PostgreSQL as the sole canonical authority.
- Useful concepts from prior systems must be expressed as Knowledge Twin contracts and implemented project-locally.

## Phase-Specific Constraints

- Do not depend on, fork, or copy OmniLite source, schema, daemon behavior, or recall APIs.
- Keep domain vocabulary out of twin-core.
- Do not add vector or specialized ontology storage in this phase.
- A committed event and its idempotency receipt must be one PostgreSQL transaction.
- Canonical state, provenance, and outbox records must have a defined atomicity boundary.
- Projection state must expose a source and projection watermark.
- A deleted projection must be rebuildable from canonical events.

## Relevant Paths

Proposed:

- crates/twin-core/
- crates/twin-storage-postgres/
- apps/twin-api/
- tests/fixtures/kernel/

Governing decisions:

- docs/decisions/0001-new-product-boundary.md
- docs/decisions/0002-postgresql-storage-authority.md

## Risks For Implementers

- selecting a driver or migration stack without proving Windows and CI behavior
- making current projection rows the only source of history
- leaving idempotency or outbox writes outside the canonical transaction
- using wall-clock time as an event ID or ordering authority
- allowing a scope move to rewrite containment history
- designing schema around one domain vocabulary
- adding an ontology store before a measured decision gate
