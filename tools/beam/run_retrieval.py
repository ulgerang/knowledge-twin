#!/usr/bin/env python3
"""Run the BEAM retrieval protocol against a Knowledge Twin API.

BEAM ("Beyond a Million Tokens") is a long-term-memory benchmark comprising
multi-scale conversations (100K, 500K, 1M, 10M tokens) spanning coding, math,
health, finance, and personal domains, with 2,000 probing questions across ten
memory abilities.

This adapter mirrors the LongMemEval adapter's contract: it imports each chat's
turn-group transcripts through the public Pack API, queries PostgreSQL FTS, and
emits JSONL retrieval records scored against the gold ``source_chat_ids``
message labels. It never sends gold answers or evidence labels to Knowledge
Twin.  The official BEAM evaluation is LLM-as-judge answer scoring; this tool
measures retrieval only, following the same retrieval-vs-QA split as the
LongMemEval adapter.
"""

from __future__ import annotations

import argparse
from collections import deque
from concurrent.futures import Future, ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
import json
import math
import os
import re
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path
from typing import Any, Iterator

PROFILE = "beam.conversation"
PACK_ID = "benchmark.beam"
PACK_VERSION = "0.1.0"
SOURCE_IDENTITY = "beam://multi-domain"
ID_NAMESPACE = uuid.UUID("b1a0e7f2-3c4d-5e6a-8b9c-0d1e2f3a4b5c")
CUTOFFS = (1, 3, 5, 10, 30, 50)
# Candidate Lens (lexical token-mention projection) — mirrors the LongMemEval
# adapter's contract. Tokens are ascii-word-lower normalized so BEAM reruns are
# deterministic and require no external model.
CLAIM_LENS_ID = "beam:token-mention"
CLAIM_LENS_VERSION = "beam:token-mention-v1"
TOKEN_NORMALIZER_VERSION = "beam:ascii-word-lower-v1"
MAX_TOKENS_PER_USER_TURN = 64
MAX_USER_TURNS_PER_CLAIM_BATCH = 16
# Typed-fact projection (LLM-extracted structured facts). The reserved
# compat:typed-fact lens is hardcoded in the storage VIEW, so these must stay
# aligned with twin-storage-postgres constants exactly.
TYPED_FACT_LENS_ID = "compat:typed-fact"
TYPED_FACT_LENS_VERSION = "compat:v1"
TYPED_FACT_INPUT_CONTRACT = "compat:typed-fact-input-v1"
TYPED_FACT_OUTPUT_CONTRACT = "compat:typed-fact-output-v1"
FACT_PROJECTOR_VERSION = "beam-fact-projector-v1"
FACT_EXTRACTION_VERSION = "beam-fact-extractor-v1"
FACT_NORMALIZATION_VERSION = "beam-fact-normalizer-v1"
FACT_POLICY_VERSION = "beam:fact-rules-v1"
FACT_PREDICATES = [
    "beam:uses_tool",
    "beam:deadline_on",
    "beam:sprint_ends_on",
    "beam:library_version",
    "beam:preference_rule",
    "beam:feature_completed",
]
FACT_ROLES = ["beam:subject", "beam:object"]
# Semantic memory projection — produced by tools/beam/semantic_projection.py
# through the /v1/candidate-projections/semantic sink. The projector and policy
# strings must match that script exactly so query-time lookup finds the rows.
SEMANTIC_PROJECTOR_VERSION = "beam-memory-units-v1"
SEMANTIC_MEMORY_UNIT_POLICY = "beam-turn-group-v1"
SEMANTIC_ENTITY_AGGREGATION_POLICY = "entity-max-unit-v1"
SEMANTIC_COVERAGE_POLICY = "distinct-entity-v1"
SEMANTIC_MODEL_PROVIDER = "voyage"
SEMANTIC_DEFAULT_MODEL = "voyage-4-lite"
MAX_BATCH_PAYLOAD_BYTES = 15 * 1_048_576
TRANSIENT_HTTP_STATUSES = frozenset({408, 429, 503})
VALID_SIZES = ("100K", "500K", "1M", "10M")
MONTHS = {
    "january": 1,
    "february": 2,
    "march": 3,
    "april": 4,
    "may": 5,
    "june": 6,
    "july": 7,
    "august": 8,
    "september": 9,
    "october": 10,
    "november": 11,
    "december": 12,
}


class ApiError(RuntimeError):
    """A bounded, user-safe API request failure."""


class ApiClient:
    def __init__(
        self,
        base_url: str,
        timeout_seconds: float,
        retries: int = 3,
        retry_backoff_seconds: float = 0.25,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.timeout_seconds = timeout_seconds
        self.retries = retries
        self.retry_backoff_seconds = retry_backoff_seconds

    def post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]:
        body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
        for attempt in range(self.retries + 1):
            request = urllib.request.Request(
                f"{self.base_url}{path}",
                data=body,
                headers={"content-type": "application/json"},
                method="POST",
            )
            try:
                with urllib.request.urlopen(
                    request, timeout=self.timeout_seconds
                ) as response:
                    return json.loads(response.read().decode("utf-8"))
            except urllib.error.HTTPError as error:
                detail = error.read().decode("utf-8", errors="replace")[:1_024]
                if error.code in TRANSIENT_HTTP_STATUSES and attempt < self.retries:
                    time.sleep(self.retry_backoff_seconds * (2**attempt))
                    continue
                raise ApiError(
                    f"{path} returned HTTP {error.code}: {detail}"
                ) from error
            except urllib.error.URLError as error:
                raise ApiError(
                    f"{path} could not reach {self.base_url}: {error.reason}"
                ) from error
        raise AssertionError("bounded retry loop must return or raise")


def manifest() -> dict[str, Any]:
    value = {
        "protocol_version": 1,
        "pack_id": PACK_ID,
        "pack_version": PACK_VERSION,
        "kernel_range": ">=0.1.0",
        "profiles": [PROFILE],
        "namespace_prefixes": ["beam:", "compat:"],
        "entity_types": ["beam:turn_group"],
        "event_types": [
            "beam:space_registered",
            "beam:scope_created",
            "beam:turn_group_recorded",
        ],
        "relation_types": [],
        "state_facets": ["beam:transcript"],
        "fact_predicates": FACT_PREDICATES,
        "fact_roles": FACT_ROLES,
        "fact_inference_policy": {
            "policy_version": FACT_POLICY_VERSION,
            "max_derivation_depth": 3,
            "max_derived_facts": 8,
            "rules": [],
        },
        "authority_policy": "benchmark.beam/source-v1",
        "query_policy": "benchmark.beam/fts-v1",
        "migrations": [],
    }
    value["lenses"] = [
        {
            "lens_id": CLAIM_LENS_ID,
            "lens_version": CLAIM_LENS_VERSION,
            "input_contract_version": "beam:transcript-utf8-v1",
            "output_contract_version": "beam:token-claim-v1",
            "execution_kind": "external_projection",
            "source_facets": ["beam:transcript"],
            "output_predicates": ["beam:mentions-token"],
            "max_claims_per_slice": MAX_TOKENS_PER_USER_TURN,
            "max_claims_per_batch": 1024,
        },
        {
            "lens_id": TYPED_FACT_LENS_ID,
            "lens_version": TYPED_FACT_LENS_VERSION,
            "input_contract_version": TYPED_FACT_INPUT_CONTRACT,
            "output_contract_version": TYPED_FACT_OUTPUT_CONTRACT,
            "execution_kind": "deterministic",
            "source_facets": ["beam:transcript"],
            "output_predicates": FACT_PREDICATES,
            "max_claims_per_slice": 8,
            "max_claims_per_batch": 16,
        },
    ]
    return value


