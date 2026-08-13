# BEAM retrieval benchmark

This adapter measures Knowledge Twin's public-API FTS retrieval against the
BEAM ("Beyond a Million Tokens") long-term-memory benchmark. BEAM contains
multi-scale conversations (100K, 500K, 1M, 10M tokens) across coding, math,
health, finance, and personal domains, with 2,000 probing questions targeting
ten distinct memory abilities.

It follows the same retrieval-vs-QA split as the LongMemEval adapter:
transcript ingest and retrieval need no API key, while answer correctness
needs a reader model plus BEAM's official LLM-as-a-judge evaluator.

## Dataset

BEAM is licensed **CC BY-SA 4.0** (dataset) and **MIT** (code). Do not commit
benchmark data into this repository. Clone the official repository to a local
directory outside the project tree:

```bash
git clone https://github.com/mohammadtavakoli78/BEAM.git /path/to/BEAM
```

Each chat lives under `chats/<SIZE>/<chat_id>/` and contains:

- `chat.json` — a list of batches, each with turn-groups of alternating
  user/assistant messages. Every message has a unique integer `id` shared
  across the whole chat.
- `probing_questions/probing_questions.json` — ten question types with gold
  `source_chat_ids` labels that reference message ids.

## How the adapter maps BEAM to Knowledge Twin

| BEAM concept | Knowledge Twin entity |
|---|---|
| One chat | One space + root scope |
| A turn-group (user+assistant message pair) | One entity with a `beam:transcript` facet |
| `source_chat_ids` message ids | Gold evidence — resolved to the turn-group entity that contains each message id |

The adapter ingests every turn-group transcript through bounded
`POST /v1/events/batch` transactions, then sends each probing question once
through `POST /v1/query`. The server normalizes lexemes, applies any-term FTS
ranking, and revalidates every result against PostgreSQL hard filters.

### Gold label normalization

BEAM's `source_chat_ids` takes three shapes:

- `list[int]` — 7 question types (event_ordering, information_extraction, …)
- `dict[str, list[int]]` — 3 types (contradiction_resolution,
  knowledge_update, temporal_reasoning) with type-specific key names
- **absent** — abstention questions have no gold evidence

The adapter flattens all shapes to a single message-id set, resolves each id
to its containing turn-group entity, and computes recall/nDCG at cutoffs
1, 3, 5, 10, 30, 50. Abstention questions are emitted to the JSONL but
excluded from the retrieval aggregate, matching the LongMemEval adapter's
`_abs` handling.

## Run a retrieval pilot

With a loopback `twin-api` already running, evaluate the first three 100K
chats (60 probing questions):

```bash
python3 tools/beam/run_retrieval.py \
  --beam-root /path/to/BEAM \
  --chat-size 100K \
  --output .local/beam/kt-100k-pilot.jsonl \
  --start-index 0 --end-index 3 --top-k 50 --workers 1 --batch-size 32
```

To query an already-ingested run without re-ingesting, add `--skip-ingest`.
To resume after an interruption, add `--resume`.

`--workers` runs separate chats concurrently. Keep it no higher than the API
database pool size; the installed default is 10.

## Retrieval modes

The `--retrieval-mode` flag selects the lane used to rank turn-groups. Both
modes share the same ingest, gold-resolution, and metric code.

- **`fts` (default)** — PostgreSQL full-text ranking. No extra API calls.
- **`claims`** — candidate Lens token-mention projection. After ingest the
  adapter projects each turn-group's user-turn slices into
  `beam:mentions-token` claims through the four-step candidate-projection
  lifecycle (`/v1/candidate-projections/lens-runs` → `/claims` → `/coverage`
  → `/finalize`), then ranks entities per question token via
  `/v1/working-memory`. The claim lens is lexical, so `claims` mode needs no
  external model. It cannot be combined with `--skip-ingest` because the
  projection must follow a fresh ingest of the chat.
- **`semantic`** — FastEmbed vector projection. Requires two steps: first
  project turn-group embeddings into the semantic memory sink, then query with
  the semantic lane fused with FTS via the server's weighted RRF policy. This
  is the only mode that addresses paraphrase questions directly (lexical
  overlap is not required). Needs the `fastembed` Python package and a one-time
  ONNX model download; no API key.

