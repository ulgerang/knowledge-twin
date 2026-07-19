## 0. Documentation Bootstrap

- [x] 0.1 Create AGENTS.md and docs/START-HERE.md.
- [x] 0.2 Record the new product boundary decision.
- [x] 0.3 Create architecture, initiative, phase, and BDD documents.
- [x] 0.4 Create the initial OpenSpec proposal, design, delta specs, and tasks.
- [x] 0.5 Validate the change strictly and fix all contract errors.
- [x] 0.6 Record PostgreSQL authority, no-OmniLite, and external GDC/Sentinel boundaries.

## 1. Kernel and PostgreSQL Authority

- [ ] 1.1 Select and record the implementation language, PostgreSQL driver, migration tool, test isolation, and minimum PostgreSQL version.
- [ ] 1.2 Create the minimal workspace, domain-neutral kernel, and PostgreSQL persistence package.
- [ ] 1.3 Implement atomic idempotent append-only events, provenance, receipts, and outbox behavior.
- [ ] 1.4 Implement assertion lifecycle and deterministic replay.
- [ ] 1.5 Implement cycle-free scopes and versioned relations.
- [ ] 1.6 Add projection rebuild, transaction interruption, and as-of tests.
- [ ] 1.7 Prove PostgreSQL recursive and FTS primitives against the foundation fixtures.

## 2. Public Domain Protocol and External Coding Integration

- [ ] 2.1 Define the versioned public Domain Pack, event, query, namespace, authority, and compatibility contracts.
- [ ] 2.2 Add representative external OpenSpec, GDC, Git, and test envelopes without embedding their implementations.
- [ ] 2.3 Map request, design, observation, verification, and supersession events through the public protocol.
- [ ] 2.4 Add unsupported-version, duplicate, stale, current, historical, recursive, and impact tests.
- [ ] 2.5 Prove producers cannot write storage directly and record concrete adapter ownership outside the kernel.

## 3. Reference Fiction and Mixed Profiles

- [ ] 3.1 Define the reference Fiction Pack manifest, namespace, authority, and compatibility using the public protocol.
- [ ] 3.2 Add character, scene, story event, canon, contradiction, and supersession fixtures.
- [ ] 3.3 Add story-time and source-revision temporal tests.
- [ ] 3.4 Add a namespaced fiction-to-external-code bridge fixture.
- [ ] 3.5 Prove no kernel domain leakage, direct storage access, or cross-profile promotion.

## 4. Hybrid Query and Optional Projection Gate

- [ ] 4.1 Define structured query, result, lane, budget, watermark, and explanation envelopes.
- [ ] 4.2 Implement PostgreSQL exact, tag, FTS, and graph lanes.
- [ ] 4.3 Implement hard-filter ordering, deterministic rank fusion, and PostgreSQL final-result revalidation.
- [ ] 4.4 Implement minimal and detailed explanation.
- [ ] 4.5 Implement fast, fresh, and as-of modes with watermark tests.
- [ ] 4.6 Add permission, truncation, and deterministic ranking tests.
- [ ] 4.7 Benchmark ontology or graph workloads and record an adopt-or-defer decision; no specialized database is required if PostgreSQL meets the targets.

## 5. Completion

- [ ] 5.1 Map every BDD scenario to automated or runtime evidence.
- [ ] 5.2 Run formatting, PostgreSQL integration tests, lint, migrations, and strict OpenSpec validation.
- [ ] 5.3 Update proposed paths to implemented paths.
- [ ] 5.4 Confirm no OmniLite, GDC, or GDC Sentinel runtime dependency exists.
- [ ] 5.5 Confirm no secondary store accepts canonical writes and all such candidates are revalidated.
- [ ] 5.6 Record scale, security, compatibility, and deferred vector or ontology risks.