def stable_uuid(kind: str, chat_key: str, suffix: str = "") -> str:
    """Create a deterministic UUID so reruns are idempotent."""
    return str(uuid.uuid5(ID_NAMESPACE, f"{kind}/{chat_key}/{suffix}"))


def chat_key(size: str, chat_id: str) -> str:
    return f"{size}/{chat_id}"


def normalized_tokens(text: str) -> list[str]:
    """Fixed source-only lexical normalizer used by the candidate Lens."""
    return re.findall(r"[a-z0-9]+", text.lower())


# Stopwords excluded at query time only. Projection still indexes every token,
# so a rare term is never lost; these words just match too many turn-groups to
# be discriminative in BEAM's per-turn-group granularity.
_QUERY_STOPWORDS = frozenset(
    """
    a an the of in on at to for and or but is are was were be been being
    do does did doing have has had having i me my mine we us our ours you your
    yours he him his she her hers it its they them their theirs this that these
    those what which who whom whose when where why how can could should would
    will shall may might must about into over under again further then once
    here there all any both each few more most other some such no nor not only
    own same so than too very s t can across course throughout our conversations
    mention mentioned bring brought list order give comprehensive summary
    challenges including first then moved aspects only items far through key
    features way use used using like want need get got make made
    project projects app api app development time user many different between
    with before after new back work working one two three four five six seven
    eight nine ten m re ve ll d
    """.split()
)


def query_tokens(text: str) -> list[str]:
    """Distinct content tokens for working-memory lookup, minus query stopwords."""
    seen: dict[str, None] = {}
    for token in normalized_tokens(text):
        if token in _QUERY_STOPWORDS:
            continue
        if token not in seen:
            seen[token] = None
    return list(seen.keys())


def parse_time_anchor(value: str) -> datetime:
    """Parse a BEAM ``Month-DD-YYYY`` time anchor to a timezone-aware datetime."""
    match = re.fullmatch(r"\s*([A-Za-z]+)-(\d{1,2})-(\d{4})\s*", value)
    if not match:
        raise ValueError(f"unsupported BEAM time_anchor {value!r}")
    month_name, day_str, year_str = match.groups()
    month = MONTHS.get(month_name.lower())
    if month is None:
        raise ValueError(f"unknown month name {month_name!r} in {value!r}")
    day = int(day_str)
    year = int(year_str)
    if not (1 <= day <= 31):
        raise ValueError(f"day out of range in {value!r}")
    return datetime(year, month, day, tzinfo=timezone.utc)


def as_rfc3339(dt: datetime) -> str:
    return dt.isoformat().replace("+00:00", "Z")


def event_submission(
    *,
    event_id: str,
    idempotency_key: str,
    producer_id: str,
    space: str,
    scope: str | None,
    entity: str | None,
    occurred_at: str,
    source_revision: str,
    event: dict[str, Any],
) -> dict[str, Any]:
    return {
        "manifest": manifest(),
        "submission": {
            "protocol_version": 1,
            "pack_ref": {"pack_id": PACK_ID, "pack_version": PACK_VERSION},
            "envelope": {
                "event_id": event_id,
                "producer_id": producer_id,
                "idempotency_key": idempotency_key,
                "space": space,
                "scope": scope,
                "entity": entity,
                "profile": PROFILE,
                "occurred_at": occurred_at,
                "source": SOURCE_IDENTITY,
                "source_revision": source_revision,
                "provenance": {
                    "actor": "beam-benchmark-adapter",
                    "method": "deterministic-import",
                    "confidence": 1.0,
                },
                "event": event,
            },
        },
    }


def post_event_batches(
    client: ApiClient,
    events: list[dict[str, Any]],
    batch_size: int,
    max_payload_bytes: int = MAX_BATCH_PAYLOAD_BYTES,
) -> list[dict[str, Any]]:
    """Post ordered submissions in count- and byte-bounded atomic batches."""
    pending: list[dict[str, Any]] = []
    empty_payload_bytes = len(
        json.dumps(
            {"manifest": manifest(), "submissions": []}, separators=(",", ":")
        ).encode("utf-8")
    )
    pending_bytes = empty_payload_bytes

    def payload(submissions: list[dict[str, Any]]) -> dict[str, Any]:
        return {"manifest": manifest(), "submissions": submissions}

    receipts: list[dict[str, Any]] = []

    def flush() -> None:
        nonlocal pending_bytes
        if pending:
            receipts.extend(
                client.post("/v1/events/batch", payload(list(pending))).get(
                    "receipts", []
                )
            )
            pending.clear()
            pending_bytes = empty_payload_bytes

    for request in events:
        submission = request["submission"]
        submission_bytes = len(
            json.dumps(submission, separators=(",", ":")).encode("utf-8")
        )
        separator_bytes = 1 if pending else 0
        if pending and (
            len(pending) == batch_size
            or pending_bytes + separator_bytes + submission_bytes > max_payload_bytes
        ):
            flush()
            separator_bytes = 0
        if empty_payload_bytes + submission_bytes > max_payload_bytes:
            raise ValueError("one BEAM event exceeds the safe batch request size")
        pending.append(submission)
        pending_bytes += separator_bytes + submission_bytes
    flush()
    return receipts


UserTurnSlice = tuple[int, int, str]
"""A (byte_start, byte_end, text) span over a transcript's user content."""


def transcript_and_user_turn_slices(
    messages: list[dict[str, Any]],
) -> tuple[str, list[UserTurnSlice]]:
    """Build a ``[role]\\ncontent`` transcript plus UTF-8 byte spans for user content.

    Mirrors the LongMemEval adapter's slice contract: each slice marks one user
    message inside the turn-group transcript so the candidate Lens can attribute
    token claims to exact source evidence.
    """
    chunks: list[str] = []
    slices: list[UserTurnSlice] = []
    offset = 0
    for msg in messages:
        role = msg.get("role")
        content = msg.get("content")
        if role not in {"user", "assistant"} or not isinstance(content, str):
            raise ValueError("every BEAM message needs string role and content")
        if chunks:
            offset += len("\n\n".encode("utf-8"))
        header = f"[{role}]\n"
        chunks.append(f"{header}{content}")
        if role == "user":
            start = offset + len(header.encode("utf-8"))
            slices.append((start, start + len(content.encode("utf-8")), content))
        offset += len(header.encode("utf-8")) + len(content.encode("utf-8"))
    value = "\n\n".join(chunks)
    if not value.strip():
        raise ValueError("BEAM turn-group transcript must not be blank")
    return value, slices


