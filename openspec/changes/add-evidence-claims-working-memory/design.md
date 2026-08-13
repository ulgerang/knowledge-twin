## Context

Canonical PostgreSQL events preserve authoritative history. Semantic memory
units preserve retrievable text fragments, while the current typed-fact work
adds one useful structured interpretation. Neither is a sufficient general
memory model: the same evidence may support competing or task-specific
interpretations, mentions may not resolve to canonical entities, and useful
schemas may stabilize only after repeated use.

The typed-fact work is present only in the current unshipped dirty tree. This
change therefore replaces its physical fact-specific projection before
deployment while preserving its public compatibility behavior.

## Goals / Non-Goals

**Goals:**

- preserve exact immutable-event slices without copying an authoritative body;
- represent Entity, unresolved Referent, versioned Concept, and Literal claim
  endpoints without silently merging identities;
- retain contradictory candidate Claims with Lens, generator, evidence,
  confidence, derivation, valid-time, and freshness metadata;
- assemble a deterministic bounded Working Memory view from explicitly chosen
  Lenses after PostgreSQL hard-filter and source revalidation;
- keep typed facts as a compatibility view over the same Claim rows;
- prove complete versus partial Lens coverage honestly.

**Non-goals:**

- no learned or model-selected Lens routing;
- no automatic schema or ontology induction;
- no automatic Referent-to-Entity merge or canonical promotion;
- no arbitrary rule language, RDF/OWL/SPARQL/Datalog runtime, or external
  graph authority;
- no cross-profile inference;
- no LongMemEval quality claim from this structural slice.

## Decisions

### Evidence is preserved before interpretation

An Evidence Slice points to one canonical string `entity_state_facet_set`
event. It records space, profile, source entity, facet, ledger sequence,
segmentation version, segment metadata, a valid UTF-8 byte range, and source
and excerpt digests. The projection does not store an authoritative copy of
the source text. Fast and AsOf reads reconstruct and rehash the text from the
event ledger.

Stable slice identity includes the source binding, segmentation version,
segment metadata, and byte range. Replaying the same identity with different
content is a collision error. Replaying identical evidence or Claim content at
a later captured boundary retains the earliest submitted projection boundary,
so a rebuild order cannot hide an otherwise eligible earlier AsOf view. Lens
run coverage, not this row-level eligibility boundary, is the completeness
watermark.

JSON identity follows PostgreSQL JSONB equality, so object-key order and
numeric representations such as `1` and `1.0` do not fork an identity.
Temporal identity follows PostgreSQL's UTC-microsecond `TIMESTAMPTZ` round
trip; intervals that cease to be positive at that precision are invalid.

### Referents do not silently become entities

A Referent is a scoped candidate identity for a normalized mention in an
Evidence Slice. It may carry a candidate Entity link, but that link remains
projection evidence. Two ambiguous mentions may coexist. A canonical Entity
is changed only through the existing event protocol.

### Claims are the only writable interpretation projection

A Claim contains typed subject and object endpoints:

- `entity`: a canonical `EntityId` that is revalidated;
- `referent`: a projected Referent identity from the same space and profile;
- `concept`: a namespaced identifier plus explicit concept version;
- `literal`: a JSON value.

It also contains a namespaced predicate, generic state, optional half-open
valid-time interval, confidence, Lens and generator versions, derivation
metadata, one or more Evidence Slice links, and a projected ledger sequence.
Claims are always `candidate_projection`; neither confidence nor a Lens can
promote an assertion.
General Claim ingress accepts only `extracted` at depth zero in this slice;
derived kind/depth/parent/rule structure is owned by the restricted typed-fact
writer.

Claim identity includes normalized interpretation content, Lens and generator
versions, derivation identity, and evidence identities. Confidence is excluded
from identity so an exact replay with changed confidence is rejected instead
of creating a competing identity accidentally.

### Lenses are bounded declarations, not executable ontology plugins

A Domain Pack declares each Lens ID/version, source facets, supported output
predicates, input/output contract versions, execution kind, and per-slice and
per-batch claim limits. All vocabulary is namespaced and profile-local. The
kernel validates emitted projection data against this declaration, but does
not load arbitrary Pack code or model-produced rules.

A Lens run identity and every Working Memory Lens selection also bind the
declaring Pack ID and version. The kernel never infers Pack ownership from a
namespace string. Eligible
coverage and submitted coverage rows must come from that exact Pack reference;
an otherwise matching event from another Pack cannot inflate or satisfy the
run.

Claims and runs also store the same canonical fingerprint of every
behavior-affecting declaration field: execution kind, source facets, output
predicates, input/output contracts, and fan-out bounds. Changing a manifest
body without changing its Pack/Lens version cannot borrow an earlier complete
run.

