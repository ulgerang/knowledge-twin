# Phase 2 Tasks

## 1. Public Integration Contract

- [ ] Create proposed crates/twin-domain-sdk/ or the equivalent versioned protocol package.
- [ ] Define producer identity, schema version, source revision, idempotency key, entity, relation, state facet, authority, and promotion envelopes.
- [ ] Define compatibility and rejection behavior for unsupported producer contract versions.
- [ ] Prohibit direct producer writes to canonical or projection tables.

## 2. Deterministic Coding Fixtures

- [ ] Create external envelopes for request A, structure nodes B and C, implementation change D, test E, and a later superseding requirement.
- [ ] Record source revisions and locators for every fixture record.
- [ ] Add duplicate, out-of-order, unsupported-version, unmapped, and stale-source cases.
- [ ] Keep producer-specific mappings in fixture generation, not twin-core.

## 3. Ingest and Reconcile

- [ ] Map intent to candidate or approved requirement assertions through the public protocol.
- [ ] Map canonical structure IDs and dependencies to versioned entities and relations.
- [ ] Map implementation changes to observed implementation events.
- [ ] Map test output to revision-scoped verification evidence.
- [ ] Detect producer source-revision lag without reading external databases.

## 4. Query

- [ ] Query the current verified state of A.
- [ ] Query how A changed from request through supersession.
- [ ] Query all descendant and impacted structure nodes.
- [ ] Query why A is blocked or verified with evidence.

## 5. Verification

- [ ] Run focused public-contract and external coding fixture tests.
- [ ] Run all workspace tests.
- [ ] Run `openspec validate define-knowledge-twin-foundation --strict`.

## Handoff Check

- [ ] Record protocol versions, fixture source revisions, adapter ownership boundary, and any external drift not handled by fixtures.