class IngestedChat:
    """Per-chat entity mapping and transcript snapshots for retrieval."""

    def __init__(
        self,
        entity_to_group_id: dict[str, str],
        group_to_transcript: dict[str, str],
        group_to_timestamp: dict[str, str],
        transcript_sources: dict[str, tuple[int, list[UserTurnSlice]]] | None = None,
        boundary: int = 0,
    ) -> None:
        self.entity_to_group_id = entity_to_group_id
        self.group_to_transcript = group_to_transcript
        self.group_to_timestamp = group_to_timestamp
        # entity -> (source ledger sequence, user-turn UTF-8 byte slices).
        # Populated by ingest_chat; empty under --skip-ingest.
        self.transcript_sources: dict[str, tuple[int, list[UserTurnSlice]]] = (
            transcript_sources or {}
        )
        self.boundary = boundary


def build_turn_groups(
    batches: list[dict[str, Any]],
) -> list[tuple[int, list[dict[str, Any]], str]]:
    """Flatten a chat into ordered ``(group_index, messages, batch_time_anchor)`` rows.

    Each entry in ``batch.turns`` is a turn-group: a list of alternating
    user/assistant messages. The batch's representative ``time_anchor`` is the
    anchor found on the first message that carries one (typically the batch's
    opening ``main_question``).
    """
    groups: list[tuple[int, list[dict[str, Any]], str]] = []
    group_index = 0
    for batch in batches:
        batch_anchor: str | None = None
        for turn_group in batch.get("turns", []):
            if not isinstance(turn_group, list):
                continue
            for msg in turn_group:
                anchor = msg.get("time_anchor")
                if isinstance(anchor, str) and anchor.strip():
                    batch_anchor = anchor
                    break
            if batch_anchor:
                break
        if not batch_anchor:
            # Fall back to the first message's anchor in the entire batch.
            batch_anchor = _first_anchor_in_batch(batch)
        if not batch_anchor:
            batch_anchor = "January-01-2024"
        for turn_group in batch.get("turns", []):
            if isinstance(turn_group, list) and turn_group:
                groups.append((group_index, turn_group, batch_anchor))
                group_index += 1
    return groups


def _first_anchor_in_batch(batch: dict[str, Any]) -> str | None:
    for turn_group in batch.get("turns", []):
        if not isinstance(turn_group, list):
            continue
        for msg in turn_group:
            anchor = msg.get("time_anchor")
            if isinstance(anchor, str) and anchor.strip():
                return anchor
    return None


def transcript_for_group(messages: list[dict[str, Any]]) -> str:
    """Build a ``[role]\\ncontent`` transcript for a turn-group."""
    return transcript_and_user_turn_slices(messages)[0]


def ingest_chat(
    client: ApiClient,
    size: str,
    chat_id: str,
    batches: list[dict[str, Any]],
    batch_size: int = 32,
) -> IngestedChat:
    """Append a chat's turn-group transcripts, returning entity-to-group mapping."""
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    scope = stable_uuid("scope", key)
    # Use the earliest batch anchor as the canonical "chat start" time.
    groups = build_turn_groups(batches)
    if not groups:
        raise ValueError(f"chat {key} has no turn-groups")
    base_time = parse_time_anchor(groups[0][2])
    producer_id = f"beam-benchmark-adapter/{key}"
    revision_base = f"beam/{key}"

    events = [
        event_submission(
            event_id=stable_uuid("event", key, "space"),
            idempotency_key=f"beam/{key}/space",
            producer_id=producer_id,
            space=space,
            scope=None,
            entity=None,
            occurred_at=as_rfc3339(base_time),
            source_revision=f"{revision_base}/space",
            event={"type": "space_registered", "payload_version": 1},
        ),
        event_submission(
            event_id=stable_uuid("event", key, "scope"),
            idempotency_key=f"beam/{key}/scope",
            producer_id=producer_id,
            space=space,
            scope=scope,
            entity=None,
            occurred_at=as_rfc3339(base_time),
            source_revision=f"{revision_base}/scope",
            event={
                "type": "scope_created",
                "payload_version": 1,
                "parent": None,
                "label": f"BEAM chat {key}",
            },
        ),
    ]

    entity_to_group_id: dict[str, str] = {}
    group_to_transcript: dict[str, str] = {}
    group_to_timestamp: dict[str, str] = {}
    slices_by_entity: dict[str, list[UserTurnSlice]] = {}
    # Track the batch anchor change so later batches keep chronological order.
    seen_batches: dict[str, datetime] = {}
    for group_index, messages, batch_anchor in groups:
        batch_time = seen_batches.get(batch_anchor)
        if batch_time is None:
            batch_time = parse_time_anchor(batch_anchor)
            # If a later batch uses an earlier calendar date, shift forward by
            # one day per distinct anchor so append order stays monotonic.
            if seen_batches and batch_time <= max(seen_batches.values()):
                batch_time = max(seen_batches.values()) + timedelta(days=1)
            seen_batches[batch_anchor] = batch_time
        occurred_at_dt = batch_time + timedelta(minutes=group_index)
        group_id_str = str(group_index)
        entity = stable_uuid("group", key, group_id_str)
        transcript, slices_by_entity[entity] = transcript_and_user_turn_slices(messages)
        group_label = f"turn-group-{group_index}"
        entity_to_group_id[entity] = group_id_str
        group_to_transcript[group_id_str] = transcript
        group_to_timestamp[group_id_str] = as_rfc3339(occurred_at_dt)
        events.append(
            event_submission(
                event_id=stable_uuid("event", key, f"group/{group_id_str}"),
                idempotency_key=f"beam/{key}/group/{group_id_str}",
                producer_id=producer_id,
                space=space,
                scope=scope,
                entity=entity,
                occurred_at=group_to_timestamp[group_id_str],
                source_revision=f"{revision_base}/group/{group_id_str}",
                event={
                    "type": "entity_registered",
                    "payload_version": 1,
                    "scope": scope,
                    "label": group_label,
                },
            )
        )
        events.append(
            event_submission(
                event_id=stable_uuid("event", key, f"transcript/{group_id_str}"),
                idempotency_key=f"beam/{key}/transcript/{group_id_str}",
                producer_id=producer_id,
                space=space,
                scope=scope,
                entity=entity,
                occurred_at=group_to_timestamp[group_id_str],
                source_revision=f"{revision_base}/transcript/{group_id_str}",
                event={
                    "type": "entity_state_facet_set",
                    "payload_version": 1,
                    "entity": entity,
                    "facet": "beam:transcript",
                    "value": transcript,
                },
            )
        )
    receipts = post_event_batches(client, events, batch_size)
    sequence_by_event = {
        receipt.get("event_id"): receipt.get("ledger_sequence") for receipt in receipts
    }
    transcript_sources: dict[str, tuple[int, list[UserTurnSlice]]] = {}
    for group_index, _messages, _batch_anchor in groups:
        group_id_str = str(group_index)
        entity = stable_uuid("group", key, group_id_str)
        sequence = sequence_by_event.get(
            stable_uuid("event", key, f"transcript/{group_id_str}")
        )
        if isinstance(sequence, int):
            transcript_sources[entity] = (sequence, slices_by_entity[entity])
    boundary = max(
        (
            r["ledger_sequence"]
            for r in receipts
            if isinstance(r.get("ledger_sequence"), int)
        ),
        default=0,
    )
    return IngestedChat(
        entity_to_group_id,
        group_to_transcript,
        group_to_timestamp,
        transcript_sources,
        boundary,
    )


