#!/usr/bin/env python3
"""Run the LongMemEval retrieval protocol against a Knowledge Twin API.

The runner intentionally measures retrieval only. It imports source
transcripts through the public Pack API, queries PostgreSQL FTS, and emits the
JSONL fields used by LongMemEval's official retrieval reports. It never sends
gold answers or evidence labels to Knowledge Twin.
"""

from __future__ import annotations

import argparse
from collections import Counter, deque
from concurrent.futures import Future, ThreadPoolExecutor
from itertools import islice
import json
import importlib.util
import sys
import time
import urllib.error
import urllib.request
import uuid
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

try:
    from . import luna_candidate_reranker as adaptive_reranker
except ImportError:
    _MODULE_DIRECTORY = Path(__file__).parent
    if str(_MODULE_DIRECTORY) not in sys.path:
        sys.path.insert(0, str(_MODULE_DIRECTORY))
    _RERANKER_SPEC = importlib.util.spec_from_file_location(
        "adaptive_memory_reranker_shared", _MODULE_DIRECTORY / "luna_candidate_reranker.py"
    )
    assert _RERANKER_SPEC and _RERANKER_SPEC.loader
    adaptive_reranker = importlib.util.module_from_spec(_RERANKER_SPEC)
    sys.modules[_RERANKER_SPEC.name] = adaptive_reranker
    _RERANKER_SPEC.loader.exec_module(adaptive_reranker)


PROFILE = "longmemeval.conversation"
PACK_ID = "benchmark.longmemeval"
PACK_VERSION = "0.1.0"
SOURCE_IDENTITY = "longmemeval://cleaned"
ID_NAMESPACE = uuid.UUID("f57e1ca8-2c74-5dbf-9e52-67c9b3692a09")
CUTOFFS = (1, 3, 5, 10, 30, 50)
MAX_BATCH_PAYLOAD_BYTES = 15 * 1_048_576
TRANSIENT_HTTP_STATUSES = frozenset({408, 429, 503})
CLAIM_LENS_ID = "lme:token-mention"
CLAIM_LENS_VERSION = "lme:token-mention-v1"
TOKEN_NORMALIZER_VERSION = "lme:ascii-word-lower-v1"
MAX_TOKENS_PER_USER_TURN = 64
MAX_USER_TURNS_PER_CLAIM_BATCH = 16
ADAPTIVE_DIAGNOSTIC_KEY = "adaptive_memory_reranker"
ADAPTIVE_ROUTER_POLICY = "all"


class ApiError(RuntimeError):
    """A bounded, user-safe API request failure."""


UserTurnSlice = tuple[int, int, str]


class IngestedQuestion(dict[str, str]):
    """Legacy entity mapping plus receipt-derived Claim projection metadata."""
    def __init__(
        self,
        mapping: dict[str, str],
        sources: dict[str, tuple[int, list[UserTurnSlice]]],
        boundary: int,
    ) -> None:
        super().__init__(mapping)
        self.sources = sources
        self.boundary = boundary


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
                with urllib.request.urlopen(request, timeout=self.timeout_seconds) as response:
                    return json.loads(response.read().decode("utf-8"))
            except urllib.error.HTTPError as error:
                detail = error.read().decode("utf-8", errors="replace")[:1_024]
                if error.code in TRANSIENT_HTTP_STATUSES and attempt < self.retries:
                    time.sleep(self.retry_backoff_seconds * (2**attempt))
                    continue
                raise ApiError(f"{path} returned HTTP {error.code}: {detail}") from error
            except urllib.error.URLError as error:
                raise ApiError(f"{path} could not reach {self.base_url}: {error.reason}") from error
        raise AssertionError("bounded retry loop must return or raise")


def iter_json_array(path: Path, chunk_size: int = 65_536):
    """Incrementally decode one top-level JSON array from ``path``."""
    if chunk_size < 1:
        raise ValueError("JSON chunk size must be positive")
    decoder = json.JSONDecoder()
    with path.open("r", encoding="utf-8") as stream:
        buffer = ""
        cursor = 0

        def read_more() -> bool:
            nonlocal buffer, cursor
            chunk = stream.read(chunk_size)
            if not chunk:
                return False
            buffer = buffer[cursor:] + chunk
            cursor = 0
            return True

        def skip_whitespace() -> bool:
            nonlocal cursor
            while True:
                while cursor < len(buffer) and buffer[cursor].isspace():
                    cursor += 1
                if cursor < len(buffer):
                    return True
                if not read_more():
                    return False

        if not skip_whitespace() or buffer[cursor] != "[":
            raise ValueError("LongMemEval dataset root must be a JSON array")
        cursor += 1
        first = True

        while True:
            if not skip_whitespace():
                raise ValueError("unterminated LongMemEval dataset array")
            if buffer[cursor] == "]":
                cursor += 1
                while True:
                    while cursor < len(buffer) and buffer[cursor].isspace():
                        cursor += 1
                    if cursor < len(buffer):
                        raise ValueError("unexpected content after LongMemEval dataset array")
                    if not read_more():
                        return

            if not first:
                if buffer[cursor] != ",":
                    raise ValueError("LongMemEval dataset entries must be comma-separated")
                cursor += 1
                if not skip_whitespace():
                    raise ValueError("unterminated LongMemEval dataset array")

            while True:
                try:
                    value, end = decoder.raw_decode(buffer, cursor)
                    cursor = end
                    break
                except json.JSONDecodeError as error:
                    if not read_more():
                        raise ValueError(f"invalid LongMemEval dataset JSON: {error}") from error
            yield value
            first = False


