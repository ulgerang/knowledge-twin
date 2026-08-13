# LongMemEval retrieval benchmark

This adapter measures Knowledge Twin's public-API FTS retrieval against the
official LongMemEval evidence-session labels. It is deliberately not an LLM
answering system: transcript ingest and retrieval need no API key, while QA
correctness needs a reader model plus the benchmark's official LLM judge.

## Obtain the data

Do not commit benchmark data or full generated logs. Download the current
official cleaned oracle set to an ignored local directory:

```bash
mkdir -p .local/longmemeval
curl --fail --location --output .local/longmemeval/longmemeval_oracle.json \
  https://huggingface.co/datasets/xiaowu0162/longmemeval-cleaned/resolve/main/longmemeval_oracle.json
sha256sum .local/longmemeval/longmemeval_oracle.json
```

The oracle file is a useful retrieval smoke/pilot dataset because it retains
only evidence sessions. For the normal S or M benchmark, download the
corresponding `longmemeval_s_cleaned.json` or `longmemeval_m_cleaned.json` from
the same official dataset, then use the identical command below.

## Run a retrieval pilot

Use a disposable API/database for benchmark ingestion: events are append-only.
With a loopback `twin-api` already running, execute a five-question pilot:

```bash
python3 tools/longmemeval/run_retrieval.py \
  --dataset .local/longmemeval/longmemeval_oracle.json \
  --output .local/longmemeval/kt-oracle-pilot.jsonl \
  --limit 5 --top-k 50 --workers 1 --batch-size 32
```

The script creates a deterministic space and root scope per question, appends
each complete timestamped session through bounded `POST /v1/events/batch`
transactions, then sends the complete question once through `POST /v1/query`.
The server normalizes its lexemes, applies any-term FTS ranking, and
revalidates every result against PostgreSQL hard filters. Rerunning exactly the
same dataset reuses the same event and idempotency IDs. To query an
already-ingested run, add `--skip-ingest`.

`--workers` runs separate question spaces concurrently while preserving event
order within one question. Keep it no higher than the API database pool size;
the installed default is 10. Each question also has a distinct producer ID, so
the canonical idempotency lock remains isolated to that question.

The dataset's top-level JSON array is decoded incrementally, so the 265 MiB S
file is not loaded as one Python object. Each JSONL result is flushed
immediately and includes per-question ingest and query elapsed milliseconds.
HTTP 408, 429, and 503 responses are retried with bounded exponential backoff.
After an interruption, repeat the same dataset, hash, limit, and retrieval
configuration with `--resume`; exact question IDs already present in the
output are included in the aggregate but are not ingested or queried again:

```bash
python3 tools/longmemeval/run_retrieval.py \
  --dataset .local/longmemeval/longmemeval_s_cleaned.json \
  --output .local/longmemeval/kt-s.jsonl \
  --top-k 50 --workers 1 --batch-size 32 --resume
```

Resume does not infer configuration compatibility. The operator must preserve
the dataset SHA-256 and runner options recorded for the original output.

It writes LongMemEval-compatible JSONL records and prints the same
session-level aggregate names used by the official retrieval report. The
benchmark's `has_answer`, `answer_session_ids`, and answer are not sent to
Knowledge Twin; they are consulted only after retrieval to calculate metrics.
Questions whose IDs end in `_abs` remain in the JSONL but are excluded from
retrieval aggregates, matching the official evaluator.

## QA accuracy is a separate experiment

The output contains the top-k session transcripts. A reader model must produce
one `{"question_id", "hypothesis"}` JSONL record per question from that
context. Then clone the official MIT-licensed LongMemEval repository outside
this project and run its evaluator with credentials or a compatible local
judge:

```bash
python3 src/evaluation/evaluate_qa.py gpt-4o hypotheses.jsonl \
  /absolute/path/longmemeval_oracle.json
```

Do not report that QA score as a storage-only metric. Record the reader model,
judge model, dataset filename and SHA-256, `--top-k`, retrieval mode, run
duration, and any failures.

## Compare a label-blind semantic projection

`semantic_projection.py` is a disposable comparison tool for the active
semantic-memory OpenSpec change. It consumes an existing lexical JSONL run,
copies only projection-safe fields into an immutable ranking input, derives
versioned memory units, and checkpoints normalized local embeddings by exact
model revision and input digest. Its SQLite file is an experiment cache, not a
runtime database or canonical authority.

