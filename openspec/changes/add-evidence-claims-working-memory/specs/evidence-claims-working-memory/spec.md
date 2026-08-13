## ADDED Requirements

### Requirement: Exact rebuildable evidence slices

The system SHALL represent an Evidence Slice only as a disposable reference to
an exact canonical string-facet event and valid UTF-8 byte range. It SHALL
report the source binding, segmentation contract, source and excerpt digests,
and projection boundary, and SHALL NOT treat a copied projection body as
authority.
Stable identity and replay equality SHALL use PostgreSQL-JSONB-equivalent
normalization for JSON metadata and endpoint values, including object-key order
independence and numeric equality such as `1 == 1.0`. Temporal identity SHALL
use the PostgreSQL `TIMESTAMPTZ` UTC-microsecond round trip, and a half-open
interval SHALL remain positive after that normalization.

#### Scenario: The same source supports multiple interpretations

- **WHEN** two declared Lenses interpret the same Evidence Slice differently
- **THEN** the slice is stored once and both candidate Claims reference it
- **AND** the canonical source event is unchanged

#### Scenario: A slice is replayed with different content

- **WHEN** a stable slice identity is replayed with a different source,
  segmentation contract, span, or digest
- **THEN** the projection batch is rejected atomically as a mismatch

#### Scenario: Identical evidence is replayed at a later boundary

- **WHEN** an identical Evidence Slice or Claim is replayed after its original
  projection boundary
- **THEN** its stable identity and content remain unchanged
- **AND** its earliest AsOf eligibility is preserved

### Requirement: Typed candidate Claims and unresolved Referents

The system SHALL support Claim endpoints that explicitly distinguish canonical
Entities, scoped unresolved Referents, versioned Concepts, and Literals.
Referent resolution and all Claims SHALL remain candidate projection evidence.
Contradictory Claims SHALL coexist unless canonical event policy separately
promotes or retires an assertion.
General Claim ingress in this slice SHALL accept only `extracted` Claims at
depth zero. Derived kind/depth/parent/rule structure is reserved to the
restricted typed-fact writer.

#### Scenario: Ambiguous mentions remain separate

- **WHEN** two Evidence Slices contain the same normalized mention without
  deterministic identity evidence
- **THEN** their Referents remain distinct candidate identities
- **AND** neither is silently merged into a canonical Entity

#### Scenario: Contradictory Claims are projected

- **WHEN** two valid Lenses emit incompatible Claims from eligible evidence
- **THEN** both Claims and all evidence links remain queryable
- **AND** confidence or Lens output does not canonicalize either Claim

### Requirement: Declared and bounded Lens execution

Every projected Claim SHALL match an exact Pack-declared Lens ID/version,
source facet, output predicate, contract version, execution kind, and output
bound. Pack declarations SHALL remain within kernel-wide output caps. The
per-slice bound SHALL apply cumulatively across replay and multiple batches for
the same exact Pack/Lens/generator contract. Undeclared, cross-profile,
over-budget, or version-mismatched output SHALL be rejected atomically.
Claims and coverage runs SHALL bind the same canonical digest of every
behavior-affecting Lens declaration field.
One `(pack_id, pack_version, lens_id, lens_version)` natural key SHALL acquire
at most one Lens-run declaration digest globally across spaces and profiles.
A Claim carrying another digest may remain a distinguishable disposable row,
but it SHALL NOT borrow completeness or establish a competing run.
Each Claim SHALL reference between 1 and 64 distinct Evidence Slices. Declared
per-slice and per-batch Lens limits SHALL be between 1 and the kernel ceiling
of 10,000 Claims.

#### Scenario: A Pack mutates a declaration without changing its version

- **WHEN** a Claim was emitted under a different execution kind, vocabulary,
  source set, or fan-out declaration than a completed run with the same names
- **THEN** the Claim cannot borrow that run's completeness
- **AND** the competing Claim fingerprint remains distinguishable but cannot
  establish a second Lens run in any space or profile

#### Scenario: A Lens exceeds its fan-out bound

- **WHEN** a projection emits more Claims per slice or batch than its declared
  bound
- **THEN** no slice, Referent, Claim, evidence link, or watermark from that
  batch is committed

#### Scenario: A Lens splits fan-out across batches

- **WHEN** multiple batches would cumulatively emit more Claims for one
  Evidence Slice than the exact Lens permits
- **THEN** the overflowing batch is rejected atomically
- **AND** an exact replay does not consume the bound again

### Requirement: Honest Lens coverage and rebuild

A complete Lens watermark SHALL advance only after one captured run records
coverage for every eligible declared source event through its canonical high
watermark, including sources that emit zero Claims. Partial coverage SHALL be
visible and SHALL NOT be reported as complete freshness. Fixed source,
segmentation, Lens, generator, and policy versions SHALL rebuild equivalent
projection identities and contents.