def message_ids_to_entities(
    size: str,
    chat_id: str,
    batches: list[dict[str, Any]],
) -> tuple[
    dict[int, str],
    dict[str, str],
    dict[str, str],
]:
    """Build ``message_id -> entity`` map plus group transcript/timestamp lookups.

    A turn-group's entity owns every message id that appears inside it, so a
    single gold message id resolves to the entity of the turn-group that
    contains it.
    """
    key = chat_key(size, chat_id)
    groups = build_turn_groups(batches)
    seen_batches: dict[str, datetime] = {}
    msg_to_entity: dict[int, str] = {}
    group_to_transcript: dict[str, str] = {}
    group_to_timestamp: dict[str, str] = {}
    for group_index, messages, batch_anchor in groups:
        batch_time = seen_batches.get(batch_anchor)
        if batch_time is None:
            batch_time = parse_time_anchor(batch_anchor)
            if seen_batches and batch_time <= max(seen_batches.values()):
                batch_time = max(seen_batches.values()) + timedelta(days=1)
            seen_batches[batch_anchor] = batch_time
        occurred_at_dt = batch_time + timedelta(minutes=group_index)
        group_id_str = str(group_index)
        entity = stable_uuid("group", key, group_id_str)
        group_to_transcript[group_id_str] = transcript_for_group(messages)
        group_to_timestamp[group_id_str] = as_rfc3339(occurred_at_dt)
        for msg in messages:
            msg_id = msg.get("id")
            if isinstance(msg_id, int):
                msg_to_entity[msg_id] = entity
    return msg_to_entity, group_to_transcript, group_to_timestamp


def flatten_source_chat_ids(value: Any) -> list[int]:
    """Normalize the three ``source_chat_ids`` shapes to a flat int list.

    BEAM uses ``list[int]`` (7 question types) and ``dict[str, list[int]]``
    (contradiction_resolution, knowledge_update, temporal_reasoning). Abstention
    omits the key entirely.
    """
    if value is None:
        return []
    if isinstance(value, list):
        return [
            int(v)
            for v in value
            if isinstance(v, (int, str)) and str(v).lstrip("-").isdigit()
        ]
    if isinstance(value, dict):
        flat: list[int] = []
        for inner in value.values():
            if isinstance(inner, list):
                flat.extend(
                    int(v)
                    for v in inner
                    if isinstance(v, (int, str)) and str(v).lstrip("-").isdigit()
                )
        return flat
    return []


def gold_entities(
    source_ids: list[int],
    msg_to_entity: dict[int, str],
) -> set[str]:
    """Resolve gold message ids to the set of turn-group entities that hold them."""
    entities: set[str] = set()
    for mid in source_ids:
        entity = msg_to_entity.get(mid)
        if entity is not None:
            entities.add(entity)
    return entities


def claim_run(
    client: ApiClient, size: str, chat_id: str, boundary: int
) -> dict[str, Any]:
    """Open a candidate Lens run at the ingested boundary watermark."""
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    return client.post(
        "/v1/candidate-projections/lens-runs",
        {
            "manifest": manifest(),
            "request": {
                "space": space,
                "profile": PROFILE,
                "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION},
                "generator_version": TOKEN_NORMALIZER_VERSION,
                "canonical_boundary_seq": boundary,
            },
        },
    )


def project_claims(
    client: ApiClient,
    size: str,
    chat_id: str,
    entity: str,
    source_seq: int,
    slices: list[UserTurnSlice],
) -> None:
    """Project token-mention claims for one turn-group entity in bounded batches.

    At most ``MAX_USER_TURNS_PER_CLAIM_BATCH`` slices × ``MAX_TOKENS_PER_USER_TURN``
    claims each: bounded at the declared batch limit without adding an HTTP round
    trip for every user turn. Mirrors the LongMemEval adapter's evidence contract.
    """
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    for chunk_start in range(0, len(slices), MAX_USER_TURNS_PER_CLAIM_BATCH):
        chunk = slices[chunk_start : chunk_start + MAX_USER_TURNS_PER_CLAIM_BATCH]
        evidence_slices = []
        referents: list[dict[str, Any]] = []
        claims: list[dict[str, Any]] = []
        for slice_index, (start, end, text) in enumerate(chunk):
            evidence_slices.append(
                {
                    "source_set_seq": source_seq,
                    "source_facet": "beam:transcript",
                    "segmentation_version": "beam:user-turn-utf8-v1",
                    "segment_metadata": {"turn": chunk_start + slice_index},
                    "byte_start": start,
                    "byte_end": end,
                }
            )
            for token in list(dict.fromkeys(normalized_tokens(text)))[
                :MAX_TOKENS_PER_USER_TURN
            ]:
                referent_index = len(referents)
                referents.append(
                    {"slice_index": slice_index, "normalized_mention": token}
                )
                claims.append(
                    {
                        "subject": {
                            "kind": "referent",
                            "referent_index": referent_index,
                        },
                        "predicate": "beam:mentions-token",
                        "object": {"kind": "literal", "value": token},
                        "state": "affirmed",
                        "confidence": 1.0,
                        "derivation_kind": "extracted",
                        "derivation_depth": 0,
                        "derivation_metadata": {
                            "tokenizer": "ascii-word-lower",
                            "version": TOKEN_NORMALIZER_VERSION,
                        },
                        "evidence_slice_indices": [slice_index],
                    }
                )
        client.post(
            "/v1/candidate-projections/claims",
            {
                "manifest": manifest(),
                "request": {
                    "space": space,
                    "profile": PROFILE,
                    "entity": entity,
                    "lens": {
                        "lens_id": CLAIM_LENS_ID,
                        "lens_version": CLAIM_LENS_VERSION,
                    },
                    "execution_kind": "external_projection",
                    "generator_version": TOKEN_NORMALIZER_VERSION,
                    "projected_ledger_seq": source_seq,
                    "evidence_slices": evidence_slices,
                    "referents": referents,
                    "claims": claims,
                },
            },
        )