def stable_uuid(kind: str, question_id: str, suffix: str = "") -> str:
    """Create a deterministic UUID so reruns are idempotent."""
    return str(uuid.uuid5(ID_NAMESPACE, f"{kind}/{question_id}/{suffix}"))


def manifest() -> dict[str, Any]:
    value = {
        "protocol_version": 1,
        "pack_id": PACK_ID,
        "pack_version": PACK_VERSION,
        "kernel_range": ">=0.1.0",
        "profiles": [PROFILE],
        "namespace_prefixes": ["lme:"],
        "entity_types": ["lme:session"],
        "event_types": ["lme:session_recorded"],
        "relation_types": [],
        "state_facets": ["lme:transcript"],
        "authority_policy": "benchmark.longmemeval/source-v1",
        "query_policy": "benchmark.longmemeval/fts-v1",
        "migrations": [],
    }
    value["lenses"] = [{
        "lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION,
        "input_contract_version": "lme:transcript-utf8-v1",
        "output_contract_version": "lme:token-claim-v1",
        "execution_kind": "external_projection", "source_facets": ["lme:transcript"],
        "output_predicates": ["lme:mentions-token"],
        "max_claims_per_slice": MAX_TOKENS_PER_USER_TURN,
        "max_claims_per_batch": 1024,
    }]
    return value


def normalized_tokens(text: str) -> list[str]:
    """Fixed source-only lexical normalizer used by the candidate Lens."""
    import re
    return re.findall(r"[a-z0-9]+", text.lower())


def as_rfc3339(value: str) -> str:
    """Convert the dataset's timestamp format to the public wire format."""
    try:
        parsed = datetime.strptime(value, "%Y/%m/%d (%a) %H:%M")
    except ValueError as error:
        raise ValueError(f"unsupported LongMemEval timestamp {value!r}") from error
    return parsed.replace(tzinfo=timezone.utc).isoformat().replace("+00:00", "Z")


def transcript_and_user_turn_slices(
    session: list[dict[str, Any]],
) -> tuple[str, list[UserTurnSlice]]:
    """Construct a transcript and exact UTF-8 spans for its user content."""
    chunks: list[str] = []
    slices: list[UserTurnSlice] = []
    offset = 0
    for turn in session:
        role = turn.get("role")
        content = turn.get("content")
        if role not in {"user", "assistant"} or not isinstance(content, str):
            raise ValueError("every LongMemEval turn needs string role and content")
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
        raise ValueError("LongMemEval session transcript must not be blank")
    return value, slices


def transcript(session: list[dict[str, Any]]) -> str:
    """Preserve every turn but deliberately omit benchmark-only labels."""
    return transcript_and_user_turn_slices(session)[0]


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
                    "actor": "longmemeval-benchmark-adapter",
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
            receipts.extend(client.post("/v1/events/batch", payload(list(pending))).get("receipts", []))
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
            raise ValueError("one LongMemEval event exceeds the safe batch request size")
        pending.append(submission)
        pending_bytes += separator_bytes + submission_bytes
    flush()
    return receipts


def question_ids(question_id: str) -> tuple[str, str]:
    return stable_uuid("space", question_id), stable_uuid("scope", question_id)