Use a separate virtual environment and an exact model snapshot revision:

```bash
python3 tools/longmemeval/semantic_projection.py \
  --input .local/longmemeval/kt-s.jsonl \
  --output .local/longmemeval/kt-s-semantic.jsonl \
  --cache .local/longmemeval/semantic-cache.sqlite3 \
  --model snowflake/snowflake-arctic-embed-xs \
  --model-revision fastembed-0.7.4/snowflake-arctic-embed-xs@EXACT_SNAPSHOT \
  --model-cache .local/longmemeval/model-cache \
  --unit-kind personal_sentence --max-chars 900 \
  --lexical-weight 0.1 --semantic-weight 1 --resume
```

For the production-shaped cascade, first generate a pinned larger top-k input
through the PostgreSQL API, then add `--semantic-candidate-count 200`. Only
those already hard-filtered lexical candidates are embedded. The bound is part
of the projector and merge signatures; an empty lexical list falls back to the
full semantic path.

Gold answer, evidence-session, question-type, abstention, and turn-label fields
cannot cross the ranking boundary. They are consulted only after ranked IDs
exist, for official-compatible output and metrics. A candidate policy remains
experimental until all complete quality, PostgreSQL revalidation, visible
watermark, deletion/rebuild, latency, and storage gates pass.

## Compare schema-bound GPT-5.6 Luna projections

`luna_query_planner.py` invokes Codex in an empty temporary directory with a
read-only sandbox, ephemeral session, ignored repository/user instructions,
an empty MCP configuration, and a bounded JSON schema. The versioned
`codex-json-no-tools-v1` policy explicitly disables shell, browser, computer,
app, plugin, image, workspace-dependency, MCP-discovery, and delegation tool
surfaces. The provider receives only the opaque request key, question, and
question date. It never receives transcripts or benchmark-only fields:

```bash
python3 tools/longmemeval/luna_query_planner.py \
  --input .local/longmemeval/kt-s-semantic.jsonl \
  --output .local/longmemeval/luna-plans.jsonl \
  --model gpt-5.6-luna --reasoning-effort low --repeat 2 --resume
```

Free-form aspect wording can vary across repeated calls. An unstable plan is
recorded and rejected rather than silently changing retrieval. The planner is
not an answerer and its output is never canonical.

`luna_candidate_reranker.py` is a separate, optional evidence stage for
already PostgreSQL-eligible ranked candidates. It strips assistant text,
replaces real corpus IDs with per-request tokens, supplies bounded user-memory
units, and accepts only candidate/unit tokens that were actually supplied.
Schema v4 asks the model to return bounded opaque evidence obligations and bind
each evidence item to them. The evidence window accepts up to ten items and ten
obligations so questions with more than five gold sessions become representable,
while a separate five-token promotion constant keeps the displayed top-five
and top-ten output semantics unchanged. Repeated calls must agree on intent, aggregation,
and obligation kinds; only repeat-intersection bindings may cover the canonical
obligations. Complete evidence is ordered by marginal obligation coverage,
support, directness, and stable source rank. The executor does not parse the
question with language-specific cues or stemming, and does not lexically add
unselected candidates. Schema v4 supports only the `all` selection policy, so
non-English questions are not filtered by an English aggregation router.
Invalid output, unstable frames, incomplete coverage,
exhausted bounded retries, unknown tokens, and empty consensus preserve the
original rank:

```bash
python3 tools/longmemeval/luna_candidate_reranker.py \
  --input .local/longmemeval/kt-s-semantic.jsonl \
  --output .local/longmemeval/kt-s-luna.jsonl \
  --model gpt-5.6-luna --reasoning-effort high \
  --candidate-count 50 --max-candidate-chars 4000 \
  --repeat 2 --provider-retries 1 --min-support-strength 1 \
  --selection-policy all --resume
```

`--candidate-count` is bounded to 64. The default 50-candidate policy remains
the primary comparison; use 64 only with a PostgreSQL-produced full-space
ranking. Candidate count is part of the final merge signature, so the two
policies cannot be combined.

Use one or more `--attempt-cache` arguments with prior reranker JSONL files to
replay model attempts only when model, CLI, prompt, schema, and safe-input
digests all match. The provider version includes the no-tools policy, so
pre-lockdown artifacts never match a current cache or final merge. Duplicate
question IDs across caches are rejected. Replay runs the deterministic
consensus and fusion policy without another model call.
Luna remains an experimental candidate projection until the complete 500-row
gate passes; it cannot write assertions, relations, or canonical events.

