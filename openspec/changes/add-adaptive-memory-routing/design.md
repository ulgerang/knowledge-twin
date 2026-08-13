# Design: Adaptive evidence-memory routing

## Memory model

The primary model is:

1. immutable canonical source events;
2. exact source-bound Evidence Slices;
3. versioned candidate Referents and Claims emitted by bounded Lenses;
4. query-selected candidate retrieval;
5. an ephemeral Working Memory assembled and adjudicated for the task.

Declared concepts and typed constraints remain useful optional vocabulary, but
they are not a single global ontology and do not define the product boundary.
References to ontology databases and reasoners remain only where a document is
specifically discussing that technology, a historical decision, or a rejected
alternative.

## Routing

The benchmark adapter adds `claims-evidence`, a composed opt-in mode. It first
executes the exact same candidate Claim projection and Working Memory retrieval
as `claims`. The current schema-v3 policy invokes bounded evidence adjudication
for every question. The hosted model interprets the original question language
and emits opaque obligations; the executor does not use English cue lists to
decide whether the provider is invoked.

The adjudicator receives only question text/date and bounded user-authored
evidence from already eligible candidates. Corpus and entity identities are
replaced by request-local tokens. It emits a schema-validated intent,
aggregation kind, and evidence references. Returned evidence must refer to
supplied candidates and supplied evidence-unit tokens. Gold answers, answer
session IDs, question type, and metrics join only after ranking is final.

Provider failure, invalid output, unstable obligation frames, incomplete
coverage, empty consensus, or exhausted retries keeps the original Claim
ranking. Only stable, supplied candidate/unit bindings with complete opaque
obligation coverage may be reordered. PostgreSQL remains the sole authority
and the model stage writes no canonical or candidate projection rows.

## Compatibility and measurement

`fts` and `claims` retain their existing behavior. The composed mode records
the candidate retrieval policy, router decision, provider/model revision,
prompt/schema versions, safe-input digest, validated evidence, fallback status,
and timing. The four historical failures are a diagnostic gate, not a release
quality claim; the full benchmark remains the real quality gate.
