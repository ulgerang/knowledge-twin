# Semantic memory projection evidence

Status: Experimental; the complete quality and PostgreSQL rebuild gates have
not passed.

This document maps
`docs/acceptance/semantic-memory-projection.feature.md` to direct evidence.
An evidence row marked partial is not acceptance of the scenario.

## Evidence map

| Scenario | Evidence | Status |
|---|---|---|
| Rebuild semantic memory units | Python unit/cache replay tests plus `hybrid_exact_lane_suite`, which deletes both PostgreSQL semantic tables, rebuilds them, compares unit IDs/bodies/vectors, and proves the canonical event count is unchanged | Pass for the implemented projector/model fixture |
| Revalidate semantic candidates | `hybrid_exact_lane_suite` places a higher-similarity unit in another profile, proves it is absent, exercises Fast and AsOf canonical facet joins, rejects an unavailable model revision, and checks final provenance/watermark evidence | Pass |
| Cover distributed evidence | The fixed four-failure comparison below directly measures multiple evidence sessions | Partial: all four diagnostic questions pass after frozen semantic retrieval plus evidence-bound Luna consensus; the complete run remains |
| Ignore benchmark-only labels | `test_retrieval_boundary_ignores_all_benchmark_labels` and `test_changed_gold_has_byte_identical_units_and_ranking` | Pass for the experiment boundary |
| Pass the complete quality gate | Complete lexical baseline in `longmemeval-readiness-evidence.md` | Fail: every required baseline metric is below 0.97 |

Focused command:

```bash
python3 -m unittest discover -s tools/longmemeval/tests -v
```

Result on 2026-07-21 after adding the Luna, no-tools provider policy, and merge
boundaries: 44 tests passed. These
include semantic projection, benchmark adapter, label-isolated query planning,
real-ID and assistant-text isolation, candidate/unit-token validation,
bounded provider retry/fallback, duplicate external-ID occurrence preservation,
repeat consensus, coherent-component and two-anchor graph selection,
exact-digest attempt replay, and ordered fragment merge rejection/preservation.
FastEmbed and Codex inference are lazy and are not needed for repository unit
tests.

Rust evidence on 2026-07-21:

- `cargo test -p twin-query`: 41 passed
- `cargo test -p twin-storage-postgres --lib`: 34 passed
- `cargo test -p twin-storage-postgres --test hybrid_exact -- --nocapture`:
  one complete integration suite passed in 71.28 seconds against PostgreSQL 17

## Fixed failure-set comparison

The fixed set was selected before model comparison from the complete lexical
run: one failed single-session question and three failed multi-session
questions (`ad7109d1`, `0a995998`, `6d550036`, and `gpt4_f2262a51`). Ranking
received only question text/date, transcript role/content/date, opaque corpus
identity, and the prior label-blind lexical rank. Expected answers and evidence
IDs were read only after ranking.

Projection policy:

- projector: `longmemeval-memory-units-v1`
- units: personal-reference sentences from user turns, deterministically split
  at 900 characters
- aggregation: maximum normalized cosine unit score per distinct session
- fusion for this comparison: semantic only
- exact scoring across every session in the question space

| Local model revision | recall_all@5 | ndcg_any@5 | recall_all@10 | ndcg_any@10 | elapsed | peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| `fastembed-0.7.4/qdrant-all-MiniLM-L6-v2-onnx@5f1b8cd78bc4fb444dd171e59b18f3a3af89a079` | 0.5000 | 0.7300 | 0.7500 | 0.8261 | cache build included in the preceding four-question run | 634,148 KiB |
| `fastembed-0.7.4/snowflake-arctic-embed-xs@d8c86521100d3556476a063fc2342036d45c106f` | 0.7500 | 0.7500 | 0.7500 | 0.8036 | 363.49 s | 645,008 KiB |

Output evidence:

- MiniLM: `/tmp/longmemeval-data/kt-semantic-fail4-only.jsonl`, SHA-256
  `d0246ed5eabcd845f05c603325bbcfa6944dd3f0cda38e61558c755a27b3e96e`
- Arctic XS: `/tmp/longmemeval-data/kt-arctic-fail4-only.jsonl`, SHA-256
  `e8a51d39debefdcfdff34efd4694713258fac3d2cc512f851f26086a35c3086b`

Arctic XS placed all three doctor evidence sessions at ranks 1, 2, and 3 and
all three clothing evidence sessions at ranks 1, 2, and 3. Both models failed
the four-session project question because two sessions express research and a
case competition without the lexical predicate “led a project”. This is direct
evidence for adding structured role/action fact projection rather than merely
tuning lexical weights.

