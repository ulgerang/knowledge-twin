# Domain Pack Protocol

Status: Protocol v1 and coding/fiction reference integrations implemented

## Purpose

A Domain Pack maps domain meaning and external sources onto the domain-neutral Knowledge Twin kernel.

The kernel knows identity, events, state facets, scopes, assertions, relations, provenance, indexes, and query execution. A Pack knows what those structures mean in coding, fiction, or another domain.

A Pack may live in another repository or process. It integrates through the versioned public event and query protocol and never writes PostgreSQL tables directly.

## Pack Manifest

Each Pack declares:

- stable pack ID and semantic version
- one or more namespace URIs
- supported entity, event, relation, and state-facet types
- optional namespaced fact predicates, roles, and bounded subtype/inverse rules
- optional exact Lens declarations with source facets, output predicates,
  input/output contracts, execution kind, and kernel-capped per-slice/per-batch
  bounds; the complete declaration is fingerprinted for run/Claim matching
- validation constraints
- authority and promotion policy
- ingest adapters
- query vocabulary and lane policy
- migrations
- optional OKF profile

One Pack/Lens ID/version natural key can register only one Lens-run declaration
fingerprint globally across spaces and profiles. A competing Claim fingerprint
may remain a distinguishable disposable row, but cannot borrow completeness or
establish a second run. For the reserved typed-fact Lens, the fingerprint also
binds the normalized fact-predicate and fact-role sets and the complete ordered
inference-policy body, including rules and bounds.

Example conceptual manifest:

~~~yaml
id: coding.external.gdc
version: 0.1.0
namespaces:
  - code:
  - gdc:
authority_policy: coding-external-gdc/v1
query_policy: coding-external-gdc/default
~~~

This is illustrative, not an implemented file format.

## Event Envelope

All adapters submit a common envelope:

~~~json
{
  "event_id": "stable-id",
  "idempotency_key": "source-specific-key",
  "space": "project-a",
  "profile": "coding.external.gdc",
  "scope": "project:a",
  "entity": "gdc:node:AuthService",
  "event_type": "code.observation.recorded",
  "payload_version": 1,
  "payload": {},
  "occurred_at": "RFC3339",
  "source": {
    "kind": "git",
    "uri": "repo://project-a",
    "revision": "commit-sha"
  },
  "provenance": {
    "method": "deterministic-adapter",
    "actor": "gdc-sentinel",
    "confidence": 1.0
  }
}
~~~

## Foundation Wire Contract

The Phase 2 public package is `twin-domain-sdk`. It depends on `twin-core` and
serialization/version libraries only; it does not depend on PostgreSQL, SQLx,
`twin-storage-postgres`, or a producer product.

Protocol version 1 defines:

- `PackManifest`: pack identity and semantic version, supported kernel range,
  owned profiles and namespace prefixes, declared vocabulary, optional bounded
  fact policy and Lens contracts, authority and query policy IDs, and ordered
  migration declarations
- `PackEventSubmission`: protocol version, pack reference, and one validated
  domain-neutral kernel `EventEnvelope`
- `PackQueryEnvelope`: protocol version, pack reference, request ID, target
  space and profiles, consistency boundary, bounded result limit, and a
  versioned query payload
- `CompatibilityReport`: deterministic acceptance or rejection reasons for
  protocol, kernel, pack, profile, namespace, and migration compatibility

An external adapter translates its product record into one or more
`PackEventSubmission` values before calling Knowledge Twin. The public event
contains no SQL, table, pool, transaction, or projection-store capability.
Knowledge Twin validates both the Pack contract and the inner kernel envelope
before the PostgreSQL authority layer commits it.

Candidate projection sinks likewise require the exact manifest reference.
Lens coverage identities and eligible source events are bound to its Pack ID
and version; an event produced by another attached Pack cannot satisfy that
coverage proof.

Representative OpenSpec, external structure, Git, and test-report JSON files
are compatibility fixtures. They are not adapters and do not introduce a
runtime dependency on the products that produced equivalent records.

## Required Pack Operations

A Pack must be able to:

1. register or migrate its namespace and declared types
2. map external records to idempotent events
3. validate domain-specific constraints
4. propose candidate assertions
5. promote, retire, or retract assertions through explicit events
6. contribute query vocabulary and retrieval lane weights
7. explain authority and freshness for its results
8. provide deterministic fixtures

A Pack must not:

- write PostgreSQL or projection-store tables directly
- mutate prior events
- bypass namespace isolation
- mark inference canonical without policy evidence
- make another Pack's data visible without permission
- require OKF files at query time

## Mixed Profiles

A space may attach multiple Packs.

Example:

~~~yaml
space: game-project-a
profiles:
  - coding.external.gdc
  - fiction.worldbuilding
~~~

Identity rules:

- Pack-local identities remain namespaced.
- Cross-domain equivalence is an explicit relation, not an ID collision.
- A bridge relation such as fiction:QuestA code:implementedBy gdc:QuestRuntime records provenance.
- Removing one profile retires its active projections without deleting shared history.

## External Coding Integration

External sources (adapters remain outside this repository):

- OpenSpec for approved product intent and acceptance
- Structure/GDC machine JSON for structural observation
- Git for revision and change evidence
- test and runtime reports for deterministic verification
- GDC Sentinel for collection and reconciliation (if used)

An implemented reference fixture lives at `examples/domain-packs/coding-external/`.
It contains a protocol-v1 `PackManifest` and a checked-in JSON flow of 17
`PackEventSubmission` values covering bootstrap, request, design, observation,
verification (with deterministic promotion), supersession, and an explicit
`code:impacts` relation. These are deterministic compatibility fixtures, not
adapters. Each external producer receives only `twin-domain-sdk` data contracts
and has no SQL, pool, table, or canonical-write capability.

Pack-owned coding state facets may include:

- requested
- designed
- implementing
- observed
- verified
- blocked
- superseded

These are Pack vocabulary, not kernel fields.

## Fiction Pack

An implemented reference fixture lives at
`examples/domain-packs/fiction-reference/`. It covers story-time facets at
multiple manuscript revisions, agent-inferred candidate assertions, earlier
canon that is human-promoted then retracted by contradicting scene evidence,
replacement canon, and an explicit `fiction:implemented_by` bridge relation
to the coding-external component entity. Authority order: author-approved >
current manuscript > planning/agent inference.

The `fiction_mixed` integration test appends both coding-external and
fiction-reference flows to the same space, then verifies cross-profile
isolation, negative cross-profile promotion rejection, and that no
fiction-specific vocabulary appears in kernel or storage code.

## Pack Compatibility

Pack versions must declare:

- compatible kernel protocol range
- migration from the previous Pack version
- whether existing canonical assertions remain valid
- whether indexes require rebuilding

The kernel must reject an incompatible Pack rather than partially loading it.

## Persistence Rule

Domain Packs emit events and queries through the public protocol.

- PostgreSQL commits canonical events and state.
- Optional semantic, ontology, or graph stores consume projections only; declared Pack vocabulary does not require one.
- A Pack cannot choose a second canonical database.
- Projection candidates are revalidated against PostgreSQL before return.
