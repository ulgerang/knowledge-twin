## ADDED Requirements

### Requirement: Rebuildable source-bound typed facts

The system SHALL store extracted and derived typed facts only in a disposable
projection. Every fact SHALL expose its exact canonical source entity, facet,
ledger sequence, source identity and revision, turn reference, UTF-8 span,
source and excerpt digests,
projector and policy versions, derivation, confidence, and projection
watermark. Projection writes SHALL NOT create or modify canonical events,
assertions, or relations.
The compatibility writer SHALL use the common Evidence Slice identity and an
exact Pack-declared reserved Lens whose generator signature binds every fact
projection version. Its complete freshness SHALL come only from that Lens
run's exact-Pack coverage proof, including zero-output sources.
The reserved public tuple SHALL be Lens `compat:typed-fact` / `compat:v1`,
input contract `compat:typed-fact-input-v1`, output contract
`compat:typed-fact-output-v1`, and common Slice segmentation `typed-fact-v1`.
Before source coverage is recorded, bounded projection batches MAY accumulate
unique output. Finalization SHALL prove that the normalized Fact identity set
exactly equals the complete persisted Claim/Slice/link set and atomically record
that source's coverage. Once that coverage row exists, projection and
finalization SHALL accept exact replay only, including the empty set, even
while the overall run remains incomplete. The frozen proof SHALL retain the
sorted exact Fact identity set and protected Claim/Slice membership. A partial
proof or projection loss SHALL fail closed: it MUST NOT refreeze a formerly
nonempty source as empty or contribute a completed freshness watermark.
Stable identity and replay equality SHALL follow PostgreSQL JSONB equality for
JSON values and PostgreSQL `TIMESTAMPTZ` UTC-microsecond round-trip equality for
temporal values. A half-open interval SHALL remain positive after normalization.

#### Scenario: Typed facts are deleted and rebuilt

- **WHEN** all typed-fact rows are deleted and replayed at a fixed canonical
  watermark and fixed policy versions
- **THEN** normalized fact IDs, content, derivations, source bindings, and
  watermarks are equivalent
- **AND** canonical event, assertion, and relation history is unchanged

#### Scenario: The same fact is replayed at a later boundary

- **WHEN** fixed typed-fact content is replayed under the same versions at a
  later canonical boundary
- **THEN** the fact and Evidence Slice identities remain unchanged
- **AND** an earlier AsOf view remains reconstructable while completeness is
  reported by the separate Lens run watermark

#### Scenario: A covered source replays a different output set

- **WHEN** a source/run whose coverage row exists is projected or finalized
  with a different subset or superset of fact identities, including an empty
  subset
- **THEN** the operation is rejected atomically
- **AND** the run cannot report complete coverage for the conflicting output
- **AND** missing source proof or protected output rows cannot be interpreted
  as a new empty output set

### Requirement: Pack-declared bounded inference

The system SHALL execute only versioned, namespaced subtype and inverse rules
declared by the source Domain Pack. Expansion SHALL be deterministic,
de-duplicated, profile-local, and bounded by declared depth and derived-fact
count. Unknown rule kinds, undeclared vocabulary, cross-profile expansion, and
model-produced rules SHALL be rejected.
The projection and finalization request inference policy SHALL exactly equal
the policy declared by the supplied Pack manifest. A mismatch SHALL be rejected
before that request can write facts, coverage, or a freshness watermark.
The protocol ceilings SHALL be depth 32 and 10,000 derived facts. Extracted
facts SHALL have kind `extracted`, depth zero, and no parent or rule. Derived
facts SHALL have kind `derived`, positive bounded depth, an exact 32-byte parent
Fact identity, and a namespaced rule ID. Fact identity and final revalidation
SHALL bind kind, depth, parent, and rule.

#### Scenario: A subtype rule derives candidate evidence

- **WHEN** a source-bound fact uses a declared child type and its Pack declares
  a child-to-parent subtype rule
