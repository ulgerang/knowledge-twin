## ADDED Requirements

### Requirement: Atomic bounded batch append

The service SHALL expose a public batch event endpoint that accepts one valid
Pack manifest and between 1 and 256 ordered submissions. It SHALL validate all
submissions and apply them in one PostgreSQL transaction. A failure in any
submission SHALL leave no event from that batch committed. The request body
SHALL be bounded at 16 MiB.

#### Scenario: A later batch event is invalid

- **WHEN** a batch contains a valid space registration followed by an invalid
  event
- **THEN** the endpoint returns a bounded error
- **AND** neither event is committed

#### Scenario: An idempotent batch is retried

- **WHEN** the same valid batch is posted twice
- **THEN** the second response returns the original receipts as duplicates
- **AND** no canonical event is duplicated

### Requirement: Natural-language lexical retrieval

The FTS lane SHALL normalize a nonblank query into lexemes, match documents
containing any lexeme, rank matches deterministically by PostgreSQL text rank,
and apply the existing scope, profile, permission, time, validity, and final
canonical revalidation rules.

#### Scenario: Query terms are distributed across sessions

- **WHEN** no eligible document contains every natural-language query term
- **AND** eligible documents contain individual query terms
- **THEN** the FTS lane returns the partial lexical matches in deterministic
  rank order

### Requirement: Observable query duration

The HTTP query endpoint SHALL return a valid `Server-Timing` duration for the
completed service query without exposing SQL, credentials, or internal paths.

#### Scenario: A query succeeds

- **WHEN** a client posts a valid query
- **THEN** the response includes the total server query duration
- **AND** the normal evidence, watermarks, and results remain unchanged

### Requirement: Streaming and resumable LongMemEval execution

The benchmark runner SHALL incrementally decode the dataset, append events in
bounded batches, flush one result at a time, retry bounded transient service
failures, and support resuming by exact completed question ID. It SHALL record
per-question ingest and query durations and SHALL NOT use expected answers or
evidence labels for ingest or ranking.

#### Scenario: A benchmark run resumes after interruption

- **WHEN** an output JSONL already contains completed question records
- **THEN** resume mode skips those exact question IDs
- **AND** appends only missing question results
- **AND** aggregate metrics include all valid non-abstention records exactly
  once
