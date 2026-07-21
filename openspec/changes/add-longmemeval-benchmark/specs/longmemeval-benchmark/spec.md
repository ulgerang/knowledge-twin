## ADDED Requirements

### Requirement: Public-API LongMemEval ingest isolation

The LongMemEval adapter SHALL submit each question history through `POST
/v1/events` using a valid, namespaced Pack manifest. It SHALL allocate one
deterministic space and root scope per question and SHALL NOT write PostgreSQL
tables directly. Every history session SHALL be represented by a session
entity with its complete transcript, source revision, and source timestamp.

#### Scenario: Two question histories share a service

- **WHEN** the adapter ingests two LongMemEval questions into one service
- **THEN** each question has a distinct space and root scope
- **AND** a query for either question permits only its own scope
- **AND** no event contains a benchmark answer or evidence label as a
  canonical assertion

### Requirement: Official-compatible retrieval output

The adapter SHALL issue bounded FTS queries derived only from the benchmark
question and SHALL map returned session entities back to the official session
IDs. It MAY deterministically fuse only PostgreSQL-revalidated returned IDs.
It SHALL write JSONL records containing the question identifiers, reference
fields, ranked session IDs, timestamps, transcript text, and session-level
`recall_any`, `recall_all`, and `ndcg_any` metrics at the documented cutoffs.

#### Scenario: An evidence session is retrieved

- **WHEN** a ranked session entity maps to an `answer_session_ids` member
- **THEN** the output identifies that official session ID at its returned rank
- **AND** the corresponding session-level retrieval metric includes it

### Requirement: Honest evaluation boundary

The adapter SHALL calculate retrieval metrics without using `has_answer`,
`answer_session_ids`, or the expected answer as an ingest or ranking input.
It SHALL exclude abstention questions from retrieval aggregate metrics in the
same manner as the official retrieval evaluator and SHALL state that QA
correctness requires a separately configured reader and official LLM judge.

#### Scenario: An abstention question is evaluated

- **WHEN** the adapter processes a question whose ID ends in `_abs`
- **THEN** it emits the ranked retrieval record
- **AND** it does not include that record in the retrieval aggregate count
- **AND** it does not claim a QA-correctness result
