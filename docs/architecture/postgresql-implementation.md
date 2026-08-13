# PostgreSQL Implementation Contract

Status: Accepted for Phase 1

## Package Boundary

`twin-core` owns storage-independent identities, event envelopes, kernel event
payloads, lifecycle enums, provenance values, validation, and repository
traits. It contains no SQLx types and no coding or fiction vocabulary.

`twin-storage-postgres` owns SQL migrations, SQLx row mapping, transaction
boundaries, replay, projections, and PostgreSQL integration-test support.

No producer or Domain Pack receives a pool, transaction, table name, or
storage-internal API.

## Canonical Commit Input

The Phase 1 internal commit path accepts a validated domain-neutral envelope
with:

- stable event ID
- producer ID and idempotency key
- space, optional scope, optional entity, and profile namespace
- kernel event type and versioned JSON payload
- occurred time
- source identity and source revision
- provenance actor, method, and optional confidence

The storage layer calculates a deterministic payload digest over the accepted
envelope. Recorded time and ledger sequence are assigned by PostgreSQL.

## Public Protocol Commit Boundary

Phase 2 makes `PackEventSubmission` from `twin-domain-sdk` the supported public
commit input. PostgreSQL records its protocol version and pack ID/version with
the immutable event. The idempotency digest and outbox payload cover the full
public submission, so changing pack or protocol metadata while reusing an
idempotency key is a conflict.

`PostgresStore` validates the manifest and submission before opening the
canonical transaction. Its raw `EventEnvelope` append routine is internal to
the storage package. External producers receive no SQLx pool, PostgreSQL
transaction, migration, or table capability through `twin-domain-sdk`.

## Idempotency Algorithm

The transaction serializes concurrent attempts for the same producer and
idempotency key. If a receipt exists:

- the same digest returns the original receipt without appending an event
- a different digest returns an idempotency conflict

Otherwise the transaction appends the event, receipt, provenance references,
canonical mutations, and outbox record and commits them together.

The public batch path accepts 1–256 ordered submissions under one manifest and
reuses the same transaction-scoped append routine. Protocol validation occurs
before opening the transaction; event application, receipts, provenance,
outbox rows, and watermarks commit together. Any failure leaves no event from
that batch committed, while an exact retry returns the original ordered
receipts.

## Initial PostgreSQL Records

Canonical records:

- events and event payload digests
- idempotency receipts
- sources and source revisions
- event provenance
- assertion and relation lifecycle history
- containment history
- outbox records

Rebuildable records:

- current scopes and canonical parents
- current entity state facets
- active assertions and relations
- recursive or closure projections
- tag and FTS documents
- projection watermarks

Canonical history rows are never deleted by projection rebuild operations.

The experimental semantic projection adds two disposable tables in migration
0002: `semantic_memory_units` and `semantic_memory_embeddings`. Units point to
the exact canonical facet event that produced them and carry source and unit
digests, projector version, unit policy, occurrence time, and watermark.
Embeddings carry provider, model, exact revision, dimension, normalization,
input digest, and watermark. A restricted `SemanticProjectionStore` exposes no
canonical event/assertion/relation write method. Deleting both tables loses no
canonical data, and replay of one exact model revision with different vector
bytes is rejected.

The evidence/Claim change adds disposable Evidence Slice, Referent, Claim,
link, and Lens-coverage projections. The typed-fact API is a compatibility
writer and `typed_facts` view over Claims under its declared compatibility
Lens, not a second fact table. Its restricted store validates the exact
canonical string-facet event and UTF-8 source span, executes only Pack-declared
versioned subtype and inverse rules, and exposes no canonical event, assertion,
or relation mutation. Fast and AsOf fact queries reuse the normal PostgreSQL
eligibility and final evidence paths. Deleting these projections loses no
canonical data.

Projection identities canonicalize JSON as PostgreSQL JSONB does, including
object-key order independence and numeric equality such as `1 == 1.0`.
Temporal identity uses UTC whole microseconds measured from PostgreSQL's
2000-01-01 epoch; persisted timestamps use that round-trip value, and an
interval that collapses at microsecond precision is rejected.

