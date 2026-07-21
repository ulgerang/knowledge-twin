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
import sys
import time
import urllib.error
import urllib.request
import uuid
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


PROFILE = "longmemeval.conversation"
PACK_ID = "benchmark.longmemeval"
PACK_VERSION = "0.1.0"
SOURCE_IDENTITY = "longmemeval://cleaned"
ID_NAMESPACE = uuid.UUID("f57e1ca8-2c74-5dbf-9e52-67c9b3692a09")
CUTOFFS = (1, 3, 5, 10, 30, 50)
MAX_BATCH_PAYLOAD_BYTES = 15 * 1_048_576
TRANSIENT_HTTP_STATUSES = frozenset({408, 429, 503})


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
    return {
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


def as_rfc3339(value: str) -> str:
    """Convert the dataset's timestamp format to the public wire format."""
    try:
        parsed = datetime.strptime(value, "%Y/%m/%d (%a) %H:%M")
    except ValueError as error:
        raise ValueError(f"unsupported LongMemEval timestamp {value!r}") from error
    return parsed.replace(tzinfo=timezone.utc).isoformat().replace("+00:00", "Z")


def transcript(session: list[dict[str, Any]]) -> str:
    """Preserve every turn but deliberately omit benchmark-only labels."""
    chunks: list[str] = []
    for turn in session:
        role = turn.get("role")
        content = turn.get("content")
        if role not in {"user", "assistant"} or not isinstance(content, str):
            raise ValueError("every LongMemEval turn needs string role and content")
        chunks.append(f"[{role}]\n{content}")
    value = "\n\n".join(chunks)
    if not value.strip():
        raise ValueError("LongMemEval session transcript must not be blank")
    return value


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
) -> None:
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

    def flush() -> None:
        nonlocal pending_bytes
        if pending:
            client.post("/v1/events/batch", payload(list(pending)))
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
) -> dict[str, str]:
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
    for instance_key, session_id, session_date, session in chronological:
        entity = stable_uuid("session", question_id, instance_key)
        entity_to_session[entity] = session_id
        occurred_at = as_rfc3339(session_date)
        source_revision = f"{revision_base}/{instance_key}"
        session_transcript = transcript(session)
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
    post_event_batches(client, events, batch_size)
    return entity_to_session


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
) -> dict[str, Any]:
    question = required_string(entry, "question")
    query_started = time.perf_counter()
    response = client.post("/v1/query", fts_request(entry, question, top_k))
    query_elapsed_ms = (time.perf_counter() - query_started) * 1_000.0
    question_id = required_string(entry, "question_id")
    context_by_entity = {
        stable_uuid("session", question_id, instance_key): (session, session_date)
        for instance_key, _session_id, session_date, session in session_rows(entry)
    }
    ranked_items: list[dict[str, Any]] = []
    seen: set[str] = set()
    for result in response.get("results", []):
        entity_id = result.get("entity_id")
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
        if len(ranked_items) == top_k:
            break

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
            "query_requests": 1,
            "ingest_skipped": ingest_skipped,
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
    return args


def main() -> int:
    args = parse_args()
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
            else:
                mapping = ingest_question(client, entry, args.batch_size)
            ingest_elapsed_ms = (time.perf_counter() - ingest_started) * 1_000.0
            return retrieval_record(
                client,
                entry,
                mapping,
                args.top_k,
                ingest_elapsed_ms=ingest_elapsed_ms,
                ingest_skipped=args.skip_ingest,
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