def claim_coverage(
    client: ApiClient,
    size: str,
    chat_id: str,
    boundary: int,
    source_seqs: list[int],
) -> None:
    """Record source coverage so zero-output transcripts are explicit."""
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    client.post(
        "/v1/candidate-projections/lens-runs/coverage",
        {
            "manifest": manifest(),
            "request": {
                "space": space,
                "profile": PROFILE,
                "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION},
                "generator_version": TOKEN_NORMALIZER_VERSION,
                "canonical_boundary_seq": boundary,
                "source_set_seqs": source_seqs,
            },
        },
    )


def claim_finalize(
    client: ApiClient,
    size: str,
    chat_id: str,
    boundary: int,
) -> None:
    """Finalize the candidate Lens run so its output becomes queryable."""
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    client.post(
        "/v1/candidate-projections/lens-runs/finalize",
        {
            "manifest": manifest(),
            "request": {
                "space": space,
                "profile": PROFILE,
                "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION},
                "generator_version": TOKEN_NORMALIZER_VERSION,
                "canonical_boundary_seq": boundary,
            },
        },
    )


def claims_ranked_entities(
    client: ApiClient,
    size: str,
    chat_id: str,
    question: str,
    top_k: int,
) -> list[str]:
    """Rank entities by distinct source-derived token matches; labels never enter."""
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    scope = stable_uuid("scope", key)
    scores: dict[str, tuple[set[str], int]] = {}
    tokens = query_tokens(question)
    for token in tokens:
        request = {
            "task_key": f"beam-token-{token}",
            "filters": {
                "target_space": space,
                "target_profiles": [PROFILE],
                "permitted_scope_roots": [scope],
                "recursive_scopes": True,
                "type_constraints": [],
                "canonical_assertions_only": False,
            },
            "consistency": {"mode": "fast"},
            "lenses": [
                {
                    "pack_id": PACK_ID,
                    "pack_version": PACK_VERSION,
                    "lens_id": CLAIM_LENS_ID,
                    "lens_version": CLAIM_LENS_VERSION,
                }
            ],
            "selector": {
                "predicates": ["beam:mentions-token"],
                "endpoint": {"kind": "literal", "value": token},
                "max_claims": 100,
            },
            "budget": {
                "max_elapsed_ms": 30_000,
                "max_results": 100,
                "max_graph_depth": 3,
                "max_graph_nodes": 100,
                "max_graph_edges": 200,
                "max_type_expansions": 10,
                "max_reconciliations": 5,
                "max_explanation_bytes": 4_096,
            },
        }
        response = client.post("/v1/working-memory", request)
        if response.get("completeness") != "complete" or any(
            x.get("is_stale") for x in response.get("lens_completeness", [])
        ):
            raise ApiError("candidate Lens output is incomplete or stale")
        # Truncation is expected for BEAM's per-turn-group granularity: a common
        # content word can match more turn-groups than the claim budget. The
        # returned partial evidence is still a usable ranking signal, so we
        # accumulate it rather than aborting the whole question.
        for claim in response.get("claims", []):
            entity = claim.get("entity_id")
            if isinstance(entity, str):
                tokens, evidence = scores.get(entity, (set(), 0))
                tokens.add(token)
                scores[entity] = (tokens, evidence + len(claim.get("evidence", [])))
    return [
        entity
        for entity, _ in sorted(
            scores.items(),
            key=lambda item: (-len(item[1][0]), -item[1][1], item[0]),
        )[:top_k]
    ]