def session_rows(
    entry: dict[str, Any],
) -> list[tuple[str, str, str, list[dict[str, Any]]]]:
    """Return stable instance keys while preserving official corpus IDs."""
    question_id = required_string(entry, "question_id")
    session_ids = required_list(entry, "haystack_session_ids")
    dates = required_list(entry, "haystack_dates")
    sessions = required_list(entry, "haystack_sessions")
    if not (len(session_ids) == len(dates) == len(sessions)):
        raise ValueError(f"{question_id}: session identifiers, dates, and bodies differ in length")

    counts = Counter(session_ids)
    occurrences: Counter[str] = Counter()
    rows: list[tuple[str, str, str, list[dict[str, Any]]]] = []
    for position, (session_id, session_date, session) in enumerate(
        zip(session_ids, dates, sessions)
    ):
        if (
            not isinstance(session_id, str)
            or not isinstance(session_date, str)
            or not isinstance(session, list)
        ):
            raise ValueError(f"{question_id}: invalid session at position {position}")
        occurrence = occurrences[session_id]
        occurrences[session_id] += 1
        instance_key = (
            session_id
            if counts[session_id] == 1
            else f"{session_id}/occurrence/{occurrence}"
        )
        rows.append((instance_key, session_id, session_date, session))
    return rows


def ingest_question(
    client: ApiClient,
    entry: dict[str, Any],
    batch_size: int = 32,
) -> IngestedQuestion:
    """Append a question's source history, returning entity-to-session mapping."""
    question_id = required_string(entry, "question_id")
    space, scope = question_ids(question_id)
    base_time = as_rfc3339(required_string(entry, "question_date"))
    revision_base = f"cleaned/{question_id}"
    producer_id = f"longmemeval-benchmark-adapter/{question_id}"

    events = [
        event_submission(
            event_id=stable_uuid("event", question_id, "space"),
            idempotency_key=f"longmemeval/{question_id}/space",
            producer_id=producer_id,
            space=space,
            scope=None,
            entity=None,
            occurred_at=base_time,
            source_revision=f"{revision_base}/space",
            event={"type": "space_registered", "payload_version": 1},
        ),
        event_submission(
            event_id=stable_uuid("event", question_id, "scope"),
            idempotency_key=f"longmemeval/{question_id}/scope",
            producer_id=producer_id,
            space=space,
            scope=scope,
            entity=None,
            occurred_at=base_time,
            source_revision=f"{revision_base}/scope",
            event={
                "type": "scope_created",
                "payload_version": 1,
                "parent": None,
                "label": f"LongMemEval question {question_id}",
            },
        ),
    ]

    chronological = sorted(session_rows(entry), key=lambda row: as_rfc3339(row[2]))
    entity_to_session: dict[str, str] = {}
    slices_by_entity: dict[str, list[UserTurnSlice]] = {}
    for instance_key, session_id, session_date, session in chronological:
        entity = stable_uuid("session", question_id, instance_key)
        entity_to_session[entity] = session_id
        occurred_at = as_rfc3339(session_date)
        source_revision = f"{revision_base}/{instance_key}"
        session_transcript, slices_by_entity[entity] = transcript_and_user_turn_slices(session)
        events.append(
            event_submission(
                event_id=stable_uuid("event", question_id, f"entity/{instance_key}"),
                idempotency_key=f"longmemeval/{question_id}/entity/{instance_key}",
                producer_id=producer_id,
                space=space,
                scope=scope,
                entity=entity,
                occurred_at=occurred_at,
                source_revision=source_revision,
                event={
                    "type": "entity_registered",
                    "payload_version": 1,
                    "scope": scope,
                    "label": session_id,
                },
            )
        )
        events.append(
            event_submission(
                event_id=stable_uuid("event", question_id, f"transcript/{instance_key}"),
                idempotency_key=f"longmemeval/{question_id}/transcript/{instance_key}",
                producer_id=producer_id,
                space=space,
                scope=scope,
                entity=entity,
                occurred_at=occurred_at,
                source_revision=source_revision,
                event={
                    "type": "entity_state_facet_set",
                    "payload_version": 1,
                    "entity": entity,
                    "facet": "lme:transcript",
                    "value": session_transcript,
                },
            )
        )
    receipts = post_event_batches(client, events, batch_size)
    sequence_by_event = {receipt.get("event_id"): receipt.get("ledger_sequence") for receipt in receipts}
    transcript_sources = {}
    for instance_key, _session_id, _date, _session in chronological:
        entity = stable_uuid("session", question_id, instance_key)
        sequence = sequence_by_event.get(stable_uuid("event", question_id, f"transcript/{instance_key}"))
        if isinstance(sequence, int):
            transcript_sources[entity] = (sequence, slices_by_entity[entity])
    boundary = max((r["ledger_sequence"] for r in receipts if isinstance(r.get("ledger_sequence"), int)), default=0)
    return IngestedQuestion(entity_to_session, transcript_sources, boundary)


def claim_run(client: ApiClient, space: str, boundary: int) -> dict[str, Any]:
    return client.post("/v1/candidate-projections/lens-runs", {"manifest": manifest(), "request": {
        "space": space, "profile": PROFILE, "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION},
        "generator_version": TOKEN_NORMALIZER_VERSION, "canonical_boundary_seq": boundary,
    }})


