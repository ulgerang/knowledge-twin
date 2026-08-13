# Feature: Source-bound typed-fact retrieval

## Scenario: Rebuild candidate facts without changing authority

Given canonical string-facet events and fixed fact and rule policy versions

When typed facts are deleted and rebuilt at the same watermark

Then fact identities, derivations, source bindings, and watermarks are equal

And canonical events, assertions, and relations are unchanged

When the same fact is replayed at a later projection boundary

Then it reuses the general Evidence Slice identity and preserves the earlier AsOf view

And JSONB-equivalent values and PostgreSQL-microsecond-equivalent instants reuse the same stable identities

And an interval collapsed by PostgreSQL timestamp precision is rejected atomically

## Scenario: Apply only bounded Pack rules

Given a Pack declares namespaced subtype and inverse rules

When source-bound extracted facts are projected

Then derived facts retain their parent fact and rule identity

And expansion is deterministic, profile-local, and bounded

And undeclared or over-budget rules are rejected atomically

## Scenario: Reject a request policy that differs from the Pack

Given a Pack declares one bounded typed-fact inference policy

When projection or finalization supplies a different request policy

Then the request is rejected before facts, coverage, or freshness are written

And the Pack policy is not silently substituted

## Scenario: Require the exact compatibility Lens

Given a Pack declares the reserved deterministic typed-fact Lens and fixed contracts

When extracted and derived facts fit its source, predicate, per-slice, and batch bounds

Then one version-derived Lens run records coverage, including zero-output sources

And general Claim ingress cannot write rows into the typed-fact compatibility view

And fixed generator versions cannot finalize a conflicting subset or empty output set

Once coverage is recorded for an exact source/run, that source's normalized Fact-ID set, including the empty set, is frozen

And every later projection or finalization must be an exact replay while uncovered sources may still accumulate bounded output

And partial Claim, Slice, link, or source-proof loss cannot refreeze a nonempty source as empty or report complete freshness

When any compatibility declaration or bound differs

Then the fact batch is rejected atomically

And the reserved fingerprint binds normalized fact predicates and roles plus the complete ordered inference-policy body

And one Pack/Lens natural key cannot establish competing run digests across spaces or profiles

## Scenario: Revalidate current and historical fact evidence

Given an extracted fact is bound to one canonical facet event and text span

When the source facet remains current

Then Fast fact retrieval can return its source entity with candidate evidence

And the evidence reports candidate confidence and the exact completed Lens watermark

When a later facet replaces the source

Then Fast retrieval excludes the old fact

And an AsOf query before replacement can still return it

## Scenario: Preserve scope, profile, and authority boundaries

Given matching facts exist inside and outside a permitted scope and profile

When a Fact lane query runs

Then only PostgreSQL-eligible source entities can be ranked

And every returned fact exposes its exact source identity/revision and passes
its shared Slice/link, source digest, span, policy, time, and final entity revalidation

And Fast and AsOf recompute the sole Slice and Fact identities, exact generator and contracts, and derivation kind, depth, parent, and rule

And a well-formed but noncanonical 32-byte identity or inconsistent reserved marker is rejected

And candidate scanning stops at the visible `max_candidates` bound

And a canonical-only evidence request cannot treat fact support as canonical