class SemanticEmbedder:
    """Voyage AI embedding client used only in semantic retrieval mode.

    Embeddings are L2-normalized to satisfy the storage layer's validation.
    The VOYAGE_API_KEY environment variable must be set.
    """

    VOYAGE_EMBEDDINGS_URL = "https://api.voyageai.com/v1/embeddings"

    def __init__(
        self,
        model_name: str = SEMANTIC_DEFAULT_MODEL,
        output_dimension: int | None = None,
        timeout_seconds: float = 60.0,
    ) -> None:
        self.api_key = os.environ.get("VOYAGE_API_KEY", "")
        if not self.api_key:
            raise RuntimeError(
                "VOYAGE_API_KEY is required for --retrieval-mode semantic"
            )
        self.model_name = model_name
        self.output_dimension = output_dimension
        self.timeout_seconds = timeout_seconds
        self.revision = model_name

    def embed_query(self, text: str) -> list[float]:
        payload: dict[str, Any] = {
            "input": [text],
            "model": self.model_name,
            "input_type": "query",
        }
        if self.output_dimension is not None:
            payload["output_dimension"] = self.output_dimension
        body = json.dumps(payload).encode("utf-8")
        request = urllib.request.Request(
            self.VOYAGE_EMBEDDINGS_URL,
            data=body,
            headers={
                "content-type": "application/json",
                "authorization": f"Bearer {self.api_key}",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(
                request, timeout=self.timeout_seconds
            ) as response:
                data = json.loads(response.read().decode("utf-8"))
        except urllib.error.HTTPError as error:
            detail = error.read().decode("utf-8", errors="replace")[:512]
            raise RuntimeError(
                f"Voyage embeddings HTTP {error.code}: {detail}"
            ) from error
        except urllib.error.URLError as error:
            raise RuntimeError(
                f"Voyage embeddings unreachable: {error.reason}"
            ) from error
        values = [float(x) for x in data["data"][0]["embedding"]]
        norm = sum(v * v for v in values) ** 0.5
        if norm == 0.0:
            raise ValueError("zero-norm query embedding cannot be normalized")
        return [v / norm for v in values]


def semantic_request(
    size: str,
    chat_id: str,
    fts_text: str,
    max_results: int,
    query_vector: list[float],
    model_name: str,
    model_revision: str,
) -> dict[str, Any]:
    """Build a hybrid fts+semantic /v1/query request.

    The semantic lane ranks entities by inner product with the projected
    embeddings; keeping fts enabled lets RRF fuse lexical and semantic signals
    the same way the production fusion policy intends.
    """
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    scope = stable_uuid("scope", key)
    base = fts_request(size, chat_id, fts_text, max_results)
    base["enabled_lanes"] = ["fts", "semantic"]
    base["terms"]["semantic"] = {
        "model_provider": SEMANTIC_MODEL_PROVIDER,
        "model_name": model_name,
        "model_revision": model_revision,
        "projector_version": SEMANTIC_PROJECTOR_VERSION,
        "memory_unit_policy": SEMANTIC_MEMORY_UNIT_POLICY,
        "entity_aggregation_policy": SEMANTIC_ENTITY_AGGREGATION_POLICY,
        "coverage_policy": SEMANTIC_COVERAGE_POLICY,
        "query_vector": query_vector,
    }
    return base


# Keyword→predicate hints for fact-lane queries. Each tuple is (keyword
# substring, predicate). The first match wins; if none match, the question is
# queried with a broad "beam:uses_tool" predicate as a fallback.
_FACT_PREDICATE_HINTS: list[tuple[str, str]] = [
    ("sprint", "beam:sprint_ends_on"),
    ("deadline", "beam:deadline_on"),
    ("ends on", "beam:sprint_ends_on"),
    ("version", "beam:library_version"),
    ("library", "beam:library_version"),
    ("libraries", "beam:library_version"),
    ("preference", "beam:preference_rule"),
    ("instruction", "beam:preference_rule"),
    ("always", "beam:preference_rule"),
    ("format", "beam:preference_rule"),
    ("deploy", "beam:feature_completed"),
    ("implemented", "beam:feature_completed"),
    ("completed", "beam:feature_completed"),
    ("used", "beam:uses_tool"),
    ("use", "beam:uses_tool"),
    ("using", "beam:uses_tool"),
]


def infer_fact_predicate(question: str) -> str:
    """Pick the most likely fact predicate from question keywords."""
    lowered = question.lower()
    for keyword, predicate in _FACT_PREDICATE_HINTS:
        if keyword in lowered:
            return predicate
    return "beam:uses_tool"


def fact_request(
    size: str, chat_id: str, question: str, max_results: int
) -> dict[str, Any]:
    """Build a hybrid fts+fact /v1/query request.

    The fact lane matches entities whose typed-fact projection carries the
    inferred predicate. FTS stays enabled so RRF can fuse the two signals.
    """
    predicate = infer_fact_predicate(question)
    base = fts_request(size, chat_id, question, max_results)
    base["enabled_lanes"] = ["fts", "fact"]
    base["terms"]["fact"] = {
        "predicate": predicate,
        "subject": None,
        "object": None,
        "role": None,
        "state": "affirmed",
        "event_time_start": None,
        "event_time_end": None,
        "max_derivation_depth": 3,
        "projector_version": FACT_PROJECTOR_VERSION,
        "extraction_version": FACT_EXTRACTION_VERSION,
        "normalization_version": FACT_NORMALIZATION_VERSION,
        "rule_set_version": FACT_POLICY_VERSION,
    }
    return base


def fts_request(
    size: str, chat_id: str, fts_text: str, max_results: int
) -> dict[str, Any]:
    key = chat_key(size, chat_id)
    space = stable_uuid("space", key)
    scope = stable_uuid("scope", key)
    return {
        "filters": {
            "target_space": space,
            "target_profiles": [PROFILE],
            "permitted_scope_roots": [scope],
            "recursive_scopes": True,
            "type_constraints": [],
            "canonical_assertions_only": False,
        },
        "terms": {
            "entity_ids": [],
            "facet_constraints": [],
            "fts_text": fts_text,
            "graph_starts": [],
        },
        "enabled_lanes": ["fts"],
        "consistency": {"mode": "fast"},
        "explanation": "minimal",
        "budget": {
            "max_elapsed_ms": 5_000,
            "max_results": max_results,
            "max_graph_depth": 3,
            "max_graph_nodes": 100,
            "max_graph_edges": 200,
            "max_type_expansions": 10,
            "max_reconciliations": 5,
            "max_explanation_bytes": 4_096,
        },
    }


def dcg(relevances: list[int], cutoff: int) -> float:
    values = relevances[:cutoff]
    if not values:
        return 0.0
    score = float(values[0])
    for position, relevance in enumerate(values[1:], start=2):
        score += relevance / math.log2(position)
    return score


def retrieval_metrics(ranked_entity_ids: list[str], gold: set[str]) -> dict[str, float]:
    """Compute recall_any/recall_all/nDCG at all published cutoffs."""
    relevances = [1 if eid in gold else 0 for eid in ranked_entity_ids]
    ideal = sorted(relevances, reverse=True)
    metrics: dict[str, float] = {}
    for cutoff in CUTOFFS:
        top = set(ranked_entity_ids[:cutoff])
        metrics[f"recall_any@{cutoff}"] = float(bool(gold & top))
        metrics[f"recall_all@{cutoff}"] = float(gold.issubset(top)) if gold else 0.0
        ideal_dcg = dcg(ideal, cutoff)
        metrics[f"ndcg_any@{cutoff}"] = (
            dcg(relevances, cutoff) / ideal_dcg if ideal_dcg else 0.0
        )
    return metrics


def answer_field_for_type(question_type: str) -> str | None:
    """Return the gold answer field name for a BEAM question type, if any."""
    mapping = {
        "abstention": "ideal_response",
        "contradiction_resolution": "ideal_answer",
        "event_ordering": "answer",
        "information_extraction": "answer",
        "knowledge_update": "answer",
        "multi_session_reasoning": "answer",
        "summarization": "ideal_summary",
        "temporal_reasoning": "answer",
    }
    return mapping.get(question_type)


def process_question(
    client: ApiClient,
    size: str,
    chat_id: str,
    question_type: str,
    q_index: int,
    question: dict[str, Any],
    msg_to_entity: dict[int, str],
    group_to_transcript: dict[str, str],
    group_to_timestamp: dict[str, str],
    top_k: int,
    ingest_elapsed_ms: float,
    ingest_skipped: bool,
    retrieval_mode: str = "fts",
    semantic_embedder: SemanticEmbedder | None = None,
) -> dict[str, Any]:
    """Query one probing question and return a JSONL retrieval record."""
    key = chat_key(size, chat_id)
    question_text = question.get("question", "")
    question_id = f"beam-{size}-{chat_id}-{question_type}-{q_index}"
    source_raw = question.get("source_chat_ids")
    gold_msg_ids = flatten_source_chat_ids(source_raw)
    gold_entity_set = gold_entities(gold_msg_ids, msg_to_entity)

    query_started = time.perf_counter()
    if retrieval_mode == "claims":
        ranked_entity_ids = claims_ranked_entities(
            client, size, chat_id, question_text, top_k
        )
        query_requests = len(query_tokens(question_text))
    elif retrieval_mode == "semantic":
        if semantic_embedder is None:
            raise ValueError("semantic retrieval mode requires an embedder")
        query_vector = semantic_embedder.embed_query(question_text)
        response = client.post(
            "/v1/query",
            semantic_request(
                size,
                chat_id,
                question_text,
                top_k,
                query_vector,
                semantic_embedder.model_name,
                semantic_embedder.revision,
            ),
        )
        ranked_entity_ids = [
            result.get("entity_id") for result in response.get("results", [])
        ]
        query_requests = 1
    elif retrieval_mode == "fact":
        response = client.post(
            "/v1/query", fact_request(size, chat_id, question_text, top_k)
        )
        ranked_entity_ids = [
            result.get("entity_id") for result in response.get("results", [])
        ]
        query_requests = 1
    else:
        response = client.post(
            "/v1/query", fts_request(size, chat_id, question_text, top_k)
        )
        ranked_entity_ids = [
            result.get("entity_id") for result in response.get("results", [])
        ]
        query_requests = 1
    query_elapsed_ms = (time.perf_counter() - query_started) * 1_000.0

    entity_to_group_id = {
        stable_uuid("group", key, str(gi)): str(gi)
        for gi in range(len(group_to_transcript))
    }
    ranked_items: list[dict[str, Any]] = []
    seen: set[str] = set()
    for eid in ranked_entity_ids:
        group_id = entity_to_group_id.get(eid)
        if group_id is None or group_id in seen:
            continue
        seen.add(group_id)
        ranked_items.append(
            {
                "corpus_id": group_id,
                "text": group_to_transcript.get(group_id, ""),
                "timestamp": group_to_timestamp.get(group_id, ""),
            }
        )
        if len(ranked_items) == top_k:
            break

    is_abstention = question_type == "abstention"
    metrics = (
        retrieval_metrics(ranked_entity_ids, gold_entity_set) if gold_entity_set else {}
    )
    answer_field = answer_field_for_type(question_type)
    answer_value = question.get(answer_field) if answer_field else None

    record: dict[str, Any] = {
        "question_id": question_id,
        "question_type": question_type,
        "question": question_text,
        "answer": answer_value,
        "source_chat_ids": source_raw,
        "gold_message_ids": gold_msg_ids,
        "benchmark_diagnostics": {
            "ingest_elapsed_ms": round(ingest_elapsed_ms, 3),
            "query_elapsed_ms": round(query_elapsed_ms, 3),
            "query_requests": query_requests,
            "retrieval_mode": retrieval_mode,
            "ingest_skipped": ingest_skipped,
            "chat_size": size,
            "chat_id": chat_id,
        },
        "retrieval_results": {
            "query": question_text,
            "ranked_items": ranked_items,
            "metrics": {
                "session": metrics,
                "turn": {},
            },
        },
    }
    if is_abstention:
        record["abstention"] = True
    return record


def load_chat(path: Path) -> list[dict[str, Any]]:
    with path.open("r", encoding="utf-8") as stream:
        data = json.load(stream)
    if not isinstance(data, list):
        raise ValueError(f"chat file {path} must be a JSON array of batches")
    return data


def load_probing_questions(path: Path) -> dict[str, list[dict[str, Any]]]:
    with path.open("r", encoding="utf-8") as stream:
        data = json.load(stream)
    if not isinstance(data, dict):
        raise ValueError(f"probing questions file {path} must be a JSON object")
    return data


def iter_chat_dirs(beam_root: Path, size: str) -> Iterator[tuple[str, Path]]:
    """Yield ``(chat_id, chat_dir)`` for the given size, sorted numerically."""
    size_dir = beam_root / "chats" / size
    if not size_dir.is_dir():
        raise ValueError(f"chat size directory not found: {size_dir}")
    entries = [
        (name, size_dir / name)
        for name in size_dir.iterdir()
        if name.is_dir() and name.name.isdigit()
    ]
    for name, path in sorted(entries, key=lambda item: int(item[0].name)):
        yield name.name, path


def load_completed_output(path: Path) -> tuple[set[str], list[dict[str, float]]]:
    """Read completed question IDs and metrics from an existing JSONL file."""
    completed: set[str] = set()
    aggregate: list[dict[str, float]] = []
    if not path.exists():
        return completed, aggregate
    with path.open("r", encoding="utf-8") as existing:
        for line_number, line in enumerate(existing, start=1):
            if not line.strip():
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError as error:
                raise ValueError(
                    f"invalid resume JSONL at line {line_number}: {error}"
                ) from error
            if not isinstance(record, dict):
                raise ValueError(f"resume JSONL line {line_number} must be an object")
            question_id = record.get("question_id", "")
            if question_id in completed:
                raise ValueError(f"resume JSONL repeats question_id {question_id!r}")
            completed.add(question_id)
            if record.get("abstention"):
                continue
            metrics = (
                record.get("retrieval_results", {})
                .get("metrics", {})
                .get("session", {})
            )
            if isinstance(metrics, dict) and metrics:
                aggregate.append(metrics)
    return completed, aggregate


def bounded_parallel_map(function, items, workers: int):
    if workers == 1:
        for item in items:
            yield function(item)
        return
    with ThreadPoolExecutor(max_workers=workers) as executor:
        pending: deque[Future] = deque()
        for item in items:
            pending.append(executor.submit(function, item))
            if len(pending) == workers:
                yield pending.popleft().result()
        while pending:
            yield pending.popleft().result()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--beam-root",
        type=Path,
        required=True,
        help="Path to the cloned BEAM repository root",
    )
    parser.add_argument(
        "--chat-size",
        choices=VALID_SIZES,
        required=True,
        help="BEAM chat size to evaluate",
    )
    parser.add_argument(
        "--output", type=Path, required=True, help="JSONL retrieval output path"
    )
    parser.add_argument(
        "--api-url", default="http://127.0.0.1:8787", help="Knowledge Twin loopback API"
    )
    parser.add_argument(
        "--start-index", type=int, default=0, help="Starting chat directory index"
    )
    parser.add_argument(
        "--end-index", type=int, help="Ending chat directory index (exclusive)"
    )
    parser.add_argument(
        "--top-k",
        type=int,
        default=50,
        help="Returned turn-groups per question (1-1000)",
    )
    parser.add_argument(
        "--timeout-seconds", type=float, default=120.0, help="HTTP timeout per request"
    )
    parser.add_argument(
        "--workers",
        type=int,
        default=1,
        help="Independent chats to run concurrently (1-32)",
    )
    parser.add_argument(
        "--batch-size",
        type=int,
        default=32,
        help="Events per atomic append batch (1-256)",
    )
    parser.add_argument(
        "--retries",
        type=int,
        default=3,
        help="Retries for HTTP 408, 429, and 503 (0-10)",
    )
    parser.add_argument(
        "--retry-backoff-seconds",
        type=float,
        default=0.25,
        help="Initial exponential retry delay",
    )
    parser.add_argument(
        "--skip-ingest",
        action="store_true",
        help="Query already-ingested deterministic histories",
    )
    parser.add_argument(
        "--retrieval-mode",
        choices=("fts", "claims", "semantic", "fact"),
        default="fts",
        help="Retrieval lane: fts (full-text), claims (candidate Lens tokens), "
        "semantic (Voyage vectors), or fact (typed-fact projection)",
    )
    parser.add_argument(
        "--semantic-model",
        default=SEMANTIC_DEFAULT_MODEL,
        help="Voyage model for --retrieval-mode semantic (default: voyage-4-lite)",
    )
    parser.add_argument(
        "--semantic-output-dimension",
        type=int,
        default=None,
        help="Embedding dimension (voyage-4-lite: 256/512/1024/2048; default 1024)",
    )
    parser.add_argument(
        "--resume",
        action="store_true",
        help="Append only question IDs missing from existing JSONL",
    )
    args = parser.parse_args()
    if not 1 <= args.top_k <= 1_000:
        parser.error("--top-k must be between 1 and 1000")
    if args.timeout_seconds <= 0:
        parser.error("--timeout-seconds must be positive")
    if not 1 <= args.workers <= 32:
        parser.error("--workers must be between 1 and 32")
    if not 1 <= args.batch_size <= 256:
        parser.error("--batch-size must be between 1 and 256")
    if not 0 <= args.retries <= 10:
        parser.error("--retries must be between 0 and 10")
    if args.retry_backoff_seconds < 0:
        parser.error("--retry-backoff-seconds must not be negative")
    if args.start_index < 0:
        parser.error("--start-index must not be negative")
    return args


def process_chat(
    client: ApiClient,
    size: str,
    chat_id: str,
    chat_dir: Path,
    top_k: int,
    skip_ingest: bool,
    retrieval_mode: str = "fts",
    semantic_embedder: SemanticEmbedder | None = None,
) -> tuple[list[dict[str, Any]], float, bool]:
    """Ingest one chat and run retrieval for all its probing questions."""
    chat_path = chat_dir / "chat.json"
    pq_path = chat_dir / "probing_questions" / "probing_questions.json"
    batches = load_chat(chat_path)
    probing = load_probing_questions(pq_path)

    ingest_started = time.perf_counter()
    if skip_ingest:
        if retrieval_mode == "claims":
            raise ValueError(
                "claim retrieval mode cannot use --skip-ingest: the candidate "
                "Lens projection must follow a fresh ingest of this chat"
            )
        msg_to_entity, group_to_transcript, group_to_timestamp = (
            message_ids_to_entities(size, chat_id, batches)
        )
        ingest_elapsed_ms = 0.0
    else:
        ingested = ingest_chat(client, size, chat_id, batches)
        msg_to_entity, group_to_transcript, group_to_timestamp = (
            message_ids_to_entities(size, chat_id, batches)
        )
        ingest_elapsed_ms = (time.perf_counter() - ingest_started) * 1_000.0
        if retrieval_mode == "claims":
            project_chat_claims(client, size, chat_id, ingested)

    records: list[dict[str, Any]] = []
    for question_type, questions in probing.items():
        if not isinstance(questions, list):
            continue
        for q_index, question in enumerate(questions):
            if not isinstance(question, dict):
                continue
            record = process_question(
                client,
                size,
                chat_id,
                question_type,
                q_index,
                question,
                msg_to_entity,
                group_to_transcript,
                group_to_timestamp,
                top_k,
                ingest_elapsed_ms,
                skip_ingest,
                retrieval_mode,
                semantic_embedder,
            )
            records.append(record)
    return records, ingest_elapsed_ms, skip_ingest


def project_chat_claims(
    client: ApiClient,
    size: str,
    chat_id: str,
    ingested: IngestedChat,
) -> None:
    """Run the candidate Lens projection lifecycle for one ingested chat.

    Opens a run at the ingest boundary, projects each turn-group entity's
    user-turn slices, records source coverage, and finalizes the run so the
    token-mention output becomes queryable through ``/v1/working-memory``.
    """
    if not ingested.transcript_sources or not ingested.boundary:
        raise ValueError(
            f"chat {chat_key(size, chat_id)} has no ingest receipts to project"
        )
    claim_run(client, size, chat_id, ingested.boundary)
    for entity, (source_seq, slices) in ingested.transcript_sources.items():
        project_claims(client, size, chat_id, entity, source_seq, slices)
    claim_coverage(
        client,
        size,
        chat_id,
        ingested.boundary,
        [
            source_seq
            for _entity, (source_seq, _slices) in ingested.transcript_sources.items()
        ],
    )
    claim_finalize(client, size, chat_id, ingested.boundary)


def main() -> int:
    args = parse_args()
    try:
        client = ApiClient(
            args.api_url,
            args.timeout_seconds,
            retries=args.retries,
            retry_backoff_seconds=args.retry_backoff_seconds,
        )
        chat_dirs = list(iter_chat_dirs(args.beam_root, args.chat_size))
        end = args.end_index if args.end_index is not None else len(chat_dirs)
        if end > len(chat_dirs):
            end = len(chat_dirs)
        selected = chat_dirs[args.start_index : end]
        if not selected:
            print(
                f"error: no chats selected for {args.chat_size}[{args.start_index}:{end}]",
                file=sys.stderr,
            )
            return 1

        args.output.parent.mkdir(parents=True, exist_ok=True)
        completed, aggregate = (
            load_completed_output(args.output) if args.resume else (set(), [])
        )

        semantic_embedder = None
        if args.retrieval_mode == "semantic":
            semantic_embedder = SemanticEmbedder(
                args.semantic_model,
                output_dimension=args.semantic_output_dimension,
            )
            print(
                f"semantic model: {semantic_embedder.model_name} "
                f"(revision {semantic_embedder.revision})",
                file=sys.stderr,
            )

        def chat_work(item: tuple[str, Path]) -> list[dict[str, Any]]:
            chat_id, chat_dir = item
            records, _, _ = process_chat(
                client,
                args.chat_size,
                chat_id,
                chat_dir,
                args.top_k,
                args.skip_ingest,
                args.retrieval_mode,
                semantic_embedder,
            )
            return [r for r in records if r["question_id"] not in completed]

        all_records = bounded_parallel_map(chat_work, selected, args.workers)
        mode = "a" if args.resume else "w"
        with args.output.open(mode, encoding="utf-8") as output:
            position = 0
            for records in all_records:
                for record in records:
                    print(json.dumps(record, ensure_ascii=False), file=output)
                    output.flush()
                    position += 1
                    if not record.get("abstention"):
                        metrics = record["retrieval_results"]["metrics"]["session"]
                        if metrics:
                            aggregate.append(metrics)
                    completed.add(record["question_id"])
                    print(
                        f"[{position} appended, {len(completed)} complete] {record['question_id']}",
                        file=sys.stderr,
                    )
        print_summary(aggregate)
        return 0
    except (ApiError, OSError, ValueError, json.JSONDecodeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


def print_summary(metrics: list[dict[str, float]]) -> None:
    scoreable = [m for m in metrics if m]
    print(
        f"retrieval aggregate questions (excluding abstention / no-gold): {len(scoreable)}"
    )
    if not scoreable:
        return
    for name in (
        "recall_any@1",
        "recall_any@3",
        "recall_all@5",
        "ndcg_any@5",
        "recall_all@10",
        "ndcg_any@10",
        "recall_all@50",
        "ndcg_any@50",
    ):
        values = [m[name] for m in scoreable if name in m]
        if values:
            print(f"{name}: {sum(values) / len(values):.4f}")


if __name__ == "__main__":
    raise SystemExit(main())
