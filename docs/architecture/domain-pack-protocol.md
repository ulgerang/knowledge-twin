# Domain Pack Protocol

Status: Proposed

## Purpose

A Domain Pack maps domain meaning and external sources onto the domain-neutral Knowledge Twin kernel.

The kernel knows identity, events, state facets, scopes, assertions, relations, provenance, indexes, and query execution. A Pack knows what those structures mean in coding, fiction, or another domain.

A Pack may live in another repository or process. It integrates through the versioned public event and query protocol and never writes PostgreSQL tables directly.

## Pack Manifest

Each Pack declares:

- stable pack ID and semantic version
- one or more namespace URIs
- supported entity, event, relation, and state-facet types
- validation constraints
- authority and promotion policy
- ingest adapters
- query vocabulary and lane policy
- migrations
- optional OKF profile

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

The exact wire schema is a Phase 1 task.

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

Proposed external sources:

- GDC machine JSON for structure
- OpenSpec for approved product intent and acceptance
- Git for revision and change evidence
- test and runtime reports for verification
- GDC Sentinel for collection and reconciliation

The GDC or Sentinel adapter remains outside this repository. Knowledge Twin defines only the protocol, compatibility metadata, and deterministic coding fixtures.

Proposed coding state facets:

- requested
- designed
- implementing
- observed
- verified
- blocked
- superseded

These are Pack vocabulary, not kernel fields.

## Fiction Pack

Proposed sources:

- manuscript
- scene and chapter structure
- author-approved canon
- planning notes
- continuity and contradiction reviews

Proposed concepts:

- character
- scene
- chapter
- location
- faction
- world rule
- story event

Proposed state facets:

- draft
- candidate-canon
- canon
- contradicted
- superseded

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
- Optional ontology or graph stores consume projections only.
- A Pack cannot choose a second canonical database.
- Projection candidates are revalidated against PostgreSQL before return.
