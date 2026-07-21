## Context

The benchmark adapter currently submits one event per HTTP request. A typical
LongMemEval-S question produced 108 events, while the 500-question dataset is
approximately 265 MiB. The FTS lane uses `plainto_tsquery`, whose all-term
semantics returned no candidates for natural-language questions until the
client split each question into as many as twelve requests and fused the IDs.
Parallel execution also exposed the need for explicit retry and resume state.

## Goals / Non-Goals

**Goals:**

- reduce HTTP and transaction overhead without bypassing the public Pack or
  PostgreSQL authority boundary;
- perform one server-side lexical query per benchmark question;
- make query duration and per-question benchmark timing observable;
- bound memory use to approximately one dataset entry and make partial output
  safely resumable;
- retain deterministic idempotency and question isolation.

**Non-Goals:**

- do not add vector retrieval or a specialized store before its comparative
  operational gate;
- do not infer or promote conversational facts automatically;
- do not select, call, or pay for a reader or judge model;
- do not change append-only history, source provenance, hard filters, or final
  PostgreSQL candidate revalidation.

## Decisions

### Atomic batch append

`POST /v1/events/batch` accepts one manifest and 1–256 ordered submissions in
a body capped at 16 MiB. All submissions are validated before the transaction,
then applied in one transaction using the same canonical append helper as the
single-event endpoint. Any failure rolls back the entire batch. Duplicate
submissions return their original receipts without weakening conflicts.

### Any-term FTS with deterministic ranking

The FTS lane converts normalized lexemes into one OR tsquery and continues to
rank by `ts_rank_cd`, with entity identity as the deterministic tie-break.
Hard filters and canonical revalidation remain before lane ranking. This
matches natural-language retrieval better than all-term matching and removes
benchmark-only client fusion.

### HTTP and benchmark timing

The query endpoint adds a standards-compatible `Server-Timing` duration. The
runner also records ingest and query elapsed milliseconds in each JSONL record;
these values are diagnostics and not canonical benchmark inputs.

### Streaming, retry, and resume

The runner incrementally decodes the top-level JSON array, writes and flushes
one JSONL result at a time, retries only transient 408/429/503 responses with a
bounded backoff, and can append while skipping question IDs already present in
an output file. Source labels and answers remain unavailable to ingest and
ranking.

## Risks / Trade-offs

- [OR matching increases recall and may reduce precision] → retain rank-based
  metrics and deterministic tie-breaks; later compare BM25/vector lanes behind
  the accepted projection gate.
- [Large atomic batches hold locks longer] → cap count and body size and let the
  runner use a smaller default batch.
- [Resume trusts prior output identity] → resume only by exact question ID and
  document that dataset hash and runner configuration must match.
- [Reader/QA remains incomplete] → emit official-compatible retrieval context
  and keep model selection as a separately authorized integration.
