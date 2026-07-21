# LongMemEval benchmark evidence

Date: 2026-07-21

## Dataset and scope

- Official source: `xiaowu0162/longmemeval-cleaned`, file
  `longmemeval_oracle.json`.
- Downloaded outside the repository at
  `/tmp/longmemeval-data/longmemeval_oracle.json`; it is not a tracked asset.
- SHA-256:
  `821a2034d219ab45846873dd14c14f12cfe7776e73527a483f9dac095d38620c`.
- The file contains 500 questions. The pilot used the first five, with
  `--top-k 50`.

The oracle dataset retains only evidence sessions, so this pilot proves public
ingest, retrieval execution, ID mapping, and metric compatibility. Its perfect
recall is **not** a representative LongMemEval S/M result and must not be used
as a claim about retrieval quality amid filler sessions.

## Disposable runtime

A new `postgres:17-alpine` container was bound only to
`127.0.0.1:55439`, and the existing debug `twin-api` binary was bound only to
`127.0.0.1:8789`. The adapter used only `/v1/events` and `/v1/query`. The API
was stopped and the `--rm` PostgreSQL container was stopped after the run; the
installed Knowledge Twin database and service were not modified.

Command:

```bash
python3 tools/longmemeval/run_retrieval.py \
  --dataset /tmp/longmemeval-data/longmemeval_oracle.json \
  --output /tmp/longmemeval-data/kt-oracle-pilot-5.jsonl \
  --api-url http://127.0.0.1:8789 --limit 5 --top-k 50
```

## Observed result

- Runtime: 11.074 seconds.
- Output: five JSONL records; SHA-256
  `61e2b420860810192fbebdd38caf253fb389e235dcef74a7887d36385897e6ad`.
- Non-abstention aggregate count: 5.
- `recall_all@5`, `ndcg_any@5`, `recall_all@10`, `ndcg_any@10`,
  `recall_all@50`, and `ndcg_any@50`: `1.0000`.

At the time of this historical pilot, the runner worked around the foundation
FTS lane's multi-word AND behavior by issuing bounded token queries and fusing
PostgreSQL-revalidated IDs with RRF. The later
`improve-longmemeval-readiness` change supersedes that workaround with one
server-side any-term query; its separate evidence preserves the distinction.

## Acceptance mapping

| Scenario | Direct evidence |
| --- | --- |
| Isolate histories while preserving source sessions | `test_ingest_is_chronological_and_never_sends_labels_or_answers` proves chronological source-session events and omission of answer/evidence labels; the runtime uses one UUIDv5 space/root per question. |
| Emit official-compatible retrieval evidence | `test_retrieval_maps_result_entity_to_official_session_and_scores_it` plus the five-record output prove entity-to-session mapping and session metrics. |
| Report abstention and answer boundaries honestly | `test_abstention_identifier_is_not_needed_for_retrieval_record`; runner excludes `_abs` only from aggregates and the README requires a separately configured official QA judge. |

No QA accuracy was produced: no reader model or official LLM judge was
configured. The next meaningful result is a full S (then M) run using the
same data revision and a separately recorded reader/judge configuration.

## Initial LongMemEval-S retrieval measurement

The official cleaned S file was downloaded outside the repository:

- File: `longmemeval_s_cleaned.json`, 500 questions, approximately 265 MiB.
- SHA-256:
  `d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442`.
- Measured subset: the first ten questions, all non-abstention questions.

The source histories were first ingested through the public API into the same
kind of disposable database. Retrieval was then run sequentially to avoid
cross-question HTTP contention:

```bash
python3 tools/longmemeval/run_retrieval.py \
  --dataset /tmp/longmemeval-data/longmemeval_s_cleaned.json \
  --output /tmp/longmemeval-data/kt-s-score-10-sequential.jsonl \
  --api-url http://127.0.0.1:8789 --limit 10 --top-k 50 \
  --workers 1 --skip-ingest
python3 /path/to/LongMemEval/src/evaluation/print_retrieval_metrics.py \
  /tmp/longmemeval-data/kt-s-score-10-sequential.jsonl
```

The official retrieval reporting script produced:

| Metric | Score |
| --- | ---: |
| Session `recall_all@5` | 1.0000 |
| Session `ndcg_any@5` | 0.9631 |
| Session `recall_all@10` | 1.0000 |
| Session `ndcg_any@10` | 0.9631 |

The JSONL output SHA-256 was
`65188a04dacd1f1e63f868dc20613f5a06fc75bad2593bc0ab4631504081f59c`.
This is an **initial ten-question S sample**, not the complete 500-question
LongMemEval-S score. It also remains retrieval-only, not a reader/judge QA
accuracy result.

The current batch/streaming/single-query diagnostic is recorded in
`docs/acceptance/longmemeval-readiness-evidence.md`; the values above remain
historical and were not rewritten after the retrieval policy changed.
