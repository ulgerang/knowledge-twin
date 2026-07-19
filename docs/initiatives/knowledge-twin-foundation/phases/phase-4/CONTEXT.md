# Phase 4 Context

## Current Behaviour

- External coding and fiction projections have deterministic PostgreSQL queries.
- Vector and advanced ontology work remain deferred.

## Phase-Specific Constraints

- permissions, scope, time, and active status are hard filters.
- raw scores from different lanes cannot be added directly.
- query results report policy version and watermarks.
- graph depth, result count, time, and explanation are bounded.
- detailed why-matched output is opt-in.
- PostgreSQL applies authority, permission, time, and canonical-status checks to every final result.
- Any future ontology or graph store is a one-way, disposable read projection whose candidates are revalidated in PostgreSQL.

## Relevant Paths

Proposed:

- crates/twin-query/
- tests/fixtures/query/

## Risks For Implementers

- similarity or rank fusion overriding hard filters
- nondeterministic fixture rankings
- unbounded graph expansion
- presenting reconciliation failure as fresh
- coupling the planner to one Pack vocabulary
- letting a secondary store become an untracked or writeable authority