```bash
python3 tools/beam/run_retrieval.py \
  --beam-root /path/to/BEAM \
  --chat-size 100K \
  --output .local/beam/kt-100k-claims.jsonl \
  --retrieval-mode claims \
  --start-index 0 --end-index 3 --top-k 50 --workers 1 --batch-size 32
```

For semantic mode, ingest once, project embeddings, then query:

```bash
# 1. Ingest transcripts (any mode; fts is fastest).
python3 tools/beam/run_retrieval.py \
  --beam-root /path/to/BEAM --chat-size 100K \
  --output .local/beam/kt-100k-semantic.jsonl \
  --retrieval-mode fts --skip-ingest=false \
  --start-index 0 --end-index 3

# 2. Project turn-group embeddings into the semantic memory sink.
python3 tools/beam/semantic_projection.py \
  --beam-root /path/to/BEAM --chat-size 100K \
  --start-index 0 --end-index 3

# 3. Query with the semantic lane fused with FTS.
python3 tools/beam/run_retrieval.py \
  --beam-root /path/to/BEAM --chat-size 100K \
  --output .local/beam/kt-100k-semantic.jsonl \
  --retrieval-mode semantic --skip-ingest \
  --start-index 0 --end-index 3 --top-k 50
```


### CLI arguments

| Argument | Default | Description |
|---|---|---|
| `--beam-root` | _required_ | Path to the cloned BEAM repository |
| `--chat-size` | _required_ | One of 100K, 500K, 1M, 10M |
| `--output` | _required_ | JSONL retrieval output path |
| `--api-url` | `http://127.0.0.1:8787` | Knowledge Twin loopback API |
| `--start-index` | 0 | Starting chat directory index |
| `--end-index` | all | Ending chat directory index (exclusive) |
| `--top-k` | 50 | Returned turn-groups per question (1–1000) |
| `--workers` | 1 | Concurrent chats (1–32) |
| `--batch-size` | 32 | Events per atomic batch (1–256) |
| `--skip-ingest` | off | Query already-ingested histories |
| `--retrieval-mode` | `fts` | Retrieval lane: `fts`, `claims`, or `semantic` |
| `--semantic-model` | `all-MiniLM-L6-v2` | FastEmbed model for `semantic` query embeddings |
| `--resume` | off | Append only question IDs missing from existing JSONL |

## Output format

Each JSONL line is one probing-question result:

```json
{
  "question_id": "beam-100K-1-information_extraction-0",
  "question_type": "information_extraction",
  "question": "When does my first sprint end?",
  "answer": "March 29",
  "source_chat_ids": [0, 2],
  "gold_message_ids": [0, 2],
  "benchmark_diagnostics": {
    "ingest_elapsed_ms": 1234.5,
    "query_elapsed_ms": 45.2,
    "retrieval_mode": "fts",
    "chat_size": "100K",
    "chat_id": "1"
  },
  "retrieval_results": {
    "query": "When does my first sprint end?",
    "ranked_items": [
      {"corpus_id": "0", "text": "...", "timestamp": "2024-03-15T00:00:00Z"}
    ],
    "metrics": {
      "session": {"recall_any@5": 1.0, "recall_all@5": 1.0, "ndcg_any@5": 1.0}
    }
  }
}
```

## QA accuracy is a separate experiment

The JSONL output contains ranked turn-group transcripts. A reader model must
produce an answer from that context, then BEAM's official evaluator scores it
with an LLM-as-a-judge. Clone the official BEAM repository outside this
project and run its evaluation pipeline. Do not report a QA score as a
storage-only metric. Record the reader model, judge model, chat size and
range, `--top-k`, run duration, and any failures.

## Scope and limits

- This adapter measures **retrieval only**. It is not an LLM answering system.
- Gold answers, gold message ids, and rubrics never cross the ingest boundary.
- The 10M chat size has ~20,000 messages per chat and may require higher
  `--batch-size` or longer timeouts.
- Retrieval metrics reflect turn-group resolution, not the official BEAM
  memory-ability scores.
