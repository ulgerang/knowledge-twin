# LongMemEval-V2 benchmark adapter

This adapter runs the **LongMemEval-V2** benchmark
(`github.com/xiaowu0162/LongMemEval-V2`) against the Knowledge Twin public API.
V2 is a distinct benchmark from V1: it evaluates whether a memory system can
turn web-agent **trajectories** (screenshot + AXTree state sequences) into
knowledge that a reader model uses to answer questions about a customized
environment. Success is measured by answer accuracy and query latency
(LAFS — Latency-Accuracy Frontier Score), not session recall.

## What this adapter does

- **Indexes** each trajectory's text (AXTree accessibility tree, thoughts,
  actions, URL) as immutable Knowledge Twin events via `POST /v1/events/batch`.
- **Retrieves** matched state slices via `POST /v1/query` with the FTS lane.
- **Returns** each match as a memory-context item: a text summary of the state
  plus the matched step's screenshot path (so the reader model sees the page).
- **Never sends** gold answers, `eval_function`, answer-session IDs, or any
  benchmark label to Knowledge Twin or to the reader context.

PostgreSQL remains the only canonical authority. The FTS index is a rebuildable
projection; the adapter re-ingests trajectories on every run.

## Relationship to V1

| Aspect | V1 (`tools/longmemeval/`) | V2 (`tools/longmemeval-v2/`) |
|---|---|---|
| Data domain | Chat sessions (JSON) | Web-agent trajectories (screenshots + AXTree) |
| Interface | Standalone retrieval script | Official `Memory` ABC (`insert` / `query`) |
| Metric | Session recall@k | Answer accuracy + LAFS (latency) |
| Profile | `longmemeval.conversation` | `longmemeval.trajectory` |
| Facet | `lme:transcript` | `lme:axtree` |

The two adapters share no namespace, profile, or facet — they can run against
the same database without collision.

## Prerequisites

1. **LongMemEval-V2 repository** cloned locally (external prior art, not copied):

   ```bash
   git clone https://github.com/xiaowu0162/LongMemEval-V2 /path/to/lme-v2
   pip install -r /path/to/lme-v2/requirements.txt
   ```

2. **Knowledge Twin API** running (loopback):

   ```bash
   cargo run -p twin-api
   # serves http://127.0.0.1:8080
   ```

3. **Reader and evaluator models** for full QA evaluation (not needed for
   `--skip-evaluation`). The reader defaults to `Qwen/Qwen3.5-9B`
   (`--reader-base-url`, loopback OpenAI-compatible endpoint). The evaluator
   defaults to the same Ollama-routed DeepSeek cloud model the V1 reranker
   uses, `deepseek-v4-flash:0731-cloud`, reached at
   `--evaluator-base-url` (`http://127.0.0.1:11434/v1`) and authenticated via
   `OLLAMA_API_KEY`. Override either via `--reader-*` / `--evaluator-*` flags
   or environment variables. The adapter does not call OpenAI.

## Obtain the data

Do not commit benchmark data. Download the official V2 dataset to an ignored
local directory:

```bash
python3 tools/longmemeval-v2/download_data.py \
  --harness-root /path/to/lme-v2 \
  --data-root .local/longmemeval-v2 \
  --tier small
```

This wraps the official `data/download_data.py`, `prepare_data.py`, and
`validate_data.py` in sequence. The dataset includes questions, trajectories,
haystack mappings, and screenshot archives (~tens of GB for the full set).

## Run the benchmark

### Step 1: Build memory only (no reader model needed)

Verify that trajectory ingestion and retrieval work end-to-end before spending
reader-model budget:

```bash
python3 tools/longmemeval-v2/run_v2.py \
  --harness-root /path/to/lme-v2 \
  --data-root .local/longmemeval-v2 \
  --domain web --tier small \
  --output-dir .local/lme-v2-runs/kt-web-small \
  --api-url http://127.0.0.1:8080 \
  --save-memory --skip-evaluation --limit 5
```

This ingests the first 5 questions' trajectories, builds the memory workspace,
and exits. Inspect `output-dir/memory_state/` and the prompt rows to confirm
retrieval quality.

