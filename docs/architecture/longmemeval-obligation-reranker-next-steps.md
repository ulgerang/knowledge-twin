# LongMemEval Obligation Reranker: Next-Work Plan

Status: implementation handoff, 2026-08-10  
Scope: experimental, disposable model-assisted candidate projection

This document records the result of the schema-v3 historical-failure
diagnostic and defines the next experiments. It is not an accepted OpenSpec
requirement and does not claim that the semantic adoption gate has passed.
Any selected experiment that changes observable behavior MUST receive its own
OpenSpec update before it is treated as product behavior.

## Current boundary

The reranker is prompt `luna-candidate-evidence-v8`, schema
`luna-candidate-evidence-v3`, consensus
`opaque-obligation-frame-consensus-v4`, and fusion
`stable-obligation-coverage-v3`.

- It receives only a question/date and already-admitted, anonymized candidate
  user-memory snippets.
- The provider produces opaque obligation IDs and binds supplied tokens to
  them. The executor validates ownership, canonicalizes the opaque IDs, and
  orders complete evidence by marginal obligation coverage.
- It has no language-specific question cues, stemming, or lexical graph
  expansion. The `all` policy sends every question to this optional boundary.
- Repeated frame disagreement, invalid output, unavailable output, or
  incomplete required coverage MUST preserve the original candidate rank.
- The provider is read-only and disposable. PostgreSQL remains the authority;
  final permission, profile, scope, validity, provenance, and freshness checks
  remain mandatory.

The contract and its live Korean smoke are recorded in
`docs/acceptance/semantic-memory-projection-evidence.md`.

## Evidence snapshot

The diagnostic reran only the 28 questions with historical schema-v2
full-space `recall_all@5=0`. It deliberately used those old metrics only to
choose a development slice. Labels, answer-session IDs, question types, and
metrics were not sent to the model. Therefore this is not a quality gate or an
unbiased evaluation.

| Item | Value |
|---|---|
| Input ranking | `/tmp/longmemeval-data/kt-s-full-500-ingested-fullspace.jsonl` |
| Output | `/tmp/longmemeval-data/kt-luna-v8-obligations-historical-fail28.jsonl` |
| Output SHA-256 | `a540e5b9ca91764e5e5b64be03d08859b4b241ea9306a3c8bc906ad503c4513e` |
| Provider setup | `gpt-5.6-luna`, 64 candidates, 8,000 supplied characters, two high-reasoning calls, one retry |
| `recall_all@5` | `0.0000` input -> `0.0714` v3 |
| `recall_all@10` | `0.3571` input -> `0.4286` v3 |
| `ndcg_any@5` | `0.4348` input -> `0.5500` v3 |
| `ndcg_any@10` | `0.5234` input -> `0.6127` v3 |

Two questions recovered strict top-five recall, one additional question
recovered strict top-ten recall, and no selected question lost strict recall
against the input rank. Fourteen runs were accepted; eleven failed closed on
an unstable frame, two on incomplete coverage, and one on empty consensus.

## What prevents further recovery

| Finding | Evidence | Consequence |
|---|---|---|
| Evidence capacity is too small for some questions. | Three selected questions have six gold sessions while schema v3 permits at most five evidence items and five obligations. | Perfect top-five recall is mathematically impossible for those questions; top-ten evidence also cannot be fully expressed. |
| Equivalent temporal interpretations are unstable. | Eleven two-call frames disagreed, often only between temporal `none` and `ordered`. | The intentional fail-closed rule retains the original rank before valid coverage can help. |
| All-or-nothing coverage is overly coarse. | Two runs had useful evidence but lacked one of roughly three to four requested obligations. | A missing lower-value instance blocks every ranking improvement. |
| Discovering evidence is not enough. | Several accepted runs still did not recover top-five strict recall. | Candidate capacity and final rank placement must be evaluated separately from multilingual understanding. |

## Ordered next experiments

### Progress (2026-08-10)

