## Why

The semantic-memory comparison showed that lexical and embedding retrieval can
recover synonyms but still misses implicit roles and actions. LongMemEval
evidence explicitly identifies structured role/action facts as the next
representation needed after session and memory-unit retrieval.

The same representation is useful outside the benchmark for live count,
comparison, state, relation, and temporal queries. The project currently has
no typed-fact projection, Pack rule contract, bounded inference engine, or
fact-aware query lane.

## What Changes

- Add Pack-declared, namespaced fact vocabulary and bounded subtype and inverse
  rules.
- Add a restricted PostgreSQL projection sink for source-bound extracted facts
  and deterministic derived facts.
- Add a fact query lane that runs only inside the PostgreSQL-eligible entity set
  and revalidates the exact source facet and temporal boundary before return.
- Report projection policy, source turn/span, derivation, authority, and
  freshness evidence.
- Prove Fast and AsOf behavior, deletion/rebuild equivalence, profile/scope
  isolation, bounded inference, and unchanged canonical history.

## Capabilities

### New Capabilities

- `typed-fact-retrieval`: source-bound candidate facts, Pack-declared bounded
  inference, and PostgreSQL-revalidated fact retrieval.

## Impact

Touches `twin-domain-sdk`, `twin-query`, `twin-storage-postgres`, migrations,
architecture, BDD evidence, and integration tests. It adds no canonical event
variant, automatic promotion, external ontology database, general reasoner, or
benchmark-label-dependent behavior.

