# Phase 3 Context

## Current Behaviour

- Phase 1 provides generic kernel behavior.
- Phase 2 proves one external coding interpretation through the public protocol.
- Phase 3 must not change kernel semantics merely to fit fiction.

## Phase-Specific Constraints

- Author-approved canon outranks manuscript, notes, and inference.
- Story occurrence time and recording or revision time are distinct.
- Contradictions are preserved and linked, not silently deleted.
- Coding and fiction IDs remain namespaced.
- Cross-domain equivalence and implementation are explicit relations.
- The reference Fiction Pack uses only the same public protocol available to external packs.
- Domain Packs cannot write PostgreSQL or secondary projection tables directly.

## Relevant Paths

Proposed:

- examples/domain-packs/fiction/
- tests/fixtures/fiction/
- tests/fixtures/mixed/

## Risks For Implementers

- treating latest prose as approved canon
- confusing story chronology with author revision chronology
- forcing fiction state into coding vocabulary
- merging a quest concept and code symbol into one identity
- making the reference pack privileged through internal storage access
