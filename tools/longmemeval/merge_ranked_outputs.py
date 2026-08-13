#!/usr/bin/env python3
"""Merge ranked JSONL fragments in an authoritative source-record order."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import tempfile
from typing import Any, BinaryIO, Sequence


SIGNATURE_FIELDS = (
    "projector_version",
    "model_revision",
    "unit_kinds",
    "max_chars",
    "aggregation_policy",
    "fusion_policy",
    "lexical_weight",
    "semantic_weight",
    "source_watermark",
    "semantic_candidate_count",
)
LUNA_SIGNATURE_FIELDS = (
    "provider",
    "requested_model",
    "provider_version",
    "prompt_version",
    "schema_version",
    "consensus_policy",
    "fusion_policy",
    "evidence_graph_policy",
    "obligation_policy",
    "max_evidence_items",
    "max_obligations",
    "promoted_top_k",
    "candidate_count",
    "max_candidate_chars",
    "repeat_count",
    "min_support_strength",
    "provider_retries",
    "selection_policy",
    "temporal_partition_policy",
)


@dataclass(frozen=True)
class Location:
    path: Path
    offset: int
    length: int


def required_string(value: Any, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{field} must be a nonblank string")
    return value


def ranking_signature(record: dict[str, Any], require_luna: bool = False) -> str:
    diagnostics = record.get("benchmark_diagnostics")
    if not isinstance(diagnostics, dict):
        raise ValueError("ranked fragment has no benchmark diagnostics")
    semantic = (
        diagnostics.get("semantic_projection")
        if isinstance(diagnostics, dict)
        else None
    )
    value: dict[str, Any] = {}
    if isinstance(semantic, dict):
        missing = [field for field in SIGNATURE_FIELDS if field not in semantic]
        if missing:
            raise ValueError(f"semantic projection signature is missing {missing!r}")
        value["semantic"] = {field: semantic[field] for field in SIGNATURE_FIELDS}
    elif not require_luna:
        raise ValueError("ranked fragment has no semantic projection diagnostics")
    if require_luna:
        luna = diagnostics.get("luna_candidate_reranker")
        if not isinstance(luna, dict):
            raise ValueError("ranked fragment has no Luna reranker diagnostics")
        luna_missing = [field for field in LUNA_SIGNATURE_FIELDS if field not in luna]
        if luna_missing:
            raise ValueError(f"Luna reranker signature is missing {luna_missing!r}")
        value["luna"] = {field: luna[field] for field in LUNA_SIGNATURE_FIELDS}
        if not isinstance(semantic, dict):
            value["base_ranking_revision"] = required_string(
                luna.get("base_ranking_revision"), "base_ranking_revision"
            )
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def index_fragments(
    fragment_paths: Sequence[Path],
    *,
    require_luna: bool = False,
) -> tuple[dict[str, Location], str]:
    if not fragment_paths:
        raise ValueError("at least one fragment is required")
    locations: dict[str, Location] = {}
    expected_signature: str | None = None
    for path in fragment_paths:
        with path.open("rb") as stream:
            line_number = 0
            while True:
                offset = stream.tell()
                line = stream.readline()
                if not line:
                    break
                line_number += 1
                if not line.strip():
                    continue
                record = json.loads(line)
                request_key = required_string(record.get("question_id"), "question_id")
                if request_key in locations:
                    raise ValueError(f"fragments repeat question ID {request_key!r}")
                signature = ranking_signature(record, require_luna=require_luna)
                if expected_signature is None:
                    expected_signature = signature
                elif signature != expected_signature:
                    raise ValueError(
                        f"fragment policy mismatch at {path}:{line_number}"
                    )
                locations[request_key] = Location(path, offset, len(line))
    if expected_signature is None:
        raise ValueError("ranked fragments contain no records")
    return locations, expected_signature


def source_order(path: Path) -> list[str]:
    order: list[str] = []
    seen: set[str] = set()
    with path.open("rb") as stream:
        for line_number, line in enumerate(stream, start=1):
            if not line.strip():
                continue
            record = json.loads(line)
            request_key = required_string(record.get("question_id"), "question_id")
            if request_key in seen:
                raise ValueError(
                    f"source order repeats question ID {request_key!r} at line {line_number}"
                )
            seen.add(request_key)
            order.append(request_key)
    if not order:
        raise ValueError("source order contains no records")
    return order


def copy_location(location: Location, handles: dict[Path, BinaryIO], output: BinaryIO) -> None:
    handle = handles.get(location.path)
    if handle is None:
        handle = location.path.open("rb")
        handles[location.path] = handle
    handle.seek(location.offset)
    line = handle.read(location.length)
    if len(line) != location.length or not line.endswith(b"\n"):
        raise ValueError("ranked fragment changed after indexing")
    output.write(line)


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1_048_576), b""):
            digest.update(chunk)
    return digest.hexdigest()


def merge(
    source_path: Path,
    fragment_paths: Sequence[Path],
    output_path: Path,
    *,
    require_luna: bool = False,
) -> tuple[int, str]:
    resolved_output = output_path.resolve()
    inputs = {source_path.resolve(), *(path.resolve() for path in fragment_paths)}
    if resolved_output in inputs:
        raise ValueError("output must differ from source and fragments")
    if output_path.exists():
        raise ValueError("output already exists")
    locations, _signature = index_fragments(
        fragment_paths, require_luna=require_luna
    )
    order = source_order(source_path)
    missing = [request_key for request_key in order if request_key not in locations]
    extra = sorted(set(locations) - set(order))
    if missing or extra:
        raise ValueError(
            f"fragment coverage mismatch: {len(missing)} missing, {len(extra)} extra"
        )

    output_path.parent.mkdir(parents=True, exist_ok=True)
    temporary_path: Path | None = None
    handles: dict[Path, BinaryIO] = {}
    try:
        with tempfile.NamedTemporaryFile(
            mode="w+b",
            prefix=f".{output_path.name}.",
            suffix=".tmp",
            dir=output_path.parent,
            delete=False,
        ) as output:
            temporary_path = Path(output.name)
            for request_key in order:
                copy_location(locations[request_key], handles, output)
            output.flush()
            os.fsync(output.fileno())
        os.replace(temporary_path, output_path)
        temporary_path = None
    finally:
        for handle in handles.values():
            handle.close()
        if temporary_path is not None:
            temporary_path.unlink(missing_ok=True)
    return len(order), file_sha256(output_path)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-order", type=Path, required=True)
    parser.add_argument("--fragment", type=Path, action="append", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--require-luna-signature", action="store_true")
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        count, digest = merge(
            args.source_order,
            args.fragment,
            args.output,
            require_luna=args.require_luna_signature,
        )
        print(f"merged records: {count}")
        print(f"sha256: {digest}")
        return 0
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"error: {error}")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