#### Scenario: One source is missing from a run

- **WHEN** a run projects only part of the eligible sources in a profile
- **THEN** finalization is rejected or remains incomplete
- **AND** its Lens watermark does not claim complete coverage

#### Scenario: Another Pack has a matching source facet

- **WHEN** an event from another Pack has the same space, profile, and source
  facet as a Lens run
- **THEN** it is absent from that run's eligible source count
- **AND** it cannot be recorded as coverage for that run

#### Scenario: The interpretation projection is rebuilt

- **WHEN** Evidence Slices, Referents, Claims, links, coverage rows, and their
  watermark are deleted and rebuilt from fixed canonical inputs
- **THEN** normalized projection state is equivalent
- **AND** canonical event, assertion, and relation history is unchanged

### Requirement: Bounded ephemeral Working Memory

The system SHALL assemble Working Memory only from explicitly selected exact
Pack and Lens versions and PostgreSQL-eligible Claims. Fast and AsOf SHALL
revalidate source Pack, facet selection, digests, scope, profile, type,
lifecycle, temporal boundary, and typed endpoints before return. The view
SHALL expose profile, exact Pack and Lens policy, candidate authority, each
Claim and Evidence Slice row boundary, completeness, and Lens watermarks and
SHALL NOT be persisted as canonical or task-specific authority.
Before return, Working Memory SHALL recompute and match every admitted Evidence
Slice, Referent, generic Claim, and reserved typed Fact identity from its
normalized persisted fields. It SHALL exclude rows with a mismatched generator,
input/output contract, declaration digest, evidence-link set, or reserved
typed-fact Lens/marker pairing. A well-formed identifier is not trusted by
shape alone.
Requests SHALL contain at most 64 target profiles, 1,024 permitted scope roots,
16 selected Lenses, a 256-UTF-8-byte task key, 10,000 candidates, and 1,000
selected Claims. Inputs above a protocol ceiling SHALL be rejected before
query execution; runtime exhaustion within a valid budget SHALL be reported by
stable truncation reasons.

#### Scenario: Two Packs declare the same Lens contract

- **WHEN** one Working Memory request selects both exact Pack references with
  otherwise identical Lens, generator, and contract versions
- **THEN** each Claim is admitted and labeled only by its own Pack's run
- **AND** one Pack's complete run cannot admit evidence from the other Pack

#### Scenario: A current source is replaced

- **WHEN** a newer canonical facet event replaces a Claim's source
- **THEN** Fast Working Memory excludes the old Claim
- **AND** AsOf before the replacement can reconstruct it

#### Scenario: A Referent backing source is replaced

- **WHEN** a Claim remains current but one of its Referent endpoints points to
  an Evidence Slice whose source has been replaced
- **THEN** Fast Working Memory excludes the Claim
- **AND** AsOf before replacement can still revalidate the Referent endpoint

#### Scenario: A Claim is outside the permitted boundary

- **WHEN** a matching Claim belongs to a wrong profile, outside scope, or
  ineligible source Entity
- **THEN** it is absent from the Working Memory view

#### Scenario: Working Memory is repeated

- **WHEN** the same request is executed at fixed versions and watermark
- **THEN** Claim order and evidence are deterministic
- **AND** no persistent task-memory or canonical row is created

#### Scenario: Invalid early candidates consume a bounded scan

- **WHEN** early ordered Claims fail final source revalidation
- **THEN** later valid Claims may fill the result up to the candidate budget
- **AND** candidate, Claim, or explanation truncation is reported by stable
  reason codes without returning partially validated evidence

### Requirement: Typed-fact compatibility uses Claims

The typed-fact writer and Fact query lane SHALL use the same Evidence Slice and
Claim projection as general Lenses. They SHALL NOT write or merge results from
a second fact interpretation store. Existing bounded inference, source
evidence, Fast, AsOf, scope, profile, and candidate-authority behavior SHALL be
preserved.
General Claim ingress and public Lens run, coverage, and finalization ingress
SHALL reject the reserved typed-fact Lens ID. The restricted typed writer SHALL
require the exact internal compatibility marker; a reserved Lens without that
marker, or a generic Lens carrying it, SHALL be excluded from Working Memory.

#### Scenario: A typed fact is queried after migration

- **WHEN** an existing `FactProjectionBatch` is projected and queried
- **THEN** its extracted and derived evidence is represented by Claims
- **AND** the Fact response remains behaviorally compatible
- **AND** no separate typed-fact row is written

#### Scenario: Candidate evidence is requested as canonical

- **WHEN** Working Memory or the Fact lane is combined with a canonical-only
  evidence requirement
- **THEN** the request is rejected
- **AND** no Claim is presented as canonical support
