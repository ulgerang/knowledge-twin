#!/usr/bin/env python3
"""Expand a completed ingest record to its bounded, label-blind session space."""

from __future__ import annotations

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import tempfile
from typing import Any, Sequence

try:
    from .run_retrieval import retrieval_metrics, transcript
except ImportError:
    from run_retrieval import retrieval_metrics, transcript


POLICY_VERSION = "ingested-full-space-opaque-order-v1"


def required_list(record: dict[str, Any], field: str) -> list[Any]:
    value = record.get(field)
    if not isinstance(value, list):
        raise ValueError(f"{field} must be a list")
    return value


def item_signature(item: dict[str, Any]) -> tuple[str, str, str]:
    values = (item.get("corpus_id"), item.get("timestamp"), item.get("text"))
    if not all(isinstance(value, str) and value for value in values):
        raise ValueError("ranked item has invalid corpus_id, timestamp, or text")
    return values  # type: ignore[return-value]


def opaque_order(item: tuple[int, dict[str, Any]]) -> bytes:
    position, value = item
    corpus_id, timestamp, text = item_signature(value)
    identity = "\x1f".join((corpus_id, timestamp, text, str(position)))
    return hashlib.sha256(identity.encode("utf-8")).digest()


def expanded_ranked_items(record: dict[str, Any]) -> list[dict[str, Any]]:
    """Return existing ranked occurrences followed by opaque-ordered remainder."""
    retrieval_results = record.get("retrieval_results")
    ranked = (
        retrieval_results.get("ranked_items")
        if isinstance(retrieval_results, dict)
        else None
    )
    if not isinstance(ranked, list):
        raise ValueError("retrieval_results.ranked_items must be a list")
    ranked_items = [dict(item) for item in ranked if isinstance(item, dict)]
    if len(ranked_items) != len(ranked):
        raise ValueError("every ranked item must be an object")

    session_ids = required_list(record, "haystack_session_ids")
    dates = required_list(record, "haystack_dates")
    sessions = required_list(record, "haystack_sessions")
    if not (len(session_ids) == len(dates) == len(sessions)):
        raise ValueError("haystack IDs, dates, and sessions differ in length")

    full_items: list[dict[str, Any]] = []
    for position, (session_id, occurred_at, session) in enumerate(
        zip(session_ids, dates, sessions)
    ):
        if not isinstance(session_id, str) or not session_id:
            raise ValueError(f"haystack_session_ids[{position}] is invalid")
        if not isinstance(occurred_at, str) or not occurred_at:
            raise ValueError(f"haystack_dates[{position}] is invalid")
        if not isinstance(session, list):
            raise ValueError(f"haystack_sessions[{position}] must be a list")
        full_items.append(
            {
                "corpus_id": session_id,
                "text": transcript(session),
                "timestamp": occurred_at,
            }
        )

    consumed = Counter(item_signature(item) for item in ranked_items)
    remaining: list[tuple[int, dict[str, Any]]] = []
    for position, item in enumerate(full_items):
        signature = item_signature(item)
        if consumed[signature] > 0:
            consumed[signature] -= 1
        else:
            remaining.append((position, item))
    if any(consumed.values()):
        raise ValueError("ranked items are not occurrences from the haystack")
    remaining.sort(key=opaque_order)
    return ranked_items + [item for _position, item in remaining]


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1_048_576), b""):
            digest.update(chunk)
    return digest.hexdigest()


def expanded_record(
    record: dict[str, Any], source_watermark: str, require_ingested: bool
) -> dict[str, Any]:
    diagnostics = record.get("benchmark_diagnostics")
    if require_ingested and (
        not isinstance(diagnostics, dict) or diagnostics.get("ingest_skipped") is not False
    ):
        raise ValueError("full-space expansion requires a successful ingest record")
    ranked_items = expanded_ranked_items(record)
    result = dict(record)
    retrieval_results = record.get("retrieval_results")
    updated_retrieval = (
        dict(retrieval_results) if isinstance(retrieval_results, dict) else {}
    )
    updated_retrieval["ranked_items"] = ranked_items
    expected = required_list(record, "answer_session_ids")
    updated_retrieval["metrics"] = {
        "session": retrieval_metrics(
            [item["corpus_id"] for item in ranked_items], expected
        ),
        "turn": {},
    }
    result["retrieval_results"] = updated_retrieval
    updated_diagnostics = dict(diagnostics) if isinstance(diagnostics, dict) else {}
    updated_diagnostics["full_space_candidate_expansion"] = {
        "policy_version": POLICY_VERSION,
        "source_watermark": source_watermark,
        "candidate_count": len(ranked_items),
    }
    result["benchmark_diagnostics"] = updated_diagnostics
    return result


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--require-ingested", action="store_true")
    args = parser.parse_args()
    if args.input.resolve() == args.output.resolve():
        parser.error("input and output must differ")
    return args


def main() -> int:
    args = parse_args()
    initial_stat = args.input.stat()
    source_watermark = f"sha256:{file_sha256(args.input)}"
    hashed_stat = args.input.stat()
    snapshot = (initial_stat.st_size, initial_stat.st_mtime_ns)
    if snapshot != (hashed_stat.st_size, hashed_stat.st_mtime_ns):
        raise RuntimeError("input changed while its source watermark was computed")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    records = 0
    temporary_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=args.output.parent,
            prefix=f".{args.output.name}.",
            suffix=".tmp",
            delete=False,
        ) as output:
            temporary_path = Path(output.name)
            with args.input.open(encoding="utf-8") as source:
                for line in source:
                    if not line.strip():
                        continue
                    record = expanded_record(
                        json.loads(line), source_watermark, args.require_ingested
                    )
                    print(json.dumps(record, ensure_ascii=False), file=output)
                    records += 1
        final_stat = args.input.stat()
        if snapshot != (final_stat.st_size, final_stat.st_mtime_ns):
            raise RuntimeError("input changed while full-space candidates were expanded")
        os.replace(temporary_path, args.output)
        temporary_path = None
    finally:
        if temporary_path is not None:
            temporary_path.unlink(missing_ok=True)
    print(f"expanded records: {records}")
    print(f"output sha256: {file_sha256(args.output)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
