# Benchmark Records

This page records completed measurements. It does not present an adoption
threshold, a production-capacity claim, or answer-quality results that were
not measured. Benchmark inputs and outputs remain outside the repository when
their licenses or sizes require it; their recorded SHA-256 digests identify the
exact artifacts used.

## LongMemEval-S retrieval

The complete run used the official cleaned LongMemEval-S dataset with a
source-built release API and a dedicated PostgreSQL 17 volume. It measured
session retrieval only: no reader model or LLM judge was configured, so these
numbers are not question-answering accuracy.

| Field | Recorded value |
| --- | --- |
| Dataset | `longmemeval_s_cleaned.json`, 500 questions, about 265 MiB |
| Dataset SHA-256 | `d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442` |
| Scored population | 470 questions; the official evaluator excluded 30 abstention records |
| Database state | 500 spaces, 48,734 immutable events, and 23,867 source sessions |
| Runner time | About 72 minutes 13 seconds across staged/resumed passes |
| Peak runner RSS | 49,364 KiB |
| Query requests | One per question |
| Query time | mean 368.770 ms; median 311.268 ms; p95 701.128 ms; max 1,183.605 ms |
| Output | 500 JSONL records in dataset order; SHA-256 `5afa8edbed1f516f13811131cff29ae06c728c4303e68cf4f702dea9de81dfb4` |
| Evaluator | LongMemEval `print_retrieval_metrics.py` at `9e0b455f4ef0e2ab8f2e582289761153549043fc` |

| Official session metric | Observed score |
| --- | ---: |
| `recall_all@5` | 0.7809 |
| `ndcg_any@5` | 0.8130 |
| `recall_all@10` | 0.8851 |
| `ndcg_any@10` | 0.8410 |
| `recall_any@5` | 0.9383 |
| `recall_any@10` | 0.9745 |
| `recall_all@30` | 0.9723 |
| `recall_all@50` | 0.9745 |

The detailed evidence, including the command, dataset handling, and
per-question analysis, is in
[`docs/acceptance/longmemeval-readiness-evidence.md`](docs/acceptance/longmemeval-readiness-evidence.md).

## PostgreSQL hybrid-query decision workload

This deterministic workload used PostgreSQL 17 in the unmodified
`postgres:17-alpine` testcontainer on a shared development host. It seeded
10,000 entities and 20,000 active relations in one recursive root scope and
one profile namespace, ran three warmups, then measured five iterations per
lane in the Rust test profile. Every query included normal permission,
validity, watermark, and canonical-event revalidation.

| Workload | p50 | p95 | Recorded observation |
| --- | ---: | ---: | --- |
| Exact lookup of 3 entity IDs | 2,792.0 ms | 3,186.7 ms | Completed |
| Tag query for active status | 4,213.8 ms | 5,199.8 ms | Completed |
| FTS query `entity active` | — | — | Warmup timed out at 5 s |
| Graph traversal, depth 3 | 3,905.1 ms | 4,178.4 ms | Completed |
| Combined exact, tag, FTS, and graph | — | — | Warmup timed out at 5 s |

Reproduce the measurement with:

```bash
BENCH_ENTITIES=10000 BENCH_RELATIONS=20000 BENCH_ITERATIONS=5 \
  cargo test -p twin-storage-postgres --test bench_hybrid -- --ignored --nocapture
```

The workload design, environment, and known limits are documented in
[`docs/decisions/0004-specialized-projection-benchmark.md`](docs/decisions/0004-specialized-projection-benchmark.md).

## Scope and limits

- The LongMemEval result is retrieval evaluation over session identifiers, not
  reader/judge answer accuracy.
- The PostgreSQL run is a five-sample shared-host development measurement, not
  deployment-like or multi-tenant capacity evidence.
- LongMemEval-V2 integration is included in this repository, but no completed
  V2 result is recorded here. Its adapter and execution procedure are in
  [`tools/longmemeval-v2/README.md`](tools/longmemeval-v2/README.md).
- Historical pilots and selected-failure diagnostics remain in their evidence
  files. They are intentionally excluded from the tables above because their
  subset or selection method is not comparable to the complete run.