The comparison set is diagnostic and deliberately cannot satisfy the complete
500-question adoption gate.

## Ordered development slice and frozen fusion

The first 20 records in dataset order were projected with Arctic XS before the
next records were evaluated. Semantic-only retrieval reported
`recall_all@5=0.9500`, `ndcg_any@5=0.9500`, `recall_all@10=1.0000`, and
`ndcg_any@10=0.9678`. It recovered the internet-plan question that FTS ranked
ninth, while FTS recovered the prior-occupation question that semantic search
ranked seventh.

The frozen fusion uses semantic weight 1.0, lexical weight 0.1, RRF constant
60, and opaque hashed identity ties. On this development slice all four
required metrics are 1.0000. Output
`/tmp/longmemeval-data/kt-arctic-first20-fused.jsonl` has SHA-256
`5c2d72c8fc165a46f391d67d93db3a676953acce8a8b20c57fb82cc238c202b5`.
This policy was fixed before evaluating the next ordered 20-record slice; the
development result is not the complete quality gate.

The next 20 records in dataset order were then evaluated without changing the
fusion policy. All four required metrics were again 1.0000. The run took
2,300.89 seconds with peak RSS 3,008,508 KiB. Output
`/tmp/longmemeval-data/kt-arctic-next20-fused.jsonl` contains 20 records and has
SHA-256
`045e91ef18b8201ad04a3ec8a5a44ef5c3e2ccddaaec0e046d485d0538979525`.
The first 40 ordered records therefore pass the four retrieval thresholds, but
remain far too small to satisfy the complete gate.

## GPT-5.6 Luna candidate-projection comparison

The local Qwen3 4B experiment was abandoned before it influenced any rank. Its
Ollama model was removed at the user's request; Ollama model storage decreased
from 4.0 GiB to 1.7 GiB. No Qwen model or output is a project dependency.

The replacement boundary uses requested model `gpt-5.6-luna` through
`codex-cli 0.144.6`. Codex runs in an empty temporary directory with a
read-only sandbox, ephemeral session, ignored user/repository configuration,
an empty MCP table, a strict output schema, and explicit disabling of shell,
browser, computer, app, plugin, image, workspace-dependency, MCP-discovery,
and delegation tool surfaces. The provider version is
`codex-cli 0.144.6;policy=codex-json-no-tools-v1`, so older attempts cannot
match a current replay cache or final merge signature. A live schema-bound
smoke call returned valid JSON, and its process tree contained only the Codex
launcher and Codex binary, with no provider-owned MCP, browser, or shell child.
The first end-to-end candidate-reranker smoke then made two high-reasoning
calls under the same policy, recorded status `accepted`, and scored all four
official metrics at 1.0000 for its single scored question. Output
`/tmp/longmemeval-data/kt-luna-no-tools-v1-smoke1.jsonl` has SHA-256
`66d8787e9d27a283724b55da6f8494f9a9140392aa00bd61ef3821f931801a5e`.
This proves the locked-down path executes; one question is not quality-gate
evidence.

The locked-down all-question policy was then run on the same frozen first-40
no-regression control. Both 20-record fragments reported all four session
metrics at 1.0000 under the pinned official script and have SHA-256 digests:

- `/tmp/longmemeval-data/kt-luna-no-tools-v1-first20.jsonl`:
  `ccc56cb2a4e00e54222832f621a1983274c114f3cf28fc11ca5b187129b1c8c3`
- `/tmp/longmemeval-data/kt-luna-no-tools-v1-next20.jsonl`:
  `ae0802d4d7ae3c5efa4a75fd107b4aa926a3954ab7e0bc0a71dc47c3060f8f44`

These current-policy fragments supersede the corresponding pre-lockdown
first-40 artifacts below. They remain a bounded no-regression control, not the
complete adoption gate.

The next semantic-fusion fragment covers source positions 40 through 79. The
pinned official script excluded six abstention rows and reported
`recall_all@5=0.9706`, `ndcg_any@5=0.9812`, `recall_all@10=0.9706`, and
`ndcg_any@10=0.9843` on 34 scored questions. Output
`/tmp/longmemeval-data/kt-luna-no-tools-v1-remaining-p000-039.jsonl` has
SHA-256 `cea9b524ebcbf409d17ee669409aa8b1cc08740fea47619ca95d493372048d01`.
This current-policy partial slice passes each threshold but remains too small
for adoption.