- **THEN** the parent-typed fact is derived with its parent fact and rule ID
- **AND** it remains candidate projection evidence

#### Scenario: An inference bound is exceeded

- **WHEN** rule expansion would exceed its depth or derived-fact bound
- **THEN** the projection batch is rejected atomically
- **AND** no partial facts or canonical writes are visible

#### Scenario: The compatibility Lens contract is not exact

- **WHEN** the Pack omits the reserved Lens, changes its contract or execution
  kind, omits an emitted predicate, or declares a smaller output bound
- **THEN** the fact batch is rejected atomically
- **AND** general Claim ingress cannot substitute a compatibility row

#### Scenario: Typed execution vocabulary changes without a version change

- **WHEN** the reserved Pack/Lens version reuses its names with a different
  fact-predicate set, fact-role set, ordered rule body, or policy bound
- **THEN** the restricted writer rejects the batch before typed output is
  written
- **AND** no competing Lens-run declaration digest is established

#### Scenario: Request and Pack inference policies differ

- **WHEN** projection or finalization supplies an inference policy different from the Pack manifest
- **THEN** the request is rejected before typed output or coverage is written
- **AND** the manifest policy is never silently substituted for the requested policy

### Requirement: PostgreSQL-authoritative fact retrieval

The Fact lane SHALL rank only source entity IDs already admitted by PostgreSQL
space, profile, recursive scope, permission, type, lifecycle, time, and
active-state filters. Every selected fact SHALL pass exact source facet,
digest, turn/span, policy, derivation, temporal, and final entity revalidation
before use. It SHALL also retain the exact shared Claim-to-Evidence-Slice link.
The ordered scan SHALL apply `max_candidates` before source revalidation and
report truncation with a stable reason. `max_candidates` SHALL be between 1 and
the protocol ceiling of 10,000.
Fast and AsOf SHALL recompute and match the sole Evidence Slice identity and
typed Fact identity from normalized stored fields. They SHALL require the exact
source Pack/profile, deterministic generator, fixed input/output contracts,
declaration digest, derivation kind/depth/parent/rule, and exactly one shared
Slice/link. A well-formed 32-byte identifier SHALL NOT be trusted by shape
alone. The generator signature SHALL use a collision-safe length-prefixed
binding of projector, extraction, normalization, and rule-set versions.

One `(pack_id, pack_version, lens_id, lens_version)` SHALL acquire at most one
Lens-run declaration digest globally across spaces and profiles. The reserved
typed-fact digest SHALL additionally bind the normalized fact-predicate and
fact-role sets and the complete ordered inference-policy body. Its restricted
writer SHALL establish that run contract before output writes; general Claim
and public Lens-coverage ingress SHALL reject the reserved Lens ID.

#### Scenario: Shared fact evidence is missing or the candidate bound is hit

- **WHEN** a fact's exact shared Slice/link is absent or more ordered facts
  match than `max_candidates`
- **THEN** missing evidence cannot support a result
- **AND** only the bounded prefix is revalidated with `max_candidates` reported

#### Scenario: A matching fact is outside the permitted scope

- **WHEN** an out-of-scope or wrong-profile fact is otherwise a better exact
  match than an in-scope fact
- **THEN** the out-of-scope fact is absent from candidates and final results

#### Scenario: A source facet is replaced

- **WHEN** a newer canonical facet event replaces the fact's source
- **THEN** Fast retrieval excludes the old fact
- **AND** an AsOf query before replacement can still return it

### Requirement: Candidate authority and visible explanation

Fact results SHALL be labeled candidate projection evidence and SHALL report
the matched predicate, source turn/span, derivation depth and rule, policy
versions, confidence, and the exact completed Lens projection watermark. A
canonical-only evidence request SHALL NOT treat a typed fact as canonical
support.

#### Scenario: Candidate fact cannot satisfy canonical-only evidence

- **WHEN** a Fact lane request requires canonical assertions only
- **THEN** the request is rejected as an ambiguous authority combination
- **AND** no fact result is returned as canonical evidence
