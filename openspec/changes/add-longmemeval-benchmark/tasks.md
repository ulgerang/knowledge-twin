## 1. Contracts and Documentation

- [x] 1.1 Inspect the official LongMemEval repository, MIT license, cleaned
  dataset schema, and retrieval/QA evaluator boundaries.
- [x] 1.2 Define the public-API-only benchmark contract, explicit no-label
  ingest rule, and BDD acceptance scenarios.
- [x] 1.3 Document official dataset acquisition, retrieval execution, pilot
  scope, and separate answer evaluation.

## 2. Adapter

- [x] 2.1 Implement deterministic isolated IDs, Pack manifest, and
  chronological session ingestion through the HTTP append endpoint.
- [x] 2.2 Implement bounded FTS retrieval, official session-ID mapping, and
  official-compatible JSONL retrieval metrics.
- [x] 2.3 Add focused automated tests with a fake public API, including label
  non-use and abstention accounting.

## 3. Evidence

- [x] 3.1 Download the official cleaned oracle data outside version control and
  run a bounded disposable-service pilot.
- [x] 3.2 Verify output shape and metrics directly, then record commands,
  dataset revision/size, scope, and limitations.
- [x] 3.3 Run focused tests, format/lint checks, workspace validation, and
  strict OpenSpec validation.
