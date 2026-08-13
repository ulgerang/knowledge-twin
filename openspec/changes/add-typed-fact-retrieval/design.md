## Context

The semantic-memory projection stores bounded text units and embeddings, but it
does not represent subject, predicate, object, role, state, or event-time as
queryable values. The complete benchmark evidence includes implicit role/action
misses that neither lexical matching nor a single embedding score resolves.

Knowledge Twin already requires domain meaning to remain in Domain Packs,
PostgreSQL to remain the only canonical authority, and every search projection
to be disposable and revalidated. Typed facts therefore belong in a new
projection and retrieval capability, not in canonical assertion tables and not
inside the embedding-specific adoption change.

## Goals / Non-Goals

**Goals:**

- store domain-neutral, source-bound typed facts without canonicalizing them;
- execute only Pack-declared subtype and inverse rules under fixed bounds;
- retrieve exact fact constraints inside PostgreSQL hard filters;
- support current and historical source-facet validity;
- expose exact source turn/span, derivation, policy, and watermark evidence;
- make deletion and rebuild deterministic for fixed inputs and versions.

**Non-goals:**

- no model-based fact extractor in the first vertical slice;
- no automatic assertion proposal or promotion;
- no arbitrary Datalog, SQL rules, RDF/OWL reasoner, SPARQL, or transitive
  closure;
- no cross-profile inference or independently writable graph store;
- no claim that this slice passes the LongMemEval quality gate.

## Decisions

### New change boundary

This is a separate OpenSpec change. The semantic-memory change mentions a
later candidate-fact extractor but defines no schema, Pack rule declaration,
query lane, inference behavior, or acceptance contract. Its remaining tasks
are operational measurement and the complete benchmark gate.

### Pack-owned vocabulary and rules

`PackManifest` gains backward-compatible fact-predicate vocabulary and an
optional versioned inference policy. Every fact predicate, rule ID, type, and
inverse predicate is namespaced by a manifest prefix. Subtype types must be
declared entity types and inverse predicates must be declared fact predicates.

The first engine supports:

- `subtype`: from a fact whose declared type predicate has object `child`,
  derive the same fact with object `parent`;
- `inverse`: swap subject and object for a declared predicate and emit the
  declared inverse predicate.

Expansion is deterministic, de-duplicated, and bounded by manifest maximum
depth and derived-fact count. Derived facts retain their source fact and rule
identity. Rules cannot cross a profile and model output cannot create rules.

### Candidate fact model

One projection row contains:

- stable fact ID, space, profile, and source entity;
- JSON subject and object values, namespaced predicate and optional role;
- generic state (`affirmed`, `negated`, or `uncertain`);
- optional half-open event-time start/end;
- exact source facet event, source digest, turn ordinal, role, and UTF-8 byte
  span with excerpt digest;
- projector, extraction, normalization, and rule-set versions;
- candidate confidence, derivation kind/depth, parent fact ID, and rule ID;
- projected ledger sequence.

Stable IDs include the normalized fact content, source binding, policy
versions, and derivation kind, depth, parent, and rule identity. JSON content
uses PostgreSQL JSONB equality, and temporal content uses the PostgreSQL UTC
microsecond round trip. Confidence is candidate metadata and may only provide
a deterministic secondary rank; it is never authority.

### Restricted projection sink

`TypedFactProjectionStore` follows the semantic sink pattern and exposes only
typed-fact and watermark writes. It verifies the exact canonical string-facet
event, source digest, UTF-8 span, Pack/profile/rule compatibility, policy
bounds, and projected watermark. It cannot append events or write assertions
or canonical relations.

Projection replay with an existing stable ID but different normalized content
or evidence-link set is rejected. Typed facts use the same Evidence Slice
identity contract as general Claims, so an identical source segment is stored
once. Replaying a fixed fact at a later boundary retains its earliest AsOf
eligibility. Deleting fact rows and their Lens coverage loses no canonical
data.

### Declared compatibility Lens

The compatibility writer requires the Pack to declare the reserved
`compat:typed-fact` Lens at its exact version, fixed input/output contracts,
and deterministic execution kind. Source facets, output predicates, per-slice
fan-out, and per-batch fan-out are enforced against the fully expanded fact
set. General Claim ingress cannot write this reserved Lens.

