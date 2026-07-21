## Why

The first LongMemEval-S measurement showed that Knowledge Twin can retrieve
evidence accurately on a small sample, but the benchmark path is not scalable
or robust: each session requires multiple HTTP transactions, natural-language
FTS uses all-term matching, and the runner loads the full 265 MiB dataset and
cannot safely resume partial runs.

## What Changes

- Add a bounded, atomic batch event endpoint using the existing public Pack
  contract and canonical PostgreSQL transaction.
- Make the PostgreSQL FTS lane rank documents matching any normalized query
  term, eliminating client-side per-token query fan-out.
- Expose query elapsed time through HTTP `Server-Timing` and record per-question
  ingest/query timing in benchmark output.
- Stream LongMemEval JSON arrays, batch session events, retry transient HTTP
  failures, and resume from completed JSONL records.
- Preserve the separate boundary for reader-model generation and official QA
  judging; no model output becomes canonical.

## Capabilities

### New Capabilities

- `longmemeval-readiness`: scalable, observable, and resumable LongMemEval
  ingest and lexical retrieval through the public service boundary.

### Modified Capabilities

None.

## Impact

Touches `twin-storage-postgres`, `twin-api`, the LongMemEval runner, tests,
BDD evidence, and service/benchmark documentation. It adds no database,
embedding model, model-provider credential, or second authority.
