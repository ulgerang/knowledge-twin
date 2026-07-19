## Why

Existing tools cover parts of the problem but do not define the required general-purpose contract:

- OmniLiteDB demonstrates memory, graph, provenance, search, ontology-lite, and OKF ideas, but remains prior art rather than a dependency.
- GDC models coding structure and design contracts as a separate product.
- GDC Sentinel watches coding work and orchestrates coding agents as a separate product.

A broader system is needed to represent current and historical state, recursive scopes, versioned relations, cross-project impact, provenance, and combined retrieval across coding, fiction, generic knowledge, and mixed projects.

Embedding this capability in an existing product would mix domain authority and lifecycle assumptions. Knowledge Twin therefore needs a new project-owned kernel and a public integration boundary.

## What Changes

- Establish Knowledge Twin as a new product boundary with no OmniLite runtime, schema, source, daemon, or recall dependency.
- Make PostgreSQL the sole canonical authority for events, assertions, relations, provenance, idempotency, and watermarks.
- Define an append-only event ledger and rebuildable temporal projections.
- Define recursive cycle-free scope containment and explicit cross-scope relations.
- Define candidate, canonical, retired, and retracted assertion lifecycle.
- Define provenance, source revision, authority, and freshness requirements.
- Define a versioned public Domain Pack and external adapter protocol with namespace isolation.
- Keep GDC and GDC Sentinel external and integrate them only through versioned event/query contracts.
- Define bounded hybrid retrieval over PostgreSQL exact, tag, FTS, and graph lanes.
- Permit a specialized ontology, graph, or vector store only as a decision-gated, rebuildable read projection with PostgreSQL result revalidation.
- Keep OpenSpec as normative product and acceptance authority rather than runtime history.

## Capabilities

### New Capabilities

- knowledge-twin-kernel: PostgreSQL-authoritative temporal events, state, scopes, relations, provenance, and rebuildable projections.
- domain-pack-protocol: Versioned public domain vocabulary, event, policy, namespace, adapter, and mixed-profile rules.
- hybrid-query: Hard filters, deterministic candidate lanes, optional read projections, fusion, freshness modes, and explanation.

### Modified Capabilities

None.

## Impact

This change creates a new documentation and future runtime boundary under `D:/works/26/knowledge-twin`.

Expected future implementation may include a project workspace, `twin-core`, `twin-storage-postgres`, `twin-domain-sdk`, `twin-query`, an API process, reference fiction examples, external coding envelopes, and deterministic fixtures. The implementation language remains a Phase 1 decision; all code paths remain proposed until tasks create them.

`D:/works/26/omnilitedb`, `D:/git/26/gdc`, and `D:/works/26/gdc-sentinel` remain independent external repositories. Knowledge Twin neither modifies them nor depends on their internal packages or databases under this change.
