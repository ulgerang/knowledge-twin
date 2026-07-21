# Query and Consistency

Status: Foundation implementation complete

## Foundation Implementation Contract

The foundation separates query policy from PostgreSQL execution:

- `twin-query` owns serializable structured requests, hard-filter declarations,
  lane and explanation envelopes, visible budgets, consistency outcomes, and
  deterministic reciprocal-rank fusion. It has no SQL or storage dependency.
- `twin-storage-postgres` consumes those contracts, resolves permitted entity
  identities from PostgreSQL first, executes enabled lanes only inside that
  eligible set, and reloads final result evidence from PostgreSQL before return.
- an empty permitted-scope set denies all results; permission is never inferred
  from similarity or graph reachability
- Pack-defined tag and type constraints are expressed as namespaced state-facet
  constraints rather than kernel vocabulary
- fast mode returns the latest known projections and visible watermarks
- fresh mode calls a configured bounded source reconciler; without one it
  returns an explicit unavailable outcome and never claims current freshness
- as-of mode resolves an event-ledger or source-revision boundary and applies it
  to canonical validity checks
- optional external lanes provide stable candidate IDs and watermarks only;
  stale candidates are rejected and every remaining ID is revalidated against
  PostgreSQL space, scope, profile, time, active-state, and canonical filters

The PostgreSQL FTS lane normalizes natural-language input into `simple`
lexemes, removes lexemes recognized as English stop words without stemming the
remaining document terms, joins the remaining lexemes with OR semantics, ranks
by `ts_rank_cd`, and uses entity identity as the stable tie-break. If every
lexeme is a stop word it falls back to the normalized set. Fast mode reads the
rebuildable search document projection; AsOf mode constructs boundary-correct
historical documents. Both modes apply permission and eligibility filters
before ranking and perform the normal final PostgreSQL revalidation.

Fusion policy `weighted-rrf-v1` uses integer fixed-point scoring with a reported
policy version and deterministic identity tie-break. A versioned exact semantic
lane is implemented as an experimental PostgreSQL projection; it is not yet an
adopted default because the complete quality and operational gates remain open.
A specialized vector, ontology, or graph database remains deferred until a
comparative benchmark and the one-way, rebuildable, PostgreSQL-revalidated
operational gate both pass.

The semantic lane accepts only a finite normalized query vector plus explicit
provider, model, revision, projector, unit, entity-aggregation, and coverage
policy identifiers. Memory units reference the canonical string-facet event
ledger sequence and retain source/body digests. Embeddings live in a separate
disposable table. Fast mode joins the unit back to the active PostgreSQL facet;
AsOf mode admits only the unit for the latest canonical facet event at the
requested boundary. Both modes resolve permissions, profile, recursive scope,
type, lifecycle, and canonical filters before exact scoring, and both perform
the normal final canonical evidence assembly. Missing or lagging model
revisions are visible through the versioned projection watermark.

### Optional model-assisted candidate projections

The benchmark comparison also defines replaceable, schema-bound query-planner
and evidence-reranker providers. They are outside the kernel and cannot write
canonical state. The planner receives only question/date fields. The evidence
stage receives only user-authored snippets from candidates already admitted by
PostgreSQL; entity IDs are replaced with per-request tokens, and every accepted
memory-unit token must have been supplied under that candidate.

Hosted model output is a disposable, digest-addressed projection. Invalid or
unavailable output preserves the original lexical-semantic rank. Repeated
evidence may be reduced by a versioned coherent-component-or-intersection
policy. A bounded deterministic TF-IDF graph may recover a supplied candidate
only when two accepted evidence anchors agree, or remove one isolated outlier
from an otherwise connected stable five-item set. Provider retries are bounded,
and exhaustion preserves the input rank. Mapped entity IDs still require the
normal final PostgreSQL
permission, validity, profile, scope, provenance, and freshness revalidation.
The reference comparison requests GPT-5.6 Luna through Codex; neither that
model nor Codex is a kernel dependency.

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

Experimental gated lane:

- exact semantic scoring over versioned PostgreSQL memory-unit embeddings

Deferred lanes:

- approximate vector similarity or an external vector store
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