Long semantic runs can be split into ordered fragments. After every fragment
finishes, merge them without decoding the full dataset into memory:

```bash
python3 tools/longmemeval/merge_ranked_outputs.py \
  --source-order .local/longmemeval/kt-s.jsonl \
  --fragment .local/longmemeval/semantic-first20.jsonl \
  --fragment .local/longmemeval/semantic-next20.jsonl \
  --fragment .local/longmemeval/semantic-remaining460.jsonl \
  --output .local/longmemeval/semantic-full500.jsonl
```

Add `--require-luna-signature` when merging final Luna fragments. It rejects a
missing or mismatched provider, model, prompt, schema, consensus, graph,
evidence/obligation/promotion bound, candidate-bound, repeat, retry, or
activation policy before copying bytes.
Long Luna runs can likewise be partitioned with zero-based `--offset` and
record-count `--limit`; merge rejects any overlap or gap.

For a comparison that reranks a pinned non-semantic input, pass a revision
containing the exact input hash to every fragment, for example
`--base-ranking-revision lexical500-jsonl-sha256:<sha256>`. The final merger
requires this revision when semantic diagnostics are absent and rejects mixed
or mismatched base rankings. This keeps the lexical and semantic comparisons
independent instead of silently combining their candidates.

The merge rejects duplicate, missing, or extra question IDs and any mismatch
in model, memory-unit, fusion, weight, or source-watermark signature. It copies
each ranked JSONL record byte-for-byte in the authoritative source order and
prints the completed output hash.
# Candidate Claim retrieval

The historical baseline remains `--retrieval-mode fts` (the default).  To run
the opt-in candidate projection experiment, use `--retrieval-mode claims` with
a newly ingested corpus:

```bash
python3 tools/longmemeval/run_retrieval.py --dataset DATA.json --output claims.jsonl --retrieval-mode claims
```

Claims mode creates a Pack-owned external-projection Lens over UTF-8 user-turn
spans, indexes normalized lexical tokens as candidate Claims, records coverage
including zero-output transcripts, and reads them through Working Memory.  It
is a lexical candidate index, not semantic fact or relation inference.  Its
request/cost profile differs from FTS and results must be compared using the
same corpus with no labels passed to extraction or ranking.

## Adaptive Claim evidence routing

`--retrieval-mode claims-evidence` first performs exactly the same Claim
candidate retrieval as `claims`, then uses the bounded evidence adjudicator.
Schema v4 supports only `--router-policy all`: every question reaches the same
multilingual obligation extractor, and repeat disagreement or incomplete
coverage preserves the original Claim ranking.

```bash
python3 tools/longmemeval/run_retrieval.py \
  --dataset DATA.json --output claims-evidence.jsonl \
  --retrieval-mode claims-evidence \
  --reranker-model gpt-5.6-luna --reranker-reasoning-effort high \
  --reranker-timeout-seconds 120 --reranker-candidate-count 50 \
  --reranker-max-candidate-chars 4000 --reranker-repeat 2 \
  --reranker-provider-retries 1 --reranker-min-support-strength 1
```

The provider receives only the question, question date, request-local candidate
tokens, and bounded user-authored evidence from already eligible Claim results.
It never receives the answer, answer-session IDs, question type, metrics, real
corpus IDs, or assistant turns. Schema-invalid output, provider failure, empty
consensus, and retry exhaustion preserve the original Claim rank. Optional
`--reranker-temporal-partition` applies the shared deterministic date partition
only after evidence adjudication.

Candidate retrieval uses the larger of `--top-k` and
`--reranker-candidate-count`, while the emitted result is still truncated to
`--top-k`. This lets bounded evidence adjudication promote a relevant item that
started below the requested output cutoff.

Each composed result records `adaptive_memory_reranker` diagnostics, including
the router decision and policy, provider/model/version, prompt and schema
versions, safe-input digest, evidence or fallback status, and provider timing.
This is a read-only benchmark task view: it cannot write canonical events,
Claims, Referents, or entity merges. It remains an opt-in measurement path;
the four-case regression result is recorded in
`docs/acceptance/adaptive-memory-routing-evidence.md`, while a complete
benchmark comparison still requires separate live measurement.