### Step 2: Full evaluation (reader + evaluator)

```bash
python3 tools/longmemeval-v2/run_v2.py \
  --harness-root /path/to/lme-v2 \
  --data-root .local/longmemeval-v2 \
  --domain web --tier small \
  --output-dir .local/lme-v2-runs/kt-web-small \
  --api-url http://127.0.0.1:8080
```

The harness will:
1. Build memory (ingest trajectories → Knowledge Twin).
2. For each question, query the memory for context slices.
3. Send the context + question to the reader model.
4. Score each answer with the evaluator (LLM judge).
5. Write `per_question.jsonl`, `aggregated_metrics.json`, and
   `prompt_build_summary.json`.

### Run both domains

V2 evaluates two domains (`web`, `enterprise`). Run each separately:

```bash
for DOMAIN in web enterprise; do
  python3 tools/longmemeval-v2/run_v2.py \
    --harness-root /path/to/lme-v2 \
    --data-root .local/longmemeval-v2 \
    --domain "$DOMAIN" --tier small \
    --output-dir ".local/lme-v2-runs/kt-${DOMAIN}-small" \
    --api-url http://127.0.0.1:8080
done
```

## Compute LAFS

After completing runs for both domains, compute the LAFS gain using the
official leaderboard script:

```bash
cd /path/to/lme-v2
python3 leaderboard/combine_aggregated_metrics.py \
  --web /abs/path/.local/lme-v2-runs/kt-web-small/aggregated_metrics.json \
  --enterprise /abs/path/.local/lme-v2-runs/kt-enterprise-small/aggregated_metrics.json \
  --output /abs/path/.local/lme-v2-runs/combined_metrics.json

python3 leaderboard/compute_lafs.py \
  --tier small \
  --combined-metrics /abs/path/.local/lme-v2-runs/combined_metrics.json
```

The LAFS gain measures how much Knowledge Twin improves the
accuracy-latency frontier over the fixed reference baseline.

## How it works

```
trajectory.jsonl
   │
   ▼  insert(trajectory)
   ├── space_registered        (per trajectory)
   ├── scope_created           (per trajectory)
   ├── entity_registered       (per state)
   └── entity_state_facet_set  (facet=lme:axtree, value=AXTree+thoughts+actions+url)
                │
                ▼  PostgreSQL (canonical authority, append-only)
                │
   query(question)
   ├── POST /v1/query (enabled_lanes=["fts"], fts_text=question)
   └── per-trajectory scope query, merge top-k results
                │
                ▼
   list[MemoryContextItem]
   ├── {type: "text",  value: "[trajectory=... state=...]\n<AXTree summary>"}
   └── {type: "image", value: "/abs/path/screenshots/<traj>/<step>.png"}
```

## Files

| File | Purpose |
|---|---|
| `kt_memory.py` | `KnowledgeTwinMemory` — implements the V2 `Memory` ABC |
| `run_v2.py` | CLI wrapper: prepares data, builds config, invokes harness |
| `download_data.py` | Convenience wrapper for official download/prepare/validate |
| `memory_configs/knowledge_twin.json` | Reference memory config |
| `tests/test_kt_memory.py` | Offline unit tests (no network, no API, no data) |

## Tests

```bash
python3 tools/longmemeval-v2/tests/test_kt_memory.py
```

All tests are fully offline and deterministic. They verify event construction,
label isolation, FTS query shape, screenshot resolution, batch boundaries, and
HTTP retry behavior using a duck-typed `FakeClient`.

## Limitations

- **Text-only FTS**: retrieval matches on AXTree/thoughts/action/URL text.
  Visual similarity between screenshots is not measured by the retrieval lane.
- **Per-trajectory query fan-out**: each trajectory gets its own FTS query,
  bounded by `--top-k`. A haystack with many trajectories issues one query per
  trajectory.
- **Idempotent reruns**: deterministic UUIDs mean rerunning the same dataset
  reuses the same event IDs. The append-only ledger de-duplicates them.
- **QA accuracy requires external models**: the adapter measures retrieval
  only. The reader and evaluator models must be supplied by the operator.
