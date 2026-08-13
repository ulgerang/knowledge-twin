# Feature: Evidence-backed Claims and Working Memory

## Scenario: Public structural candidate projection remains non-canonical

Given a Pack declares an exact external-projection Lens

When a loopback client submits indexed slices, Referents, Claims, coverage, and finalization

Then invalid indices or undeclared Lenses are rejected without a partial projection

And canonical event, assertion, and relation counts remain unchanged

## Scenario: Reuse evidence across interpretations

Given one canonical string facet and a versioned UTF-8 Evidence Slice

When two declared Lenses emit different candidate Claims

Then both Claims reference the same Evidence Slice

And neither Claim changes canonical history

When the same Slice and Claim are replayed at a later projection boundary

Then their stable rows retain the earliest AsOf eligibility boundary

And JSONB-equivalent metadata and PostgreSQL-microsecond-equivalent instants reuse the same stable identities

And an interval collapsed by PostgreSQL timestamp precision is rejected atomically

## Scenario: Keep ambiguity and contradiction visible

Given two unresolved mentions and contradictory candidate Claims

When Working Memory is assembled for an explicit set of Lenses

Then Referents remain distinct from canonical Entities

And both Claims retain their Lens, evidence, confidence, and validity metadata

And no Claim is silently promoted or discarded

## Scenario: Reject undeclared or unbounded interpretation

Given a Pack declares exact Lens versions, source facets, predicates, and kernel-bounded output limits

When a projector emits undeclared, version-mismatched, cross-profile, or over-budget output

Then the entire projection batch is rejected

And no Claim or watermark is partially committed

When multiple batches would cumulatively exceed one Slice's Lens fan-out bound

Then the overflowing batch is rejected while an exact replay remains allowed

When a Pack changes a behavior-affecting Lens field without changing its version

Then the new Claim cannot borrow the old declaration fingerprint's complete run

And at most one Lens-run declaration digest can be registered globally for one Pack/Lens natural key across spaces and profiles

And Claims carrying another digest remain distinguishable projection rows but cannot borrow completeness or establish a competing run

## Scenario: Keep Lens coverage Pack-exact

Given two Packs emit the same source facet in one space and profile

When one Pack creates and finalizes a declared Lens run

Then only that exact Pack version's source events count as eligible coverage

And the other Pack's event cannot be recorded for the run

## Scenario: Report incomplete coverage honestly

Given a Lens run captures multiple eligible source events

When at least one source has no coverage record

Then the run cannot advance the complete Lens watermark

And Working Memory reports the projection as incomplete or stale

## Scenario: Revalidate current and historical evidence

Given a candidate Claim is bound to an exact source event and slice

When a newer canonical facet replaces that source

Then Fast Working Memory excludes the old Claim

And AsOf before replacement reconstructs it with exact source evidence

When only a Referent endpoint's backing source is replaced

Then Fast also excludes the otherwise-current Claim

And the earlier AsOf view still revalidates the Referent's exact slice

## Scenario: Build an ephemeral scoped task view

Given matching Claims exist across scopes and profiles

When a bounded Working Memory request explicitly selects exact Pack and Lens versions

Then only PostgreSQL-eligible Claims are returned deterministically

And profile, exact Pack provenance, row projection boundaries, evidence,
candidate authority, Lens policy, declaration fingerprint, completeness, and watermarks are visible

And colliding Lens contracts from two selected Packs never exchange coverage or evidence

And invalid early rows cannot crowd out a later valid Claim before the candidate bound

And Evidence Slice, Referent, generic Claim, and reserved typed-Fact identities are recomputed from their normalized stored fields

And mismatched generator or input/output contracts, non-exact evidence links, and inconsistent reserved-Lens markers are excluded

And candidate, Claim, and explanation truncation reasons are deterministic

And ledger and SourceRevision AsOf boundaries resolve to the same historical view

And no task-specific or canonical row is created

## Scenario: Reject requests and projections above protocol ceilings

Given a request or Pack declaration exceeds a hard profile, scope, Lens, task-key, candidate, Claim, evidence-link, or Lens-output ceiling

When validation runs

Then it is rejected before query execution or projection writes

And valid runtime budget exhaustion remains visible through deterministic truncation reasons

## Scenario: Preserve typed-fact compatibility without dual writes

Given the existing typed-fact projection and Fact query contracts

When a typed fact and its bounded derivations are projected

Then they are stored as Evidence Slices and Claims

And Fact query behavior remains compatible for Fast and AsOf

And no separate typed-fact interpretation table receives a write
