# Feature: LongMemEval-V2 benchmark retrieval adapter

The Knowledge Twin API serves as the memory backend for the LongMemEval-V2
benchmark harness. Trajectory text is indexed as immutable events and queried
via FTS. Gold labels never cross the ingest or query boundary.

## Scenario: Trajectory ingestion appends one event per state

**Given** a V2 trajectory `traj-1` with three states, each containing a URL,
action, AXTree text, and screenshot path

**When** the Knowledge Twin memory backend calls `insert(trajectory)`

**Then** it posts a `space_registered` event, a `scope_created` event, and for
each state an `entity_registered` plus `entity_state_facet_set` event to
`POST /v1/events/batch`

**And** each `entity_state_facet_set` event uses facet `lme:axtree` and a value
that concatenates the URL, action, thoughts, and AXTree text

**And** the profile is `longmemeval.trajectory` on every event envelope

## Scenario: Namespace isolation from V1

**Given** the V1 adapter uses profile `longmemeval.conversation` and facet
`lme:transcript`

**When** the V2 adapter ingests a trajectory

**Then** every event uses profile `longmemeval.trajectory` and facet `lme:axtree`

**And** the pack id is `benchmark.longmemeval-v2`, distinct from the V1 pack id
`benchmark.longmemeval`

## Scenario: Deterministic IDs enable idempotent reruns

**Given** a trajectory `traj-x` with two states

**When** the adapter constructs events for `traj-x` twice

**Then** both runs produce identical space, scope, entity, and event UUIDs

**And** all idempotency keys within one trajectory are unique

## Scenario: FTS retrieval maps entity IDs to state context

**Given** trajectory `traj-q` has been ingested and the FTS index contains its
state-0 entity

**When** the backend calls `query("where is the buy button")`

**Then** it posts one `POST /v1/query` request with `enabled_lanes: ["fts"]`
and `terms.fts_text == "where is the buy button"`

**And** the matched `entity_id` is mapped to a text context item containing
`trajectory=traj-q state=0` and the state's AXTree summary

## Scenario: Screenshot context is returned when the file exists

**Given** trajectory `traj-shot` state-0 references screenshot
`screenshots/traj-shot/0000.png` and that file exists under
`trajectories_root_dir`

**When** the backend retrieves state-0 as a match

**Then** it returns a text context item and an image context item with the
absolute path to the screenshot

## Scenario: Gold labels never reach the API or reader context

**Given** a trajectory with an associated benchmark question carrying gold
`answer`, `eval_function`, and `answer_session_ids`

**When** the adapter ingests the trajectory and queries the question

**Then** the serialized ingest payloads do not contain `answer`,
`eval_function`, or `answer_session_ids`

**And** the serialized query payload contains only the question text as
`fts_text`

**And** the returned memory context items do not contain any gold label

## Scenario: Top-k limit bounds retrieved context

**Given** trajectory `traj-limit` has three states and
`raw_state_search_top_k` is 1

**When** the FTS query matches two state entities

**Then** the backend returns at most one text context item

## Scenario: Multiple trajectories use one global FTS ranking

**Given** trajectories `traj-early` and `traj-late` have been inserted into one
memory instance and `raw_state_search_top_k` is 1

**When** the FTS query ranks an entity from `traj-late` first

**Then** the backend posts one query in the shared deterministic space with
both trajectory scopes as permitted roots

**And** the returned text context is the globally first `traj-late` entity

## Scenario: Empty memory returns no context

**Given** no trajectories have been ingested

**When** the backend calls `query("anything")`

**Then** it returns an empty list without issuing any API call

## Scenario: Batch boundaries are respected

**Given** a trajectory whose events total 8 submissions

**When** the adapter posts them with `batch_size = 2`

**Then** four batches of 2 submissions each are posted to
`POST /v1/events/batch`

## Scenario: Transient HTTP errors are retried

**Given** the Knowledge Twin API returns HTTP 503 on the first request

**When** the client posts with `retries >= 1`

**Then** it retries with exponential backoff and succeeds on the second attempt

**And** a non-transient HTTP 400 is not retried and raises `ApiError`

## Scenario: Memory save and load are no-ops

**Given** the Knowledge Twin memory backend has ingested trajectories

**When** the harness calls `save_memory(output_dir)`

**Then** only `memory_config.json` is written; no backend state file is created

**And** `_load_backend` is a no-op because PostgreSQL is the canonical authority