Lens run identities and coverage are bound to the declaring Pack ID and
version as well as the profile, Lens, generator, contracts, source facets, and
captured boundary. Claims and runs share a canonical digest over the complete
behavior-affecting Lens declaration, so a mutated declaration cannot borrow an
older run. Matching facet events from another Pack cannot satisfy a run.
For one `(pack_id, pack_version, lens_id, lens_version)` natural key, at most
one Lens-run declaration digest may exist globally across spaces and profiles.
A Claim with a competing digest can remain an orphaned disposable projection,
but it cannot borrow completeness or create a competing run.
Per-slice fan-out is enforced cumulatively under transaction locks, not merely
within one batch. Evidence Slice and Claim rows retain the earliest identical replay
boundary for AsOf eligibility; complete freshness is a separate, exact Lens
run watermark. The reserved typed-fact Lens uses a collision-safe generator
signature over projector, extraction, normalization, and rule-set versions,
and its digest additionally binds normalized fact predicates and roles plus
the complete ordered inference-policy body. Its restricted writer establishes
the run contract before output writes. Once a source coverage row is recorded,
that source's exact Fact-ID set, including an empty set, is frozen and only
exact replay is accepted. Finalization requires the exact persisted
Claim/Slice/link output set. General Claim and public Lens-run/coverage ingress
cannot write the reserved Lens. A typed-only coverage proof stores the sorted
exact Fact-ID set and protected Claim/Slice membership. Reads recompute run
readiness rather than trusting the stored `complete` bit, so partial proof or
projection loss cannot advertise complete freshness.

Fast, AsOf, and Working Memory do not trust a 32-byte identifier by shape.
They recompute applicable Evidence Slice, Referent, generic Claim, and reserved
typed-Fact identities and require exact generator, input/output contract,
declaration digest, evidence-link, and reserved marker agreement before return.

## Kernel Event Vocabulary

Phase 1 implements only domain-neutral structural events:

- space registration
- scope creation and movement
- entity registration and state-facet update
- assertion proposal, promotion, retirement, and retraction
- relation activation and retirement

Coding request states and fiction canon states are profile payload values, not
kernel enum variants or columns.

## Scope Concurrency

Containment mutations for a space are serialized in PostgreSQL. A recursive
query rejects a proposed parent when it is the scope itself or any descendant.
Moving a scope closes the prior containment interval and opens a new interval;
it never rewrites the old parent row.

Secondary membership is represented as a versioned relation and does not
participate in canonical-parent traversal.

## Assertion Lifecycle

Assertions have explicit candidate, canonical, retired, and retracted states.
A proposal creates candidate state. Only a promotion event carrying human
approval or Pack-declared deterministic verification evidence can create
canonical state. Retirement and retraction retain all prior rows and event
links.

Canonical-only queries exclude candidates by construction.

## Replay and Rebuild

Replay orders events by PostgreSQL ledger sequence, decodes the stored kernel
event version, and deterministically reconstructs rebuildable state. Rebuild
runs in an isolated transaction or staging schema and replaces projections only
after successful replay.

Tests compare normalized pre-rebuild and post-rebuild state, active assertions,
active relations, scope paths, and watermarks.

## Phase 1 Evidence

Phase 1 is implemented with real PostgreSQL 17 tests proving:

- identical and conflicting idempotency retries
- full rollback after an injected interruption
- immutable correction history
- candidate/canonical separation
- recursive descendants and cycle rejection
- scope-move history
- versioned relation retirement
- as-of event and time reconstruction
- deletion and deterministic rebuild of every Phase 1 projection

Direct evidence lives in:

- `crates/twin-core/src/` unit tests for domain validation and lifecycle rules
- `crates/twin-storage-postgres/src/lib.rs` migration invariant tests
- `crates/twin-storage-postgres/tests/append_contract.rs` for atomic append,
  idempotency, lifecycle, recursion, FTS, and immutable records
- `crates/twin-storage-postgres/tests/rebuild_query.rs` for full projection
  rebuild equivalence, rollback, historical boundaries, watermarks, and paths