The reserved Lens digest additionally binds normalized fact-predicate and
fact-role sets and the complete ordered inference-policy body, retaining rule
order. A Pack/Lens natural key can establish only one run digest globally
across spaces and profiles. The restricted writer establishes that contract
before output writes; public general Claim and Lens-coverage ingress rejects
the reserved ID.

One deterministic generator signature binds projector, extraction,
normalization, and rule-set versions. Coverage and freshness therefore cannot
be borrowed from a run produced by a different fact policy. Sources that emit
zero facts still record coverage. Version tuples use a length-prefixed
canonical hash rather than delimiter concatenation. Projection and
finalization serialize each exact source/run and prove that its complete
persisted Claim/Slice/link output set equals the normalized batch output before
coverage advances. Before coverage, bounded batches may accumulate unique
output. Recording coverage freezes the exact source Fact-ID set, including an
empty set; every later projection or finalization is exact replay only even
while the overall run remains incomplete. A typed-only proof row stores the
sorted set and protected Claim/Slice membership under the generic coverage
row. Query paths recompute run readiness from eligible coverage and that proof,
so partial disposable-projection loss fails stale/incomplete rather than
borrowing the persisted `complete` bit.

### Fact query lane

`twin-query` adds `LaneKind::Fact` and versioned terms for predicate, optional
subject/object/role/state/event-time constraints, and maximum derivation depth.
Namespaced values and policy bounds are validated before storage execution.

Fast and AsOf resolve the normal PostgreSQL eligibility set first. Fact SQL can
only rank source entity IDs already present in that set. Exact matches rank
before deeper derivations, then by confidence and stable fact identity.
Deterministic reciprocal-rank fusion combines the lane with existing lanes.
The ordered SQL scan admits at most `max_candidates` plus one truncation
sentinel, and every admitted fact must retain its exact common Evidence Slice
and sole evidence link.

Fast and AsOf recompute both that Slice ID and the typed Fact ID from normalized
stored fields. They require the exact source Pack/profile, length-prefixed
four-version generator, fixed input/output contracts, Lens digest, and
derivation kind/depth/parent/rule; byte length alone never authenticates an ID.

### Final source revalidation

Before a fact candidate can influence a returned result, PostgreSQL must prove:

- the source event matches space, profile, entity, facet, and ledger sequence;
- Fast uses the current facet event, while AsOf uses the latest facet event at
  or before the resolved boundary;
- the source body digest, UTF-8 turn/span, and excerpt digest still match;
- projector, extraction, normalization, rule-set, and derivation bounds match
  the request;
- generator, fixed input/output contracts, Lens digest, sole Slice ID/link,
  and typed Fact ID recompute exactly;
- the optional event-time interval satisfies the request;
- the final entity remains eligible after fusion.

The result labels fact support `candidate_projection` and reports source,
derivation, confidence, policy, and watermark evidence.
`canonical_assertions_only` never turns fact support into canonical evidence;
a Fact lane request with that flag is rejected to prevent ambiguous authority
semantics.

### Freshness and rebuild

Fact freshness comes only from the exact completed compatibility Lens run and
its watermark; there is no independent typed-fact freshness authority. Fast
may return a partial or stale projection with visible lag. AsOf clamps the
completed Lens watermark to the resolved boundary. Fresh can claim fact
freshness only when reconciliation is followed by configured fact-projector
catch-up; the first slice otherwise returns the existing explicit unavailable
outcome.

## Risks / Trade-offs

- Pack manifests grow a rule surface; strict namespacing and small rule kinds
  keep it reviewable.
- JSON subject/object equality is sufficient for the first exact lane but may
  require measured indexes later.
- Source text currently carries turn structure inside a string facet; the
  projection therefore records an explicit ordinal/role/span contract rather
  than assuming a universal transcript schema.
- Precomputed inference can grow; hard depth/count limits and stable
  de-duplication prevent unbounded closure.
- The first slice proves storage and retrieval correctness, not extraction
  accuracy or benchmark benefit.
