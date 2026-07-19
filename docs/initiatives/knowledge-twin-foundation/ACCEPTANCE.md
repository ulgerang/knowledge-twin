# Acceptance

## Automated Checks

Available now:

- [ ] `openspec validate define-knowledge-twin-foundation --strict`

Required after the implementation workspace exists:

- [ ] repository format check
- [ ] repository unit and integration tests against PostgreSQL
- [ ] repository lint or static analysis check
- [ ] migration up, compatibility, and rebuild tests

## Manual Scenarios

- [ ] An external coding feature shows requested, designed, observed, and verified history without overwriting prior states.
- [ ] A fiction character or world rule shows draft, canon, contradiction, and supersession history.
- [ ] A project query recursively includes groups and components while keeping cross-project edges explicit.
- [ ] A mixed project connects a fiction quest to its coding implementation without identity collisions.
- [ ] A candidate agent assertion is visible but cannot satisfy a canonical or verified query.
- [ ] Fast mode reports its watermark; fresh mode reconciles or reports why it cannot; as-of mode reconstructs history.
- [ ] PostgreSQL FTS and graph results return minimal match, source, authority, and freshness evidence.
- [ ] Removing derived projections and rebuilding them from PostgreSQL produces the same canonical state and active graph.
- [ ] If an ontology or graph projection is enabled, deleting it loses no canonical data and returned candidates are revalidated in PostgreSQL.

## Done Criteria

- [ ] The same kernel API supports external coding envelopes and fiction fixtures.
- [ ] PostgreSQL is the sole canonical authority.
- [ ] All OpenSpec requirements have evidence.
- [ ] All BDD scenarios have automated or direct runtime evidence.
- [ ] Candidate, canonical, and retired assertions are distinguishable.
- [ ] Recursive containment rejects cycles.
- [ ] Cross-profile and cross-scope leakage tests pass.
- [ ] Runtime queries do not read OKF or OpenSpec Markdown.
- [ ] OmniLite is not a runtime or build dependency.
- [ ] GDC and GDC Sentinel integrate only through public contracts owned outside the kernel.
- [ ] External revisions and compatibility boundaries are recorded.

## Watchpoints

- accidentally creating a second storage authority
- allowing a secondary ontology or graph store to accept canonical writes
- treating source file presence as approval
- hidden scope cycles through secondary membership
- raw similarity scores overriding hard filters
- stale indexes presented as current
- unbounded graph or explanation expansion
- candidate assertions feeding downstream canonical projections
- direct coupling to GDC or GDC Sentinel internals
- external producer drift invalidating fixtures
