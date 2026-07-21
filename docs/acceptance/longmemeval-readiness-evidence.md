# LongMemEval readiness evidence

Date: 2026-07-21

## Contract mapping

| Scenario | Direct evidence | Result |
| --- | --- | --- |
| Roll back an invalid event batch | `event_batch_is_bounded_atomic_and_idempotent` posts a valid registration followed by a semantically invalid entity event and queries the ledger afterward. | HTTP error returned; zero events for the failed space. |
| Retry an accepted batch | The same API test posts an exact two-event batch twice and compares event IDs and ledger sequences. | Original receipts returned with `duplicate=true`; canonical count remains two. |
| Enforce batch bounds | API integration test covers zero submissions, 257 submissions, and a body one byte over 16 MiB. | HTTP 400, 400, and 413 respectively. |
| Match partial natural-language terms | `hybrid_exact_lane_suite` runs `Quest Component` where the terms occur on different eligible entities in Fast and AsOf modes, then repeats Fast ordering. | Both partial matches returned; repeated ordering is identical. |
| Observe query duration | `http_api_end_to_end` parses `Server-Timing: kt_query;dur=...` and checks the value is numeric and secret-safe. | Header present without changing the query response contract. |
| Stream, batch, and preserve benchmark labels | Python adapter tests exercise small-chunk JSON decoding, count-bounded batches, duplicate official corpus IDs, and omission of answer/evidence labels from ingest. | Nine focused adapter tests pass. |
| Retry transient requests | `test_api_client_retries_only_bounded_transient_status` injects HTTP 503 followed by success; `test_api_client_does_not_retry_non_transient_status` injects HTTP 400. | One bounded backoff occurs for 503; 400 is returned without retry. |
| Resume an interrupted run | `test_resume_skips_exact_completed_id_and_appends_missing_record` plus the disposable runtime resume below. | Exact completed ID is skipped; only the missing record is appended. |

## Disposable LongMemEval-S diagnostic

The source was the official cleaned S file outside the repository:

- file: `/tmp/longmemeval-data/longmemeval_s_cleaned.json`
- SHA-256: `d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442`
- file size: approximately 265 MiB; 500 total questions
- measured subset: first 10 questions, all non-abstention
- output SHA-256:
  `d2b4b96179abd4548a3b141e0f6f7862d6ef3c6e144a895f0884cc682bd554db`

A disposable PostgreSQL 17 container listened only on `127.0.0.1:55441` and
the source-built API listened only on `127.0.0.1:8791`. The installed service
and its database were not modified. Ingest used batches of 32 with one worker;
the fresh ten-question ingest-and-query run took 111.60 seconds and the Python
process peaked at 39,388 KiB RSS. A subsequent final-policy query-only pass
used exactly ten HTTP query requests and took 6.11 seconds.

The final single-query retrieval scores printed by the adapter were:

| Metric | Score |
| --- | ---: |
| Session `recall_all@5` | 1.0000 |
| Session `ndcg_any@5` | 1.0000 |
| Session `recall_all@10` | 1.0000 |
| Session `ndcg_any@10` | 1.0000 |
| Session `recall_all@50` | 1.0000 |
| Session `ndcg_any@50` | 1.0000 |

Per-question query duration ranged from 22.818 ms to 1,013.124 ms, with a
203.233 ms median. Re-running the same command with `--resume` took 1.70
seconds, kept exactly 10 lines, and preserved the output SHA-256 byte-for-byte.

The diagnostic also exposed two issues that were corrected before the final
pass:

- four concurrent 64-event batches exceeded the old 30-second client timeout,
  so safe defaults are now one worker, 32 events, and 120 seconds;
- two early S questions contain duplicate official session IDs, so canonical
  event identities now include a stable occurrence suffix while emitted
  `corpus_id` values remain unchanged for the official evaluator.

## Remaining limitations

The ten-question diagnostic above was followed by the complete run recorded
below. The remaining boundary is QA: Knowledge Twin still stores raw session
transcripts rather than extracted temporal facts, and no reader model or
official LLM judge was selected. Vector retrieval and a specialized projection
remain deferred by Decision 0004 until their comparative and operational gates
pass.

## Complete LongMemEval-S retrieval run

The complete 500-question cleaned S dataset was ingested and queried through a
source-built release API backed by a dedicated PostgreSQL 17 volume. The
installed service and its database were not modified.

- dataset SHA-256:
  `d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442`
- output: `/tmp/longmemeval-data/kt-s-full-500.jsonl`
- output SHA-256:
  `5afa8edbed1f516f13811131cff29ae06c728c4303e68cf4f702dea9de81dfb4`
- output size: 437,184,580 bytes; exactly 500 JSONL records and 500 unique
  question IDs in dataset order
- PostgreSQL state: 500 spaces and 48,734 immutable events, matching two
  structural events plus two events for each of 23,867 source sessions
- scoring population: 470 questions after the official exclusion of 30
  abstention records
- benchmark runner time across staged/resumed passes: approximately 72 minutes
  13 seconds; peak runner RSS 49,364 KiB
- query calls: exactly one per question; mean 368.770 ms, median 311.268 ms,
  p95 701.128 ms, maximum 1,183.605 ms

The official LongMemEval `print_retrieval_metrics.py` at repository revision
`9e0b455f4ef0e2ab8f2e582289761153549043fc` reproduced the adapter aggregate:

| Official session metric | Score |
| --- | ---: |
| `recall_all@5` | 0.7809 |
| `ndcg_any@5` | 0.8130 |
| `recall_all@10` | 0.8851 |
| `ndcg_any@10` | 0.8410 |

Additional diagnostics were `recall_any@5=0.9383`,
`recall_any@10=0.9745`, `recall_all@30=0.9723`, and
`recall_all@50=0.9745`. Eleven of the twelve `recall_all@50` misses contained
at least one gold session in the top 50 but not every required session; one
multi-session doctor-count question contained no gold session in the top 50.

The main quality gaps are concentrated in distributed evidence:

| Question type | Count | `recall_all@5` | `ndcg_any@5` | `recall_all@10` |
| --- | ---: | ---: | ---: | ---: |
| Multi-session | 121 | 0.6364 | 0.7445 | 0.7934 |
| Temporal reasoning | 127 | 0.6535 | 0.7433 | 0.8268 |
| Single-session preference | 30 | 0.8000 | 0.6372 | 0.8667 |
| Knowledge update | 72 | 0.9444 | 0.9181 | 0.9861 |
| Single-session assistant | 56 | 0.9643 | 0.9422 | 0.9643 |
| Single-session user | 64 | 0.9531 | 0.9317 | 1.0000 |

The full run exposed and fixed one more adapter compatibility issue: 32
official answers are JSON numbers rather than strings. Answers are never sent
to ingest or ranking, and the output now preserves their original JSON value.

## Repository verification

- `python3 -m unittest discover -s tools/longmemeval/tests -v`: 9 passed.
- `cargo fmt --all -- --check`: passed.
- `cargo test --workspace`: 221 passed; the declared specialized-projection
  performance gate remained intentionally ignored.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed with no
  warnings.
- `openspec validate --all --strict`: all four changes passed.
- `git diff --check`: passed.
