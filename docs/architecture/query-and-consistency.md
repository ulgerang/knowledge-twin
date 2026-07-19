# Query and Consistency

Status: Proposed

## Query Goal

Combine deterministic scope, time, authority, tags, lexical text, graph relations, optional vectors, and ontology constraints without letting a similarity score override hard security or validity rules.

## Query Stages

1. Parse the user or structured query.
2. Resolve space, scope, permissions, time, and active-state hard filters.
3. Apply Pack vocabulary and bounded ontology expansion.
4. Generate candidates from configured lanes.
5. Normalize lane ranks and fuse candidates.
6. apply authority, freshness, provenance, and conflict policy
7. expand bounded evidence paths
8. return results with minimal explanation and watermarks

## Candidate Lanes

Foundation lanes:

- exact identity and tag lookup
- PostgreSQL lexical or FTS retrieval
- PostgreSQL direct and bounded graph traversal

Deferred lanes:

- vector similarity
- specialized ontology or graph projection
- advanced ontology reasoning
- learned reranking

All lanes read rebuildable projections.

## Hard Filters

These filters run before candidate fusion:

- tenant or space
- access policy
- recursive scope boundary
- as-of time or source revision
- active, retired, or superseded status
- Pack namespace
- explicit entity or relation type constraints

No lane may reintroduce a filtered candidate.

External projection lanes return stable candidate IDs only. The planner reloads and revalidates those candidates from PostgreSQL before fusion.

## Fusion

Raw lane scores are not directly comparable. The initial planner should use deterministic rank fusion, such as weighted reciprocal rank fusion, with versioned Pack policy.

Boosts may include:

- explicit identity match
- same canonical scope
- canonical assertion
- deterministic verification
- fresh source revision
- short graph path

Penalties may include:

- stale source
- candidate-only assertion
- deep derivation
- superseded or contradictory evidence

The score policy and version must be reported.

## Explanation

Every result includes:

- matched-by summary
- source reference
- authority status
- freshness or staleness
- active profile

Detailed mode may additionally include:

- graph paths
- per-lane ranks
- fusion calculation
- rejected conflicts
- provenance lineage

Detailed explanation is opt-in to control cost.

## Freshness

Freshness is not one timestamp.

A result may include:

- source revision
- source revision time
- ingestion time
- projection watermark
- last verification time
- last human review time
- derivation depth

Composite project queries return a watermark set for every source involved.

An optional ontology projection reports both its PostgreSQL source watermark and its own projection watermark.

## Consistency Modes

### fast

Return the latest known projection and its watermarks.

### fresh

Run configured reconciliation for the requested sources before returning, or report why freshness could not be established.

### as-of

Reconstruct state and active relations for an explicit event, source revision, or time boundary.

The API must never label fast mode as current without reporting its watermark.

## Storage Authority

PostgreSQL is the source for hard filters, active validity, canonical status, permissions, and result assembly.

An ontology or graph database may accelerate type expansion or semantic traversal after its decision gate, but:

- it cannot accept canonical writes
- it cannot override PostgreSQL validity or permissions
- its results are candidate identities
- stale or unavailable projection state is visible
- deleting it must not lose canonical knowledge

## Query Budgets

Every query has bounded:

- elapsed time
- result count
- graph depth
- graph nodes and edges
- ontology expansion
- source reconciliations
- explanation size

Budget truncation must be visible in the result.

## OKF and OpenSpec

OKF and OpenSpec are compiled or ingested through adapters. Query execution reads canonical objects, assertions, relations, and indexes.

Runtime query code must not:

- walk OKF directories
- scan OpenSpec Markdown
- infer approval from file presence

The result may filter or boost records whose provenance identifies an approved OKF or OpenSpec source.
