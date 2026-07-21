## Context

LongMemEval-cleaned contains 500 timestamped conversation histories and
labels evidence sessions. Its official retrieval evaluator scores ranked
session or turn identifiers; its answer evaluator calls a separately
configured LLM judge. Knowledge Twin exposes a loopback public append and
structured-query API but intentionally does not provide natural-language
answer generation.

The adapter must preserve the core authority rule: benchmark transcripts are
source records, not inferred facts and not gold answers promoted into runtime
state. The repository worktree already contains unrelated, uncommitted
foundation/service changes, so this change must remain isolated in new paths.

## Goals / Non-Goals

**Goals:**

- evaluate Knowledge Twin FTS retrieval against LongMemEval evidence-session
  labels through the public API;
- create one isolated space and root scope per question, avoiding cross-question
  leakage;
- retain full user and assistant transcript text with its session timestamp and
  source revision;
- emit deterministic JSONL ranked-session output compatible with the official
  retrieval reporting format;
- make a bounded, repeatable oracle-data pilot possible without an LLM key.

**Non-Goals:**

- do not bundle LongMemEval data, clone its source, or add a runtime
  dependency on its repository;
- do not implement semantic extraction, vector retrieval, learned reranking,
  temporal supersession inference, or a new API route;
- do not report QA accuracy without a user-configured reader model and the
  official LLM judge;
- do not use answer labels or `has_answer` fields during ingest or ranking.

## Decisions

### Python standard library adapter

The adapter is a small Python 3 script because the official LongMemEval
evaluation tools and JSONL contract are Python-based. It uses only the
standard library and the existing public HTTP contract, avoiding a new Rust
client dependency and proving that an external Pack adapter need not receive
database credentials.

### One question per space

Each question gets deterministic UUIDv5 IDs for its space, root scope, and
session entities. This prevents retrieval from one question history entering
another history and makes re-runs idempotent for a stable dataset revision.

### Session entity plus opaque transcript facet

Each history session is represented by an entity labelled with the official
session ID and an `lme:transcript` state facet containing all turns. This
stores source text without converting it into assertions; PostgreSQL's
rebuildable FTS projection indexes the facet. The reference labels are read
only after querying, solely to calculate metrics.

### FTS-only retrieval and separate answer stage

The initial runner extracts a bounded list of lexical non-stopword terms from
the benchmark question, sends each through the FTS lane, and applies
deterministic RRF only to PostgreSQL-revalidated IDs. The existing FTS lane
uses AND semantics for a multi-word `plainto_tsquery`, so issuing the full
question once would frequently return no candidate. This remains a lexical
storage retrieval baseline, not a hand-built oracle. A reader LLM may later
consume the emitted top-k transcript context and be scored using LongMemEval's
official `evaluate_qa.py`; that execution is intentionally outside this
credential-free adapter.

### Dataset handling

The runner accepts a local JSON dataset path. Documentation downloads the
official cleaned oracle file into a user-selected ignored directory; the
adapter records no answers in canonical events and never downloads silently.

## Risks / Trade-offs

- [FTS-only retrieval is weaker than semantic retrieval] → report this as a
  deterministic baseline and keep the output compatible with future lanes.
- [The official QA metric needs a paid/configured judge] → do not synthesize
  QA scores; document the official separate command.
- [Large S/M histories can be slow] → start with the smaller oracle data and
  support a `--limit` pilot bound; record timing and incomplete runs.
- [Raw transcripts can include sensitive benchmark content] → do not commit
  downloaded datasets or generated full-context logs.

## Migration Plan

No migration, database schema change, or deployed-service modification is
required. The adapter writes normal append-only events into whichever
disposable or user-provided service it targets. Deleting the disposable
database removes benchmark data; a persistent target retains its immutable
benchmark ingest, so users must choose it deliberately.