The frozen lexical 500-record input has SHA-256
`5afa8edbed1f516f13811131cff29ae06c728c4303e68cf4f702dea9de81dfb4`.
Before model reranking, its 470 scored questions have
`recall_all@50=0.974468`: 458 questions contain every gold session in the
bounded candidate set and 12 contain none. This is just above the 0.97 target,
so a complete, independently signed lexical-top-50 Luna comparison is running
in parallel with semantic projection. Every fragment records
`lexical500-jsonl-sha256:<hash>` as `base_ranking_revision`; the merger rejects
missing, different, or semantic/lexical mixed signatures. The candidate-bound
ceiling is not a measured final score.

The complete 50-candidate, 4,000-character, two-call Luna comparison finished
under `codex-json-no-tools-v1`. The streaming merger verified exact 500-record
coverage, source order, the pinned lexical base revision, and one uniform Luna
signature. Output
`/tmp/longmemeval-data/kt-luna-no-tools-v1-lexical-full500.jsonl` has SHA-256
`17fb4edd580fc7c7e8d79e3531789b9bc95489d56b80034be5f6949246ee4e5e`.
The pinned official script excluded 30 abstention records and reported:

- `recall_all@5=0.9234`
- `ndcg_any@5=0.9684`
- `recall_all@10=0.9489`
- `ndcg_any@10=0.9719`

Only `ndcg_any@10` passes. This complete policy is rejected and is not the
adoption result. Its failures motivated the independently signed, currently
running 64-candidate full-space and 8,000-character comparison.

The safety audit occurred after the development slices below were produced.
Every Luna artifact and metric listed below is therefore retained only as
historical algorithm-development evidence and is superseded for acceptance;
none may be replayed, merged, or cited as a current quality score. The complete
500-record run is being regenerated from scratch under the no-tools policy.

The query planner receives only request key, question, and question date.
Repeated plans for the fixed project and doctor
questions agreed on collection/count intent but varied in free retrieval
wording, so repeat-unstable plans fell back and did not influence ranking. The
project-plan artifact
`/tmp/longmemeval-data/kt-luna-project-correct-plan.jsonl` has SHA-256
`3ff8d3f0842a1d7f58aee8d8c82a588fe106b7ca5b7aed2d4f0a4aed7e230bd9`.

The current evidence-bound reranker receives only up to 50 already eligible candidates,
at most 4,000 user-authored characters per candidate, question/date, and
per-request candidate and memory-unit tokens. It receives no real corpus IDs,
assistant text, answers, evidence IDs, question types, abstention labels, or
metrics. Provider output can influence ranking only through validated supplied
tokens. Duplicate external corpus IDs remain distinct ranked occurrences. The
early fixed-failure diagnostic policy was:

- prompt `luna-candidate-evidence-v6`
- schema `luna-candidate-evidence-v2`
- consensus `coherent-component-or-intersection-v2`
- fusion `consensus-first-stable-source-rank-v1`
- reasoning `high`, two calls for repeat evidence, minimum support strength 1

On the difficult four-project question, the two valid Luna calls varied
materially. Their strict intersection recovered only two evidence sessions.
After removing question/generic terms from event keys, the deterministic graph
produced one unique four-node component (`analysis`, `class/data`, and
`research` links) and three isolated false-positive components. Replaying the
same two hashed attempts promoted exactly the four evidence sessions and
reported all four required metrics as 1.0000. The current replay output
`/tmp/longmemeval-data/kt-luna-project-current-repeat2-replay.jsonl` has
SHA-256
`ef2d1e87fa192d2aa8271de2863f6b8654f7784127551092111248e295d58349`.
One frozen call also achieved both strict-recall metrics at 1.0000, but its
NDCG metrics were 0.8182 because one validated distractor preceded the four
evidence sessions; this is why repeated-call quality remains part of the gate.

The same frozen downstream policy replayed one valid call each for the clothing
and doctor collection questions. Both retained all four required metrics at
1.0000. Output
`/tmp/longmemeval-data/kt-luna-collections2-current-replay.jsonl` has SHA-256
`3ce19df3d2551411454502d9f5ef19adf90accb4f2ac072e893fd0d18846b1f1`.

These are development comparisons selected before Luna policy work. They show
one structural recovery mechanism but no longer prove the provider safety
boundary or the complete quality gate. Hosted-model output was not byte-stable, so exact attempt
artifacts and all version/digest evidence must be retained. The policy remains
experimental until an independently selected slice and the complete 500-row
run demonstrate no regressions and every required metric is at least 0.97.

