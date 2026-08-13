## ADDED Requirements

### Requirement: Candidate projection API is non-canonical

The loopback API SHALL accept only manifest-declared candidate Claim and Lens
coverage requests, SHALL reject invalid structural indices, and SHALL NOT
append canonical events, assertions, or relations.

#### Scenario: Reject an invalid structural reference without a canonical write

- **WHEN** a client submits a candidate Claim that addresses a missing request-local slice or Referent
- **THEN** the API rejects the entire request and canonical event, assertion, and relation history remains unchanged

### Requirement: LongMemEval Claim mode is label-free

The Claim retrieval mode SHALL use exact declared Lens versions and bounded
user-turn token extraction, SHALL account for zero-output sources, and SHALL
not pass answers, answer session IDs, question type, or metrics to extraction
or ranking.

#### Scenario: Refuse incomplete candidate output

- **WHEN** a declared Lens run has missing coverage, stale output, or a truncated Working Memory result
- **THEN** the retrieval runner fails closed instead of emitting a ranked benchmark result
