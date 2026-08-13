# Change: Add adaptive evidence-memory routing

## Why

Knowledge Twin now preserves source-bound candidate Claims, but its LongMemEval
Claim path ranks only lexical token mentions. This recovers broad candidate
coverage while leaving multi-session aggregation and reference-sensitive
questions poorly ordered. The product language also still overemphasizes
"ontology" even though the implemented model is source evidence plus multiple
versioned interpretations assembled into bounded Working Memory.

## What Changes

- Reframe current product and query documentation around an evidence-backed
  dynamic memory graph; reserve ontology terminology for a specific optional
  technology or historical decision.
- Add an opt-in adaptive retrieval mode that routes candidate Claims into the
  bounded multilingual evidence-adjudication stage for every question.
- Preserve label isolation, anonymized candidate identities, exact supplied
  evidence, deterministic validation, bounded retries, and safe fallback.
- Record a direct comparison on the four previously failing LongMemEval cases.

## Non-goals

- No model output becomes canonical or a persistent Entity merge.
- No universal schema, ontology reasoner, or automatic canonical promotion.
- No claim that one four-case diagnostic proves full-benchmark quality.