The current aggregation policy uses prompt
`luna-candidate-evidence-v7`, 50 candidates, two high-reasoning calls, one
bounded retry, and question-only selection for `how many`, `how much`,
`average`, or `total`. Repeat consensus is followed by
`two-anchor-tfidf-expansion-v3`: a missing session must connect to two accepted
anchors at cosine 0.10 and remain in the top 15, while removal of the single
outlier from a stable five-item set requires the other four to form a unique
component at 0.15. Question and generic collection terms are removed before
graph comparison.

The first ten aggregation failures were used to develop this policy. Exact
attempt replay after the graph policy was frozen reported all four official
metrics at 1.0000. Output
`/tmp/longmemeval-data/kt-luna-independent10-v7-graph-v3-repeat2-high.jsonl`
has SHA-256
`d477d5e354164e3367aab7e6204fc8a38d69bce4414c98a392d4654eafdaef0f`.
The next five failures exposed a weak instrument-ownership session and were
therefore also treated as development evidence. After separating expansion
and pruning thresholds, exact replay reported all four metrics at 1.0000.
Output
`/tmp/longmemeval-data/kt-luna-development5-v7-graph-v3-repeat2-high.jsonl`
has SHA-256
`5485921556637f4be552ca280f64f283d155d38365e2324625543ed543180490`.
Two additional average/total questions were used to verify the question-only
activation cues and top-15 expansion boundary; all four metrics were 1.0000.
Output
`/tmp/longmemeval-data/kt-luna-development-aggregate2-v7-graph-v3-repeat2-high.jsonl`
has SHA-256
`599d2234f1de2ba04258424dd24edf98528b8b5dd2299493367d9e72b9518e10`.
None of these development slices is the complete adoption gate.

As a no-regression control, the frozen v3 policy was then applied to the first
40 ordered questions, whose frozen lexical-semantic fusion had already scored
1.0000 on all four metrics. The question-only activation policy selected nine
questions without reading their labels. Both 20-question outputs retained all
four official metrics at 1.0000. Outputs and SHA-256 digests are:

- `/tmp/longmemeval-data/kt-luna-first20-v7-graph-v3-repeat2-high.jsonl`:
  `83d87f60f710e7421b08e92dbd684a379bfd9d6338d7552aab8d0a7e372e9258`
- `/tmp/longmemeval-data/kt-luna-next20-v7-graph-v3-repeat2-high.jsonl`:
  `006954f39372524d35f0b838a56ab6bd5fd63b27ec823794f3457031b8558b42`

This proves no regression on that bounded control, not the complete gate.

The next partial semantic output exposed eight non-aggregation failures whose
questions covered temporal lookup, recommendation, and current personal-state
matching. They were used to decide whether the final provider activation must
extend beyond aggregation cues. With two-call consensus, Luna recovered every
strict-recall failure: `recall_all@5=1.0000`, `recall_all@10=1.0000`, and both
NDCG metrics were `0.8914`. Two disjoint focused-lookup calls preserved their
input rank rather than guessing. Output
`/tmp/longmemeval-data/kt-luna-focused-probe8-v7-graph-v3-repeat2-high.jsonl`
has SHA-256
`6e96ddee5e88b8cc42048f0a33724081fd9a765ce5c16f5daad2cd89ee1020dc`.
A separate temporal lookup moved its evidence from rank two to one and scored
all metrics at 1.0000; output
`/tmp/longmemeval-data/kt-luna-temporal-probe-a82c026e-v7-graph-v3-repeat2-high.jsonl`
has SHA-256
`28b7d6ad550b27b19287e015b71ad4c93cdadbb8d55474e8803704a364e9e78a`.
These probes support all-question activation with fail-safe consensus, but are
development evidence rather than the complete gate.

The resulting all-question policy was then applied to the complete 40-question
no-regression control. All forty questions retained all four official metrics
at 1.0000. Outputs and SHA-256 digests are:

- `/tmp/longmemeval-data/kt-luna-all-first20-v7-graph-v3-repeat2-high.jsonl`:
  `66f9729676fa8b96ef046f378d9be02f4543aa0ff14187f4d8c4ded5198ba5ac`
- `/tmp/longmemeval-data/kt-luna-all-next20-v7-graph-v3-repeat2-high.jsonl`:
  `dbd076cabb600df8f3f946b4ecdadad5cd1b399c985c1b7a9f26986a10849a4d`

This freezes all-question activation for the full run. It still does not
satisfy the complete 500-row gate by itself.
