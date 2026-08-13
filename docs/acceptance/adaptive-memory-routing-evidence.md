# Adaptive Memory Routing Evidence

Historical diagnostic date: 2026-07-22

## Scope

This diagnostic replays the four previously isolated LongMemEval retrieval
failures. The base artifact was produced by the live PostgreSQL candidate-Claim
path. The adaptive artifact applies the same bounded, label-isolated evidence
adjudicator now composed by `run_retrieval.py` as `claims-evidence`.

This is a four-case regression gate, not a claim about the full benchmark.

## Configuration

- historical router: `aggregation-v1`
- model: `gpt-5.6-luna`
- reasoning effort: `high`
- candidate count: `50`
- maximum user-authored characters per candidate: `4000`
- repeated adjudications: `2`
- provider retries: `1`
- minimum accepted support: `1`

The provider input contained the question, question date, request-local tokens,
and bounded user-authored evidence only. Answers, answer-session IDs, question
type, metrics, real corpus IDs, and assistant turns were excluded until after
ranking was final.

## Results

| Question | Base gold ranks | Adaptive gold ranks | Base recall_all@5 | Adaptive recall_all@5 |
|---|---:|---:|---:|---:|
| Internet plan speed | 1 | 1 | 1.0 | 1.0 |
| Clothing pickup or return | 2, 7, 1 | 3, 2, 1 | 0.0 | 1.0 |
| Projects led or leading | 2, 23, 9, 4 | 1, 4, 3, 2 | 0.0 | 1.0 |
| Different doctors visited | 18, 11, 20 | 2, 1, 3 | 0.0 | 1.0 |

Aggregate results across the four questions:

- base candidate Claims: `recall_all@5 = 0.25`, `recall_all@10 = 0.50`,
  `nDCG@5 = 0.560`
- adaptive routing: `recall_all@5 = 1.00`, `recall_all@10 = 1.00`,
  `nDCG@5 = 1.00`
- the non-aggregation internet-speed question was not sent to the provider and
  retained its base rank
- all three routed aggregation questions returned schema-valid accepted
  evidence

## Reproduction evidence

Input artifact:

`/tmp/longmemeval-data/kt-claims-token-fail4-rerun-v5.jsonl`

SHA-256:

`d9bbb53cb921bfbe271bc678a1954ba1eadea501ae90f0bc9928c3d1de38dfdc`

Output artifact:

`/tmp/longmemeval-data/kt-claims-adaptive-fail4-v1.jsonl`

SHA-256:

`a6b3dbef306583ec55cddcfb60276d67f55b297d5112a51e09674902e0930806`

Command:

~~~bash
python3 tools/longmemeval/luna_candidate_reranker.py \
  --input /tmp/longmemeval-data/kt-claims-token-fail4-rerun-v5.jsonl \
  --output /tmp/longmemeval-data/kt-claims-adaptive-fail4-v1.jsonl \
  --model gpt-5.6-luna --reasoning-effort high \
  --candidate-count 50 --max-candidate-chars 4000 \
  --repeat 2 --provider-retries 1 --min-support-strength 1 \
  --selection-policy aggregation-v1
~~~

## Safety and remaining gate

Focused tests prove question-only routing, poison-label isolation, supplied-token
validation, exact base-rank preservation on provider failure, and promotion of
a candidate below the requested output cutoff. A full label-blind LongMemEval
run is still required before generalizing the four-case result to overall
benchmark quality, cost, or latency.

## Current schema-v3 routing update

On 2026-08-10 the current `claims-evidence` route changed to policy `all` and
retired `aggregation-v1` from the supported CLI choices. This prevents Korean,
Japanese, or other supported-language questions from being skipped by English
aggregation cues. The historical four-case artifact and command above remain
development evidence for the old schema-v2 policy only; they cannot be replayed
as current schema-v3 quality evidence.

Current focused tests prove that a Japanese non-aggregation question reaches
the adjudicator and that the retired aggregation policy is rejected. The live
Korean two-call schema-v3 smoke is recorded in
`semantic-memory-projection-evidence.md`.
