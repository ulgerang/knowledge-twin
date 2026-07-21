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
Repeated calls use a versioned unique-coherent-component-or-intersection
policy. A deterministic TF-IDF evidence graph can add a candidate only when
two accepted anchors agree, and can remove only one isolated outlier from a
stable five-item set. Invalid output, exhausted bounded retries, unknown
tokens, and empty consensus preserve the original rank:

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
candidate-bound, repeat, retry, or activation policy before copying bytes.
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
