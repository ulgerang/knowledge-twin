## ADDED Requirements

### Requirement: Trajectory ingestion is append-only and searchable

The V2 adapter SHALL index each trajectory state as an immutable event
sequence (`space_registered` → `scope_created` → per-state
`entity_registered` + `entity_state_facet_set`) using facet `lme:axtree`.
The facet value SHALL concatenate the state's URL, action, thoughts, and
AXTree/accessibility-tree text into one searchable string so the any-term FTS
lane can match across all text fields.

#### Scenario: Ingest one trajectory with three states

- **WHEN** the Knowledge Twin memory backend calls `insert` on a trajectory with three states
- **THEN** it posts exactly one `space_registered`, one `scope_created`, and three pairs of `entity_registered` + `entity_state_facet_set` events
- **AND** each facet event uses facet `lme:axtree` with a value containing the URL, action, and AXTree text

### Requirement: Namespace isolation from V1

The V2 adapter SHALL use profile `longmemeval.trajectory` and pack id
`benchmark.longmemeval-v2`. These MUST NOT collide with the V1 adapter
(profile `longmemeval.conversation`, pack id `benchmark.longmemeval`,
facet `lme:transcript`).

#### Scenario: V2 events are profile-isolated

- **WHEN** the V2 adapter ingests a trajectory in a database that also contains V1 data
- **THEN** every V2 event envelope has profile `longmemeval.trajectory`
- **AND** the pack id is `benchmark.longmemeval-v2`, distinct from the V1 pack id

### Requirement: Deterministic IDs enable idempotent reruns

All space, scope, entity, and event IDs SHALL be deterministic UUIDv5 values
derived from the trajectory ID and state index. Re-running the same dataset
MUST produce identical IDs so the append-only ledger de-duplicates on
idempotency keys.

#### Scenario: Two ingestion runs produce identical IDs

- **WHEN** the adapter constructs events for the same trajectory twice
- **THEN** both runs produce identical space, scope, entity, and event UUIDs
- **AND** all idempotency keys within one trajectory are unique

### Requirement: Retrieval is FTS-only and read-only

The adapter SHALL query Knowledge Twin via `POST /v1/query` with
`enabled_lanes: ["fts"]` and `fts_text` set to the question. It MUST NOT write
anything during query. Results SHALL be mapped from `entity_id` back to
trajectory state context items. All trajectories inserted into one benchmark
memory instance SHALL share one deterministic query space while retaining
distinct trajectory scopes, so one request computes the global FTS top-k
across the complete haystack.

#### Scenario: Query maps matched entities to context

- **GIVEN** a trajectory has been ingested and its state entity is in the FTS index
- **WHEN** the backend calls `query` with the question text
- **THEN** it posts one `/v1/query` request with `enabled_lanes: ["fts"]` and `terms.fts_text` equal to the question
- **AND** the matched `entity_id` is mapped to a text context item containing the trajectory ID, state index, and page summary

#### Scenario: Multiple trajectories receive one global ranking

- **GIVEN** two trajectories have been inserted into one memory instance
- **WHEN** the backend queries a question with `raw_state_search_top_k` set to 1
- **THEN** it posts one `/v1/query` request whose permitted roots contain both trajectory scopes
- **AND** it returns the first entity from the API's global result order even when that entity belongs to the later trajectory

### Requirement: Gold labels never cross the boundary

The adapter SHALL NOT send gold answers, `eval_function`, answer-session IDs,
`question_type`, or any benchmark label to Knowledge Twin or include them in
the memory context returned to the reader model. Only the question text is
used as the FTS query.

#### Scenario: Ingest and query exclude benchmark labels

- **GIVEN** a trajectory with an associated question carrying gold answer and eval metadata
- **WHEN** the adapter ingests the trajectory and queries the question
- **THEN** the serialized ingest payloads do not contain `answer`, `eval_function`, or `answer_session_ids`
- **AND** the query payload contains only the question text
- **AND** the returned memory context items contain no gold label

### Requirement: Harness compatibility via Memory ABC

The adapter SHALL implement the official V2 `Memory` ABC interface
(`insert`, `query`, `configure_runtime`, `save_memory`, `_save_backend`,
`_load_backend`) and register itself in the official `MEMORY_TYPES` registry
so the harness `build_memory` call resolves `memory_type == "knowledge_twin"`.

#### Scenario: Memory backend registers with the official harness

- **WHEN** `run_v2.py` imports the official `memory_modules` package and then imports `kt_memory`
- **THEN** `KnowledgeTwinMemory` appears in the official `MEMORY_TYPES` dict under key `knowledge_twin`
- **AND** the harness `build_memory` call with a `knowledge_twin` config returns a `KnowledgeTwinMemory` instance

### Requirement: PostgreSQL is the only canonical authority

The adapter SHALL treat PostgreSQL as the only canonical authority. The
`_save_backend` and `_load_backend` methods SHALL be no-ops; memory is rebuilt
from trajectories on every run. The FTS index is a rebuildable projection.

#### Scenario: Save and load do not persist backend state

- **GIVEN** the Knowledge Twin memory backend has ingested trajectories
- **WHEN** the harness calls `save_memory`
- **THEN** only `memory_config.json` is written and no backend state file is created
- **AND** `_load_backend` is a no-op because PostgreSQL is the canonical authority