The natural Pack/Lens ID/version key admits one Lens-run digest globally across
spaces and profiles. General Claim projection can preserve a competing digest
as an orphaned candidate row, but that row cannot borrow completeness or
establish a second run. Restricted typed-fact projection establishes its run
contract before writing output, so a competing typed declaration fails first.

Per-slice fan-out is enforced against existing and newly submitted Claims for
the exact Pack/Lens/generator contract, under deterministic transaction locks.
Splitting output across batches cannot bypass the bound, while exact replay
does not consume it twice. Pack Lens declarations also obey a kernel-wide
10,000-Claim output cap.

The first slice requires callers to choose exact Lens versions. Routing and
schema learning are later planner capabilities.

### Typed facts are a compatibility facade

The existing `FactProjectionBatch`, bounded subtype/inverse derivation, Fact
query terms, and Fact evidence remain available. Their writer translates into
Evidence Slices and Claims under a declared typed-fact Lens, and their query
reads the same Claim projection. There is no dual write or result merge with a
separate typed-fact table.

The compatibility Lens has one reserved ID/version and fixed input/output
contracts. Its deterministic generator identity binds projector, extraction,
normalization, and rule-set versions. General Claim ingress cannot emit under
the reserved Lens, and the compatibility view requires an internal typed-fact
marker as defense in depth.

The reserved digest additionally binds the normalized fact-predicate and
fact-role sets plus the complete ordered inference-policy body. Public Lens
run, coverage, and finalization ingress also rejects the reserved ID. Working
Memory requires the reserved ID/version and marker to agree bidirectionally.

Because migration 0003 has not been deployed, its fact-specific table is
replaced by the evidence/claim schema rather than preserved as a dormant
second interpretation store.

### Projection completeness is explicit

A Lens projection run captures a canonical high watermark and records every
eligible source-facet event from its exact Pack reference, including sources
that emit zero Claims. Finalization succeeds only when PostgreSQL proves that
every declared source event through the captured boundary has a coverage row.
Partial runs remain queryable only with visible incomplete/stale status and
cannot advance the complete Lens watermark.

For typed facts, recording one source's coverage freezes that source's exact
Fact-ID set immediately, including an empty set. Before coverage, bounded
batches may accumulate unique output; afterward, projection and finalization
accept exact replay only even if the overall run is still incomplete.

### Working Memory is a read result

`WorkingMemoryRequest` contains a nonblank task key, normal hard filters,
Fast or AsOf consistency, explicit exact Pack/Lens selections, a bounded Claim
selector, and the normal query budget. PostgreSQL resolves eligible entities first, then
loads Claims and Evidence Slices, revalidates exact source text/digests and
typed endpoints, recomputes Slice, Referent, generic Claim, and reserved
typed-Fact identities, and returns a deterministic `WorkingMemoryView`.
Generator, input/output contracts, declaration digest, evidence links, and the
reserved marker must match the selected run exactly.

The view retains contradictory Claims and all supporting Lens/evidence links.
It does not store task state. Cross-Lens Claims are not collapsed merely
because predicate and object match. Candidate scanning is bounded before
source revalidation, while the Claim and serialized evidence limits are
applied afterward; stable truncation reason codes make every applied bound
visible. Every returned Claim carries its profile and exact Pack/Lens identity;
Claims and Evidence Slices expose their earliest row-level projection boundary
separately from the selected Lens run's completeness watermark.
The request is capped at 64 profiles, 1,024 scope roots, 16 Lenses, a 256-byte
UTF-8 task key, 10,000 candidates, and 1,000 Claims. One generic Claim may link
at most 64 distinct Evidence Slices.

### Temporal and authority behavior

Fast admits only Claims whose source facet event is current. AsOf admits the
latest source facet event at or before a ledger or resolved SourceRevision
boundary. Claim valid time is separate from source ledger time. Both modes
enforce space, profile, recursive scope, type, lifecycle, endpoint, and final
source eligibility. A Referent endpoint is valid only while its own exact
backing Evidence Slice also passes those source checks. A canonical-only
request cannot use Claims or Fact compatibility evidence.

## Risks / Trade-offs

- General Claims add a larger contract than facts; strict endpoint tags and
  Lens limits keep it reviewable.
- Referent resolution remains ambiguous by design; consumers must not treat a
  candidate link as identity equality.
- Contradictory Claims increase result volume; deterministic budgets and
  explicit selectors prevent unbounded task views.
- Complete coverage requires zero-output source accounting, adding projector
  bookkeeping but preventing false freshness.
- The first Working Memory API selects Lenses explicitly, so it proves the
  data and authority model but not automatic routing quality.

## Compatibility

Existing canonical migrations and public event semantics do not change. The
unshipped typed-fact schema may be replaced because no deployed migration or
runtime depends on it. Existing Fact Rust and HTTP query behavior must retain
equivalent order, source evidence, Fast replacement exclusion, and AsOf
historical recovery.
