## Why

The complete LongMemEval-S retrieval run proved that session-level lexical FTS
is reliable for single-session memories but does not represent distributed
facts, synonyms, or temporal collections. Official scores were
`recall_all@5=0.7809`, `ndcg_any@5=0.8130`, `recall_all@10=0.8851`, and
`ndcg_any@10=0.8410`. Multi-session and temporal questions accounted for most
strict-recall failures.

## What Changes

- Add deterministic memory-unit projection records derived from canonical
  transcript facets at turn and bounded-chunk granularity.
- Add versioned local semantic embeddings and temporal metadata as disposable
  PostgreSQL projections, without adding a writable authority or external
  vector database.
- Add a semantic query lane that scores only PostgreSQL-eligible entities and
  revalidates every result through the existing canonical path.
- Add coverage-aware fusion for questions that request counts, sets, or
  temporal order so evidence distributed across sessions is not collapsed to
  one lexical match.
- Add an optional, schema-bound model-assisted query planner that derives
  retrieval aspects and aggregation intent from projection-safe question
  fields. Its output remains a versioned candidate projection and never
  becomes canonical knowledge.
- Add an optional evidence-bound model-assisted reranker for already eligible
  candidates. It can recognize implicit support only when it returns a
  verifiable candidate token and exact source excerpt.
- Gate activation on the complete 500-question LongMemEval-S dataset with all
  four official session metrics at or above 0.97, no gold-label leakage, and
  explicit build/query/storage measurements.

## Capabilities

### New Capabilities

- `semantic-memory-projection`: versioned, rebuildable memory units and
  embeddings with visible watermarks and PostgreSQL hard-filter revalidation.

### Modified Capabilities

- `longmemeval-readiness`: complete quality gate and coverage-aware retrieval.

## Impact

Touches `twin-query`, `twin-storage-postgres`, `twin-api`, the LongMemEval
adapter and benchmark tooling, migrations, architecture, BDD evidence, and
Decision 0004. The comparative benchmark may invoke GPT-5.6 Luna through a
restricted, replaceable planner boundary. It adds no second database and no
canonical inference path.
