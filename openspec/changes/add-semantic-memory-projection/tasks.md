## 1. Evidence and contracts

- [x] 1.1 Record the complete lexical baseline and type-stratified failures.
- [x] 1.2 Define projection authority, versioning, leakage, coverage, rebuild,
  and complete quality gates.
- [x] 1.3 Add BDD scenarios and direct evidence mapping.

## 2. Comparative projection prototype

- [x] 2.1 Implement a resumable, label-blind multi-granularity projection
  experiment with exact model and input digests.
- [x] 2.2 Benchmark local embedding providers for build throughput, memory,
  storage, semantic quality, and deterministic replay.
- [x] 2.3 Implement and compare entity aggregation, lexical-semantic fusion,
  temporal features, bounded lexical-to-semantic candidates, and coverage
  policies.
- [x] 2.4 Implement the versioned, schema-bound Luna query-planner experiment
  and compare it against the frozen no-planner policy without label access.
- [x] 2.5 Implement the evidence-bound Luna candidate reranker with opaque
  candidate/unit tokens and repeat-consensus fusion.
- [x] 2.6 Separate the evidence-window capacity from the displayed top-k by
  raising the schema/prompt/consensus/fusion bounds together (schema v4)
  while keeping promotion bounded by a distinct top-k constant. Add
  capacity, top-k preservation, deterministic tie-break, and prior-version
  cache rejection tests before any provider call. Report the top-five recall
  impossibility for six-session questions explicitly and keep the complete
  500-question gate unchanged.

## 3. Query and PostgreSQL projection

- [x] 3.1 Add semantic query contracts, validation, explanations, and budgets.
- [x] 3.2 Add migration and rebuild support for versioned memory units and
  embeddings.
- [x] 3.3 Implement Fast and AsOf semantic candidate scoring after hard filters
  and before final canonical revalidation.
- [x] 3.4 Add model-provider and projection-worker boundary without canonical
  write capability.

## 4. Correctness and operations

- [x] 4.1 Test label noninterference, scope/profile/time isolation, stale model
  rejection, deterministic ordering, and final evidence revalidation.
- [x] 4.2 Test projection deletion/rebuild equivalence and visible lag.
- [ ] 4.3 Measure full build/resume time, storage, and query latency.
- [x] 4.4 Test planner label noninterference, invalid-output fallback, bounded
  output, no-tools provider command, cache replay, and repeated-call stability.
- [x] 4.5 Test reranker label and real-ID isolation, unit-token validation,
  consensus behavior, provider failure fallback, and final revalidation.
- [x] 4.6 Test exact-Pack/source-bound semantic ingress, invented-body rejection,
  collision-safe watermark identity, and complete-source freshness coverage.

## 5. Complete quality gate

- [ ] 5.1 Run the full 500-question cleaned LongMemEval-S benchmark without
  answer or evidence labels in retrieval.
- [ ] 5.2 Verify every official required metric is at least 0.97 and preserve
  official-script output and hashes.
- [ ] 5.3 Update Decision 0004, architecture, BDD evidence, and operational
  guidance only after all authority, rebuild, and quality gates pass.