def project_claims(
    client: ApiClient,
    space: str,
    entity: str,
    source_seq: int,
    slices: list[UserTurnSlice],
) -> None:
    # At most 16 slices × 64 Claims each: bounded at the declared batch limit
    # without adding an HTTP round trip for every user turn.
    for chunk_start in range(0, len(slices), MAX_USER_TURNS_PER_CLAIM_BATCH):
        chunk = slices[chunk_start:chunk_start + MAX_USER_TURNS_PER_CLAIM_BATCH]
        evidence_slices = []
        referents: list[dict[str, Any]] = []
        claims: list[dict[str, Any]] = []
        for slice_index, (start, end, text) in enumerate(chunk):
            evidence_slices.append({
                "source_set_seq": source_seq, "source_facet": "lme:transcript",
                "segmentation_version": "lme:user-turn-utf8-v1",
                "segment_metadata": {"turn": chunk_start + slice_index},
                "byte_start": start, "byte_end": end,
            })
            for token in list(dict.fromkeys(normalized_tokens(text)))[:MAX_TOKENS_PER_USER_TURN]:
                referent_index = len(referents)
                referents.append({"slice_index": slice_index, "normalized_mention": token})
                claims.append({
                    "subject": {"kind": "referent", "referent_index": referent_index},
                    "predicate": "lme:mentions-token", "object": {"kind": "literal", "value": token},
                    "state": "affirmed", "confidence": 1.0, "derivation_kind": "extracted",
                    "derivation_depth": 0,
                    "derivation_metadata": {"tokenizer": "ascii-word-lower", "version": TOKEN_NORMALIZER_VERSION},
                    "evidence_slice_indices": [slice_index],
                })
        client.post("/v1/candidate-projections/claims", {"manifest": manifest(), "request": {
            "space": space, "profile": PROFILE, "entity": entity,
            "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION},
            "execution_kind": "external_projection", "generator_version": TOKEN_NORMALIZER_VERSION,
            "projected_ledger_seq": source_seq,
            "evidence_slices": evidence_slices,
            "referents": referents, "claims": claims,
        }})


