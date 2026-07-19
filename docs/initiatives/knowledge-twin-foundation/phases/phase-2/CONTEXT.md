# Phase 2 Context

## Current Behaviour

- Phase 1 provides generic events, assertions, relations, scopes, PostgreSQL persistence, and projections.
- GDC, OpenSpec, Git, tests, and GDC Sentinel remain external authorities and producers.
- Knowledge Twin has no in-repository GDC or Sentinel adapter.

## Phase-Specific Constraints

- Do not edit or embed external repositories.
- Define integration through a versioned public event/query contract.
- The concrete GDC/Sentinel adapter belongs in its producer repository or a separate adapter repository.
- Pin fixture producer and source revisions.
- GDC structure and OpenSpec intent remain distinguishable.
- Code presence is observed evidence, not automatic verification.
- Test evidence must identify the code and contract revision it verifies.
- Agent plans remain candidate unless explicitly promoted.
- External producers cannot write Knowledge Twin PostgreSQL tables directly.

## Relevant Paths

Proposed:

- crates/twin-domain-sdk/
- tests/fixtures/coding/

External read-only evidence for contract design:

- D:/git/26/gdc/
- D:/works/26/gdc-sentinel/

## Risks For Implementers

- mapping unstable short node names instead of producer-owned canonical IDs
- treating a passing unrelated test as feature verification
- losing rename or supersession history
- making GDC or Sentinel a kernel dependency
- placing adapter-specific vocabulary in twin-core
- permitting producers to bypass the public protocol and write storage directly