Experiment 1 has landed its contract slice: prompt
`luna-candidate-evidence-v9`, schema `luna-candidate-evidence-v4`, consensus
`opaque-obligation-frame-consensus-v5`, and fusion `stable-obligation-coverage-v4`
raise the evidence-window and obligation bounds from five to ten while a new
`PROMOTED_TOP_K = 5` constant keeps the displayed top-five and top-ten output
semantics unchanged. The historical v8/v3 attempt caches are rejected by the
replay match on the bumped schema and prompt versions. The change is
contract-and-test only: it adds six focused tests (six-obligation acceptance,
ten-item acceptance, eleven-item rejection, top-k promotion cap, deterministic
tie-break at higher capacity, and prior-schema cache rejection) and a strict
OpenSpec delta under `add-semantic-memory-projection`. No hosted provider call
has been made under v4 yet, so no quality or adoption claim follows. The
development 28-question slice and the frozen control slice still need a fresh
v4 provider run before the experiment can be marked complete.

### 1. Separate evidence-window capacity from displayed top-k

Create a schema and policy revision that can return and validate up to ten
evidence bindings/obligations, while leaving the benchmark's displayed top-five
and top-ten output semantics unchanged. The purpose is to make all six-session
questions representable; it cannot make `recall_all@5` pass where six sessions
are required.

Required checks:

- Version the prompt, JSON schema, consensus policy, fusion policy, and merge
  signature together. Do not replay v3 caches as if they were v4.
- Retain strict bounded arrays and supplied-token ownership validation.
- Add tests for six distinct obligations, ten-item limits, and deterministic
  tie-breaking.
- Re-evaluate the three six-session questions at top ten and report the
  top-five impossibility explicitly.

### 2. Make temporal mode explicit and normalize only safe disagreement

Replace the overloaded temporal aggregation interpretation with an explicit,
validated temporal mode (for example, unordered fact lookup versus chronological
ordering). Test whether two repeat calls may agree after normalizing only the
representation of the same temporal mode.

Do not silently erase a real difference: acceptance still requires the same
intent, obligation kinds, valid token bindings, and complete coverage after
normalization. The cached diagnostic suggests that this would convert four
additional calls to accepted status, but it did not itself recover strict
recall. It is therefore a stability experiment, not a demonstrated quality
improvement.

### 3. Distinguish required from supplementary obligations

Evaluate a versioned schema in which the model declares a bounded priority or
required/supplementary role for each obligation. Only complete required
coverage may reorder candidates; supplementary coverage may improve ordering
but MUST NOT create unsupported evidence or hide its absence.

Before implementation, define deterministic validation for duplicate roles,
missing required obligations, and conflict between repeat calls. Add replay
tests proving that a missing supplementary item does not pass off as a complete
answer and that missing required coverage still preserves the input rank.

### 4. Measure rank placement independently

For accepted outputs, record whether every needed evidence candidate was in the
model evidence window, the top ten, and the top five. This distinguishes
retrieval-window loss, capacity loss, and fusion-order loss. Do not change
fusion merely to target answer labels; use only question and supplied candidate
evidence at runtime.

## Experiment sequence and decision rule

1. Write the candidate OpenSpec delta and unit tests before changing the
   provider contract.
2. Run deterministic replay and focused tests without provider calls.
3. Run the same 28-question development slice with a new output path and
   versioned identifiers. Compare it only with the unchanged full-space input
   rank and retain per-question status evidence.
4. Run a frozen, non-selected control slice before interpreting any improvement
   as generalization.
5. Only a result that survives both slices should trigger the full 500-question
   hosted run and pinned official evaluator.

The 0.97 adoption gate is assessed only from the complete pinned evaluation,
not from either diagnostic slice. Record all four official metrics, provider
and policy identifiers, input/output digests, evaluator revision, runtime,
and cost before proposing adoption.

## Non-negotiable guardrails

- Do not use benchmark answers, answer-session IDs, historical scores, or
  question-language heuristics in runtime routing or ranking.
- Do not restore English-only cue parsing, stemming, or lexical candidate
  expansion as a substitute for the provider's multilingual interpretation.
- Do not make model output canonical, write it to PostgreSQL authority, or
  bypass final PostgreSQL revalidation.
- Do not loosen fail-closed fallback without direct tests for invalid,
  unavailable, unstable, and incomplete outputs.
- Do not present a selected failure slice as a no-regression control or as
  evidence that the 0.97 gate has passed.

## Handoff checklist

Before handing off the next change, run and record:

~~~text
python3 -m unittest discover -s tools/longmemeval/tests -p 'test_*.py'
ruff check --select E9,F tools/longmemeval
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
openspec validate <changed-open-spec> --strict
git diff --check
~~~

Update the acceptance evidence with the exact artifact paths and SHA-256
digests. Keep a clear line between historical evidence, development diagnostics,
and the eventual full-gate result.
