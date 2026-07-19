# Tasks

Paths marked proposed do not exist yet.

## 1. Contract Review

- [ ] Read AGENTS.md, docs/START-HERE.md, decisions 0001 and 0002, the architecture docs, and the active OpenSpec change.
- [ ] Run `openspec validate define-knowledge-twin-foundation --strict`.
- [ ] Review docs/acceptance/knowledge-twin-foundation.feature.md and record scenario changes before implementation.
- [ ] Confirm OmniLite is prior art only and GDC plus GDC Sentinel remain independent external products.

## 2. Phase 1 - Kernel and PostgreSQL

- [ ] Complete phases/phase-1/TASKS.md.
- [ ] Record the implementation language, PostgreSQL driver, migration tool, and integration-test strategy.
- [ ] Create proposed kernel packages only after that implementation decision.
- [ ] Prove atomic event append, idempotency, recursive scope behavior, relation retirement, transactional outbox, and projection rebuild.

## 3. Phase 2 - External Coding Integration

- [ ] Complete phases/phase-2/TASKS.md.
- [ ] Define a public Domain Pack and event/query contract without a Knowledge Twin GDC package.
- [ ] Map versioned GDC/OpenSpec/Git/test fixture envelopes without editing or embedding external repositories.
- [ ] Prove request-to-verification timeline and impacted graph queries.

## 4. Phase 3 - Fiction and Mixed Profiles

- [ ] Complete phases/phase-3/TASKS.md.
- [ ] Prove canon, supersession, and contradiction history.
- [ ] Prove mixed-profile namespace isolation and explicit bridge relations.

## 5. Phase 4 - Hybrid Query

- [ ] Complete phases/phase-4/TASKS.md.
- [ ] Prove hard filters run before candidate fusion and after any external projection retrieval.
- [ ] Prove fast, fresh, and as-of watermarks.
- [ ] Keep detailed explanation bounded and optional.
- [ ] Run the ontology or graph projection decision gate; implementation is not required if PostgreSQL meets the workload.

## Completion

- [ ] Run all repository format, test, lint, and OpenSpec checks that exist at completion time.
- [ ] Map every BDD scenario to direct evidence.
- [ ] Confirm all projections can be deleted and rebuilt from PostgreSQL canonical events and source fixtures.
- [ ] Confirm no runtime query scans Markdown.
- [ ] Confirm no OmniLite dependency and no direct GDC or GDC Sentinel runtime dependency exists.
- [ ] Confirm no secondary store accepts canonical writes.
- [ ] Update docs when proposed paths become implemented paths.
- [ ] Record remaining scale, security, external compatibility, and projection-lag risks.
