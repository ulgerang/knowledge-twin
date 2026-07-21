## 0. Documentation Bootstrap

- [x] 0.1 Create AGENTS.md and docs/START-HERE.md.
- [x] 0.2 Record the new product boundary decision.
- [x] 0.3 Create architecture, initiative, phase, and BDD documents.
- [x] 0.4 Create the initial OpenSpec proposal, design, delta specs, and tasks.
- [x] 0.5 Validate the change strictly and fix all contract errors.
- [x] 0.6 Record PostgreSQL authority, no-OmniLite, and external GDC/Sentinel boundaries.

## 1. Kernel and PostgreSQL Authority

- [x] 1.1 Select and record the implementation language, PostgreSQL driver, migration tool, test isolation, and minimum PostgreSQL version.
- [x] 1.2 Create the minimal workspace, domain-neutral kernel, and PostgreSQL persistence package.
- [x] 1.3 Implement atomic idempotent append-only events, provenance, receipts, and outbox behavior.
- [x] 1.4 Implement assertion lifecycle and deterministic replay.
- [x] 1.5 Implement cycle-free scopes and versioned relations.
- [x] 1.6 Add projection rebuild, transaction interruption, and as-of tests.
- [x] 1.7 Prove PostgreSQL recursive and FTS primitives against the foundation fixtures.

## 2. Public Domain Protocol and External Coding Integration

- [x] 2.1 Define the versioned public Domain Pack, event, query, namespace, authority, and compatibility contracts.
- [x] 2.2 Add representative external OpenSpec, GDC, Git, and test envelopes without embedding their implementations.
- [x] 2.3 Map request, design, observation, verification, and supersession events through the public protocol.
- [x] 2.4 Add unsupported-version, duplicate, stale, current, historical, recursive, and impact tests.
- [x] 2.5 Prove producers cannot write storage directly and record concrete adapter ownership outside the kernel.

## 3. Reference Fiction and Mixed Profiles

- [x] 3.1 Define the reference Fiction Pack manifest, namespace, authority, and compatibility using the public protocol.
- [x] 3.2 Add character, scene, story event, canon, contradiction, and supersession fixtures.
- [x] 3.3 Add story-time and source-revision temporal tests.
- [x] 3.4 Add a namespaced fiction-to-external-code bridge fixture.
- [x] 3.5 Prove no kernel domain leakage, direct storage access, or cross-profile promotion.

## 4. Hybrid Query and Optional Projection Gate

- [x] 4.1 Define structured query, result, lane, budget, watermark, and explanation envelopes.
- [x] 4.2 Implement PostgreSQL exact, tag, FTS, and graph lanes.
- [x] 4.3 Implement hard-filter ordering, deterministic rank fusion, and PostgreSQL final-result revalidation.
- [x] 4.4 Implement minimal and detailed explanation.
- [x] 4.5 Implement fast, fresh, and as-of modes with watermark tests.
- [x] 4.6 Add permission, truncation, and deterministic ranking tests.
- [x] 4.7 Benchmark ontology or graph workloads and record an adopt-or-defer decision; no specialized database is required if PostgreSQL meets the targets.

## 5. Completion

- [x] 5.1 Map every BDD scenario to automated or runtime evidence.
- [x] 5.2 Run formatting, PostgreSQL integration tests, lint, migrations, and strict OpenSpec validation.
- [x] 5.3 Update proposed paths to implemented paths.
- [x] 5.4 Confirm no OmniLite, GDC, or GDC Sentinel runtime dependency exists.
- [x] 5.5 Confirm no secondary store accepts canonical writes and all such candidates are revalidated.
- [x] 5.6 Record scale, security, compatibility, and deferred vector or ontology risks.