def claims_ranked_entities(client: ApiClient, question: str, space: str, scope: str, top_k: int) -> list[str]:
    """Rank only source-derived token matches; labels never enter this boundary."""
    scores: dict[str, tuple[set[str], int]] = {}
    for token in dict.fromkeys(normalized_tokens(question)).keys():
        request = {"task_key": f"lme-token-{token}", "filters": {"target_space": space, "target_profiles": [PROFILE], "permitted_scope_roots": [scope], "recursive_scopes": True, "type_constraints": [], "canonical_assertions_only": False}, "consistency": {"mode": "fast"}, "lenses": [{"pack_id": PACK_ID, "pack_version": PACK_VERSION, "lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION}], "selector": {"predicates": ["lme:mentions-token"], "endpoint": {"kind": "literal", "value": token}, "max_claims": 1000}, "budget": {"max_elapsed_ms": 5000, "max_results": 1000, "max_graph_depth": 3, "max_graph_nodes": 100, "max_graph_edges": 200, "max_type_expansions": 10, "max_reconciliations": 5, "max_explanation_bytes": 4096}}
        response = client.post("/v1/working-memory", request)
        if response.get("completeness") != "complete" or any(x.get("is_stale") for x in response.get("lens_completeness", [])) or response.get("truncated"):
            raise ApiError("candidate Lens output is incomplete, stale, or truncated")
        for claim in response.get("claims", []):
            entity = claim.get("entity_id")
            if isinstance(entity, str):
                tokens, evidence = scores.get(entity, (set(), 0))
                tokens.add(token)
                scores[entity] = (tokens, evidence + len(claim.get("evidence", [])))
    return [entity for entity, _ in sorted(scores.items(), key=lambda item: (-len(item[1][0]), -item[1][1], item[0]))[:top_k]]


def fts_request(entry: dict[str, Any], fts_text: str, max_results: int) -> dict[str, Any]:
    question_id = required_string(entry, "question_id")
    space, scope = question_ids(question_id)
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
        # Matches LongMemEval's published eval_utils.py calculation.
        import math

        score += relevance / math.log2(position)
    return score


def retrieval_metrics(
    ranked_session_ids: list[str], answer_session_ids: list[str]
) -> dict[str, float]:
    """Match LongMemEval's session-level definitions at all published cutoffs."""
    correct = set(answer_session_ids)
    relevances = [1 if session_id in correct else 0 for session_id in ranked_session_ids]
    ideal = sorted(relevances, reverse=True)
    metrics: dict[str, float] = {}
    for cutoff in CUTOFFS:
        recalled = set(ranked_session_ids[:cutoff])
        metrics[f"recall_any@{cutoff}"] = float(bool(correct & recalled))
        metrics[f"recall_all@{cutoff}"] = float(correct.issubset(recalled))
        ideal_dcg = dcg(ideal, cutoff)
        metrics[f"ndcg_any@{cutoff}"] = dcg(relevances, cutoff) / ideal_dcg if ideal_dcg else 0.0
    return metrics


def retrieval_record(
    client: ApiClient,
    entry: dict[str, Any],
    entity_to_session: dict[str, str],
    top_k: int,
    ingest_elapsed_ms: float = 0.0,
    ingest_skipped: bool = False,
    retrieval_mode: str = "fts",
    adaptive_provider: Any | None = None,
    adaptive_config: dict[str, Any] | None = None,
) -> dict[str, Any]:
    question = required_string(entry, "question")
    if retrieval_mode == "claims-evidence":
        if adaptive_provider is None or adaptive_config is None:
            raise ValueError("claims-evidence requires an adaptive evidence provider")
        retrieval_limit = max(top_k, int(adaptive_config["candidate_count"]))
    else:
        retrieval_limit = top_k
    query_started = time.perf_counter()
    if retrieval_mode == "fts":
        response = client.post("/v1/query", fts_request(entry, question, top_k))
        ranked_entities = [result.get("entity_id") for result in response.get("results", [])]
        projection_requests = 0
        query_requests = 1
    else:
        space, scope = question_ids(required_string(entry, "question_id"))
        ranked_entities = claims_ranked_entities(client, question, space, scope, retrieval_limit)
        projection_requests = 0
        query_requests = len(dict.fromkeys(normalized_tokens(question)))
    query_elapsed_ms = (time.perf_counter() - query_started) * 1_000.0
    question_id = required_string(entry, "question_id")
    context_by_entity = {
        stable_uuid("session", question_id, instance_key): (session, session_date)
        for instance_key, _session_id, session_date, session in session_rows(entry)
    }
    ranked_items: list[dict[str, Any]] = []
    seen: set[str] = set()
    for entity_id in ranked_entities:
        session_id = entity_to_session.get(entity_id)
        if session_id is None or session_id in seen:
            continue
        session, session_date = context_by_entity[entity_id]
        seen.add(session_id)
        ranked_items.append(
            {
                "corpus_id": session_id,
                "text": transcript(session),
                "timestamp": session_date,
            }
        )
        if len(ranked_items) == retrieval_limit:
            break

    # This is the ranking boundary.  Do not add benchmark labels to anything
    # passed into the adaptive reranker above this point.
    if retrieval_mode == "claims-evidence":
        assert adaptive_provider is not None and adaptive_config is not None
        router_policy = adaptive_config["router_policy"]
        router_selected = adaptive_reranker.should_rerank(question, router_policy)
        safe_source = {
            "question_id": question_id,
            "question": question,
            "question_date": required_string(entry, "question_date"),
            "retrieval_results": {"query": question, "ranked_items": ranked_items},
        }
        pack = None
        try:
            # Build the exact same safe, anonymized request for both router
            # outcomes so diagnostics can identify the bounded input without
            # exposing benchmark labels.
            pack = adaptive_reranker.safe_candidate_pack(
                safe_source,
                candidate_count=adaptive_config["candidate_count"],
                max_candidate_chars=adaptive_config["max_candidate_chars"],
            )
        except ValueError as error:
            pack_error = error
        else:
            pack_error = None
        if router_selected:
            try:
                if pack is None:
                    raise pack_error or ValueError("could not build safe candidate pack")
                reranked_ids, evidence = adaptive_reranker.rerank_pack(
                    pack,
                    adaptive_provider,
                    repeat_count=adaptive_config["repeat_count"],
                    min_support_strength=adaptive_config["min_support_strength"],
                    provider_retries=adaptive_config["provider_retries"],
                )
                if adaptive_config["temporal_partition"]:
                    reranked_ids, partition = adaptive_reranker.apply_temporal_candidate_partition(
                        pack, reranked_ids
                    )
                    evidence["temporal_partition"] = partition
                evidence["router_decision"] = "selected"
                evidence["router_policy"] = router_policy
                evidence["rank_outcome"] = (
                    "evidence_promoted"
                    if evidence.get("promoted_tokens")
                    else "base_rank_preserved"
                )
                # Attach labels and recompute metrics only after the bounded
                # evidence rank has been finalized by the shared implementation.
                rank_source = dict(safe_source)
                rank_source["answer_session_ids"] = required_list(entry, "answer_session_ids")
                record = adaptive_reranker.reranked_record(
                    rank_source,
                    pack,
                    reranked_ids[:top_k],
                    evidence,
                    adaptive_provider,
                    candidate_count=adaptive_config["candidate_count"],
                    max_candidate_chars=adaptive_config["max_candidate_chars"],
                    repeat_count=adaptive_config["repeat_count"],
                    min_support_strength=adaptive_config["min_support_strength"],
                    provider_retries=adaptive_config["provider_retries"],
                    diagnostic_key=ADAPTIVE_DIAGNOSTIC_KEY,
                )
                # Keep the benchmark envelope identical to the normal runner.
                record.update({
                    "question_type": required_string(entry, "question_type"),
                    "answer": required_value(entry, "answer"),
                    "haystack_dates": required_list(entry, "haystack_dates"),
                    "haystack_sessions": required_list(entry, "haystack_sessions"),
                    "haystack_session_ids": required_list(entry, "haystack_session_ids"),
                })
                record["benchmark_diagnostics"].update({
                    "ingest_elapsed_ms": round(ingest_elapsed_ms, 3),
                    "query_elapsed_ms": round(query_elapsed_ms, 3),
                    "query_requests": query_requests,
                    "projection_requests": projection_requests,
                    "retrieval_mode": retrieval_mode,
                    "ingest_skipped": ingest_skipped,
                })
                return record
            except (OSError, RuntimeError, ValueError) as error:
                fallback = f"setup_failure:{type(error).__name__}"
        else:
            fallback = "router_not_selected"
        adaptive_diagnostics = {
            "status": "fallback",
            "fallback_reason": fallback,
            "router_decision": "selected" if router_selected else "not_selected",
            "router_policy": router_policy,
            "provider": adaptive_provider.provider_name,
            "requested_model": adaptive_provider.requested_model,
            "provider_version": adaptive_provider.provider_version,
            "prompt_version": adaptive_reranker.PROMPT_VERSION,
            "schema_version": adaptive_reranker.SCHEMA_VERSION,
            "consensus_policy": adaptive_reranker.CONSENSUS_POLICY,
            "safe_input_digest": (
                adaptive_reranker.safe_input_digest(pack.provider_input) if pack else None
            ),
            "candidate_count": adaptive_config["candidate_count"],
            "max_candidate_chars": adaptive_config["max_candidate_chars"],
            "repeat_count": adaptive_config["repeat_count"],
            "min_support_strength": adaptive_config["min_support_strength"],
            "provider_retries": adaptive_config["provider_retries"],
            "elapsed_ms": [],
            "evidence": [],
        }
    else:
        adaptive_diagnostics = None

    ranked_items = ranked_items[:top_k]
    answer_session_ids = required_list(entry, "answer_session_ids")
    ranked_session_ids = [item["corpus_id"] for item in ranked_items]
    return {
        "question_id": required_string(entry, "question_id"),
        "question_type": required_string(entry, "question_type"),
        "question": required_string(entry, "question"),
        "answer": required_value(entry, "answer"),
        "question_date": required_string(entry, "question_date"),
        "haystack_dates": required_list(entry, "haystack_dates"),
        "haystack_sessions": required_list(entry, "haystack_sessions"),
        "haystack_session_ids": required_list(entry, "haystack_session_ids"),
        "answer_session_ids": answer_session_ids,
        "benchmark_diagnostics": {
            "ingest_elapsed_ms": round(ingest_elapsed_ms, 3),
            "query_elapsed_ms": round(query_elapsed_ms, 3),
            "query_requests": query_requests,
            "projection_requests": projection_requests,
            "retrieval_mode": retrieval_mode,
            "ingest_skipped": ingest_skipped,
            **({ADAPTIVE_DIAGNOSTIC_KEY: adaptive_diagnostics} if adaptive_diagnostics else {}),
        },
        "retrieval_results": {
            "query": question,
            "ranked_items": ranked_items,
            "metrics": {
                "session": retrieval_metrics(ranked_session_ids, answer_session_ids),
                "turn": {},
            },
        },
    }


def required_string(entry: dict[str, Any], field: str) -> str:
    value = entry.get(field)
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"LongMemEval field {field!r} must be a nonblank string")
    return value


def required_value(entry: dict[str, Any], field: str) -> Any:
    if field not in entry:
        raise ValueError(f"LongMemEval field {field!r} is required")
    return entry[field]


def required_list(entry: dict[str, Any], field: str) -> list[Any]:
    value = entry.get(field)
    if not isinstance(value, list):
        raise ValueError(f"LongMemEval field {field!r} must be a list")
    return value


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
                raise ValueError(f"invalid resume JSONL at line {line_number}: {error}") from error
            if not isinstance(record, dict):
                raise ValueError(f"resume JSONL line {line_number} must be an object")
            question_id = required_string(record, "question_id")
            if question_id in completed:
                raise ValueError(f"resume JSONL repeats question_id {question_id!r}")
            completed.add(question_id)
            if not question_id.endswith("_abs"):
                try:
                    metrics = record["retrieval_results"]["metrics"]["session"]
                except (KeyError, TypeError) as error:
                    raise ValueError(
                        f"resume JSONL line {line_number} lacks session retrieval metrics"
                    ) from error
                if not isinstance(metrics, dict):
                    raise ValueError(
                        f"resume JSONL line {line_number} has invalid session retrieval metrics"
                    )
                aggregate.append(metrics)
    return completed, aggregate


def bounded_parallel_map(function, entries, workers: int):
    """Map with at most ``workers`` entries decoded and in flight."""
    if workers == 1:
        for item in entries:
            yield function(item)
        return
    with ThreadPoolExecutor(max_workers=workers) as executor:
        pending: deque[Future] = deque()
        for item in entries:
            pending.append(executor.submit(function, item))
            if len(pending) == workers:
                yield pending.popleft().result()
        while pending:
            yield pending.popleft().result()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--dataset", type=Path, required=True, help="Official LongMemEval JSON dataset"
    )
    parser.add_argument("--retrieval-mode", choices=("fts", "claims", "claims-evidence"), default="fts", help="FTS baseline, candidate Claim lexical retrieval, or opt-in evidence-adjudicated Claims")
    parser.add_argument("--output", type=Path, required=True, help="JSONL retrieval output path")
    parser.add_argument(
        "--api-url",
        default="http://127.0.0.1:8787",
        help="Knowledge Twin loopback API",
    )
    parser.add_argument("--limit", type=int, help="Bound questions for a pilot")
    parser.add_argument(
        "--top-k", type=int, default=50, help="Returned sessions per question (1-1000)"
    )
    parser.add_argument(
        "--timeout-seconds", type=float, default=120.0, help="HTTP timeout per request"
    )
    parser.add_argument(
        "--workers",
        type=int,
        default=1,
        help="Independent question histories to run concurrently (1-32)",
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
        "--resume",
        action="store_true",
        help="Append only question IDs missing from existing JSONL",
    )
    parser.add_argument("--reranker-model", default=adaptive_reranker.DEFAULT_MODEL)
    parser.add_argument(
        "--reranker-reasoning-effort", choices=("low", "medium", "high"), default="high"
    )
    parser.add_argument("--reranker-timeout-seconds", type=int, default=120)
    parser.add_argument("--reranker-candidate-count", type=int, default=50)
    parser.add_argument("--reranker-max-candidate-chars", type=int, default=4000)
    parser.add_argument("--reranker-repeat", type=int, default=2)
    parser.add_argument("--reranker-provider-retries", type=int, default=1)
    parser.add_argument("--reranker-min-support-strength", type=int, default=1)
    parser.add_argument(
        "--router-policy",
        choices=("all",),
        default=ADAPTIVE_ROUTER_POLICY,
        help="All-question policy for claims evidence adjudication",
    )
    parser.add_argument(
        "--reranker-temporal-partition", action="store_true",
        help="Apply the shared deterministic question/date partition after accepted evidence",
    )
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error("--limit must be positive")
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
    if args.reranker_timeout_seconds < 1:
        parser.error("--reranker-timeout-seconds must be positive")
    if not 1 <= args.reranker_candidate_count <= adaptive_reranker.MAX_INPUT_CANDIDATES:
        parser.error(f"--reranker-candidate-count must be between 1 and {adaptive_reranker.MAX_INPUT_CANDIDATES}")
    if args.reranker_max_candidate_chars < 256:
        parser.error("--reranker-max-candidate-chars must be at least 256")
    if args.reranker_repeat < 1:
        parser.error("--reranker-repeat must be positive")
    if args.reranker_provider_retries < 0:
        parser.error("--reranker-provider-retries cannot be negative")
    if not 1 <= args.reranker_min_support_strength <= 3:
        parser.error("--reranker-min-support-strength must be between 1 and 3")
    return args


def main() -> int:
    args = parse_args()
    retrieval_mode = getattr(args, "retrieval_mode", "fts")
    try:
        if args.dataset.resolve() == args.output.resolve():
            raise ValueError("dataset and output paths must differ")
        entries = iter_json_array(args.dataset)
        if args.limit:
            entries = islice(entries, args.limit)
        client = ApiClient(
            args.api_url,
            args.timeout_seconds,
            retries=args.retries,
            retry_backoff_seconds=args.retry_backoff_seconds,
        )
        adaptive_provider = None
        adaptive_config = None
        if retrieval_mode == "claims-evidence":
            adaptive_provider = adaptive_reranker.CodexEvidenceProvider(
                model=args.reranker_model,
                reasoning_effort=args.reranker_reasoning_effort,
                schema_path=adaptive_reranker.DEFAULT_SCHEMA,
                timeout_seconds=args.reranker_timeout_seconds,
            )
            adaptive_config = {
                "candidate_count": args.reranker_candidate_count,
                "max_candidate_chars": args.reranker_max_candidate_chars,
                "repeat_count": args.reranker_repeat,
                "provider_retries": args.reranker_provider_retries,
                "min_support_strength": args.reranker_min_support_strength,
                "router_policy": args.router_policy,
                "temporal_partition": args.reranker_temporal_partition,
            }
        args.output.parent.mkdir(parents=True, exist_ok=True)
        completed, aggregate = (
            load_completed_output(args.output) if args.resume else (set(), [])
        )
        seen_dataset_ids: set[str] = set()

        def pending_entries():
            for entry in entries:
                if not isinstance(entry, dict):
                    raise ValueError("dataset entries must be objects")
                question_id = required_string(entry, "question_id")
                if question_id in seen_dataset_ids:
                    raise ValueError(f"dataset repeats question_id {question_id!r}")
                seen_dataset_ids.add(question_id)
                if question_id not in completed:
                    yield entry

        def process_entry(entry: Any) -> dict[str, Any]:
            ingest_started = time.perf_counter()
            if args.skip_ingest:
                mapping = {
                    stable_uuid(
                        "session", required_string(entry, "question_id"), instance_key
                    ): session_id
                    for instance_key, session_id, _session_date, _session in session_rows(
                        entry
                    )
                }
                sources: dict[str, tuple[int, list[UserTurnSlice]]] = {}
                boundary = 0
            else:
                mapping = ingest_question(client, entry, args.batch_size)
                sources = mapping.sources
                boundary = mapping.boundary
            if retrieval_mode in ("claims", "claims-evidence"):
                if args.skip_ingest:
                    raise ValueError("Claim retrieval modes cannot use --skip-ingest because source ledger receipts are required")
                space, _scope = question_ids(required_string(entry, "question_id"))
                claim_run(client, space, boundary)
                for entity, (source_seq, slices) in sources.items():
                    project_claims(client, space, entity, source_seq, slices)
                client.post("/v1/candidate-projections/lens-runs/coverage", {"manifest": manifest(), "request": {"space": space, "profile": PROFILE, "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION}, "generator_version": TOKEN_NORMALIZER_VERSION, "canonical_boundary_seq": boundary, "source_set_seqs": [source_seq for source_seq, _slices in sources.values()]}})
                client.post("/v1/candidate-projections/lens-runs/finalize", {"manifest": manifest(), "request": {"space": space, "profile": PROFILE, "lens": {"lens_id": CLAIM_LENS_ID, "lens_version": CLAIM_LENS_VERSION}, "generator_version": TOKEN_NORMALIZER_VERSION, "canonical_boundary_seq": boundary}})
            ingest_elapsed_ms = (time.perf_counter() - ingest_started) * 1_000.0
            return retrieval_record(
                client,
                entry,
                mapping,
                args.top_k,
                ingest_elapsed_ms=ingest_elapsed_ms,
                ingest_skipped=args.skip_ingest,
                retrieval_mode=retrieval_mode,
                adaptive_provider=adaptive_provider,
                adaptive_config=adaptive_config,
            )

        records = bounded_parallel_map(process_entry, pending_entries(), args.workers)
        mode = "a" if args.resume else "w"
        with args.output.open(mode, encoding="utf-8") as output:
            for position, record in enumerate(records, start=1):
                print(json.dumps(record, ensure_ascii=False), file=output)
                output.flush()
                if not record["question_id"].endswith("_abs"):
                    aggregate.append(record["retrieval_results"]["metrics"]["session"])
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
    print(f"retrieval aggregate questions (excluding _abs): {len(metrics)}")
    if not metrics:
        return
    for name in (
        "recall_all@5",
        "ndcg_any@5",
        "recall_all@10",
        "ndcg_any@10",
        "recall_all@50",
        "ndcg_any@50",
    ):
        print(f"{name}: {sum(metric[name] for metric in metrics) / len(metrics):.4f}")


if __name__ == "__main__":
    raise SystemExit(main())
