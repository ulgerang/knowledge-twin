#!/usr/bin/env python3
"""Label-blind semantic-memory projection experiment for LongMemEval.

This module is deliberately separated from metric calculation. Ranking accepts
only :class:`RetrievalInput`, which cannot contain answers, evidence labels,
question types, abstention flags, or turn-level ``has_answer`` annotations.
The SQLite cache is an experiment checkpoint, not runtime or canonical
Knowledge Twin storage.
"""

from __future__ import annotations

import argparse
from array import array
import calendar
from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone
import hashlib
import json
import math
from pathlib import Path
import re
import sqlite3
import sys
import time
from typing import Any, Iterable, Protocol, Sequence


PROJECTOR_VERSION = "longmemeval-memory-units-v2"
AGGREGATION_POLICY = "entity-max-unit-v1"
FUSION_POLICY = "weighted-rrf-v1"
DEFAULT_UNIT_KINDS = ("personal_sentence",)
PERSONAL_REFERENCE = re.compile(
    r"\b(?:i|i'm|i've|i'd|i'll|me|my|mine|we|we're|we've|we'd|we'll|us|our|ours)\b",
    re.IGNORECASE,
)
SENTENCE_BOUNDARY = re.compile(r"(?<=[.!?])(?:[\"”’']*)\s+|\n+")
NUMBER_WORDS = {
    "one": 1,
    "two": 2,
    "three": 3,
    "four": 4,
    "five": 5,
    "six": 6,
    "seven": 7,
    "eight": 8,
    "nine": 9,
    "ten": 10,
    "eleven": 11,
    "twelve": 12,
}


@dataclass(frozen=True)
class Turn:
    role: str
    content: str


@dataclass(frozen=True)
class Session:
    """One opaque candidate identity and its projection-safe source fields."""

    session_id: str
    occurred_at: str
    turns: tuple[Turn, ...]


@dataclass(frozen=True)
class RetrievalInput:
    """The complete and exclusive input boundary for ranking."""

    request_key: str
    question: str
    question_date: str
    sessions: tuple[Session, ...]
    lexical_rank: tuple[str, ...]


@dataclass(frozen=True)
class MemoryUnit:
    unit_id: str
    session_id: str
    occurred_at: str
    kind: str
    ordinal: int
    text: str
    input_digest: str


@dataclass(frozen=True)
class RankDiagnostics:
    unit_count: int
    cache_hits: int
    cache_misses: int
    projection_elapsed_ms: float
    query_elapsed_ms: float
    semantic_candidate_count: int | None
    semantic_candidate_sessions: int
    temporal_policy: str | None
    temporal_start: str | None
    temporal_end: str | None


@dataclass(frozen=True)
class TemporalRange:
    start: date
    end: date
    policy: str


class EmbeddingProvider(Protocol):
    """Replaceable local model boundary used by the comparison gate."""

    model_revision: str

    def embed_documents(self, texts: Sequence[str]) -> Sequence[Sequence[float]]: ...

    def embed_query(self, text: str) -> Sequence[float]: ...


def required_string(value: Any, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{field} must be a nonblank string")
    return value


def retrieval_input(record: dict[str, Any]) -> RetrievalInput:
    """Copy only fields permitted to influence projection and ranking."""
    request_key = required_string(record.get("question_id"), "question_id")
    question = required_string(record.get("question"), "question")
    question_date = required_string(record.get("question_date"), "question_date")
    ids = record.get("haystack_session_ids")
    dates = record.get("haystack_dates")
    bodies = record.get("haystack_sessions")
    if not isinstance(ids, list) or not isinstance(dates, list) or not isinstance(bodies, list):
        raise ValueError("haystack session IDs, dates, and bodies must be lists")
    if not (len(ids) == len(dates) == len(bodies)):
        raise ValueError("haystack session IDs, dates, and bodies differ in length")

    sessions: list[Session] = []
    for position, (session_id, occurred_at, body) in enumerate(zip(ids, dates, bodies)):
        required_string(session_id, f"haystack_session_ids[{position}]")
        required_string(occurred_at, f"haystack_dates[{position}]")
        if not isinstance(body, list) or not body:
            raise ValueError(f"haystack_sessions[{position}] must be a nonempty list")
        turns: list[Turn] = []
        for turn_position, raw_turn in enumerate(body):
            if not isinstance(raw_turn, dict):
                raise ValueError(
                    f"haystack_sessions[{position}][{turn_position}] must be an object"
                )
            role = raw_turn.get("role")
            content = raw_turn.get("content")
            if role not in {"user", "assistant"} or not isinstance(content, str):
                raise ValueError(
                    f"haystack_sessions[{position}][{turn_position}] has invalid role/content"
                )
            # No other turn field crosses this boundary; notably has_answer does not.
            turns.append(Turn(role=role, content=content))
        sessions.append(
            Session(
                session_id=session_id,
                occurred_at=occurred_at,
                turns=tuple(turns),
            )
        )

    lexical_items = record.get("retrieval_results", {}).get("ranked_items", [])
    lexical_rank: list[str] = []
    if isinstance(lexical_items, list):
        allowed = {session.session_id for session in sessions}
        seen: set[str] = set()
        for item in lexical_items:
            corpus_id = item.get("corpus_id") if isinstance(item, dict) else None
            if isinstance(corpus_id, str) and corpus_id in allowed and corpus_id not in seen:
                lexical_rank.append(corpus_id)
                seen.add(corpus_id)
    return RetrievalInput(
        request_key=request_key,
        question=question,
        question_date=question_date,
        sessions=tuple(sessions),
        lexical_rank=tuple(lexical_rank),
    )


def digest_text(value: str) -> str:
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


def opaque_tie_key(value: str) -> bytes:
    """Do not let benchmark-looking corpus-ID prefixes affect equal scores."""
    return hashlib.sha256(value.encode("utf-8")).digest()


def parsed_date(value: str) -> date:
    try:
        return datetime.strptime(value, "%Y/%m/%d (%a) %H:%M").date()
    except ValueError as error:
        raise ValueError(f"unsupported LongMemEval date {value!r}") from error


def month_range(year: int, month: int) -> tuple[date, date]:
    return date(year, month, 1), date(year, month, calendar.monthrange(year, month)[1])


def shifted_month(value: date, offset: int) -> tuple[int, int]:
    absolute = value.year * 12 + value.month - 1 + offset
    return absolute // 12, absolute % 12 + 1


def infer_temporal_range(question: str, question_date: str) -> TemporalRange | None:
    """Resolve explicit calendar references without model or benchmark labels."""
    query_date = parsed_date(question_date)
    lowered = question.lower()
    number_pattern = r"(\d+|" + "|".join(NUMBER_WORDS) + r")"
    match = re.search(rf"\b{number_pattern}\s+days?\s+ago\b", lowered)
    if match:
        count = int(match.group(1)) if match.group(1).isdigit() else NUMBER_WORDS[match.group(1)]
        value = query_date - timedelta(days=count)
        return TemporalRange(value, value, "relative-days-ago-v1")
    match = re.search(rf"\b{number_pattern}\s+months?\s+ago\b", lowered)
    if match:
        count = int(match.group(1)) if match.group(1).isdigit() else NUMBER_WORDS[match.group(1)]
        year, month = shifted_month(query_date, -count)
        start, end = month_range(year, month)
        return TemporalRange(start, end, "relative-months-ago-v1")
    if "last week" in lowered:
        start = query_date - timedelta(days=query_date.weekday() + 7)
        return TemporalRange(start, start + timedelta(days=6), "calendar-last-week-v1")
    if "last month" in lowered:
        year, month = shifted_month(query_date, -1)
        start, end = month_range(year, month)
        return TemporalRange(start, end, "calendar-last-month-v1")
    if "this month" in lowered:
        start, _end = month_range(query_date.year, query_date.month)
        return TemporalRange(start, query_date, "calendar-this-month-v1")
    if "last year" in lowered:
        return TemporalRange(
            date(query_date.year - 1, 1, 1),
            date(query_date.year - 1, 12, 31),
            "calendar-last-year-v1",
        )
    if "this year" in lowered:
        return TemporalRange(
            date(query_date.year, 1, 1), query_date, "calendar-this-year-v1"
        )
    if re.search(r"\byesterday\b", lowered):
        value = query_date - timedelta(days=1)
        return TemporalRange(value, value, "calendar-yesterday-v1")

    month_names = {name.lower(): number for number, name in enumerate(calendar.month_name) if name}
    match = re.search(
        r"\b(?:in|during|on|first|last)\s+(" + "|".join(month_names) + r")\b",
        lowered,
    )
    if match:
        month = month_names[match.group(1)]
        year = query_date.year if month <= query_date.month else query_date.year - 1
        start, end = month_range(year, month)
        return TemporalRange(start, end, "calendar-named-month-v1")

    weekday_names = {name.lower(): number for number, name in enumerate(calendar.day_name)}
    match = re.search(
        r"\blast\s+(" + "|".join(weekday_names) + r")\b", lowered
    )
    if match:
        target = weekday_names[match.group(1)]
        days_back = (query_date.weekday() - target) % 7 or 7
        value = query_date - timedelta(days=days_back)
        return TemporalRange(value, value, "calendar-last-weekday-v1")
    return None


def apply_temporal_partition(
    request: RetrievalInput, ranked: Sequence[str]
) -> tuple[list[str], TemporalRange | None]:
    temporal_range = infer_temporal_range(request.question, request.question_date)
    if temporal_range is None:
        return list(ranked), None
    session_dates = {
        session.session_id: parsed_date(session.occurred_at) for session in request.sessions
    }
    inside = [
        session_id
        for session_id in ranked
        if temporal_range.start <= session_dates[session_id] <= temporal_range.end
    ]
    inside_set = set(inside)
    outside = [session_id for session_id in ranked if session_id not in inside_set]
    return inside + outside, temporal_range


def bounded_chunks(text: str, max_chars: int) -> list[str]:
    """Create deterministic, whitespace-bounded chunks without a tokenizer."""
    normalized = " ".join(text.split())
    if not normalized:
        return []
    chunks: list[str] = []
    remaining = normalized
    while len(remaining) > max_chars:
        boundary = remaining.rfind(" ", 0, max_chars + 1)
        if boundary < max_chars // 2:
            boundary = max_chars
        chunks.append(remaining[:boundary].strip())
        remaining = remaining[boundary:].strip()
    if remaining:
        chunks.append(remaining)
    return chunks


def personal_sentences(session: Session) -> list[str]:
    facts: list[str] = []
    for turn in session.turns:
        if turn.role != "user":
            continue
        for sentence in SENTENCE_BOUNDARY.split(turn.content):
            normalized = " ".join(sentence.split())
            if normalized and PERSONAL_REFERENCE.search(normalized):
                facts.append(normalized)
    return facts


def unit_texts(session: Session, kind: str, max_chars: int) -> list[str]:
    if kind == "personal_sentence":
        facts = personal_sentences(session)
        if not facts:
            facts = [turn.content for turn in session.turns if turn.role == "user"]
        return [chunk for fact in facts for chunk in bounded_chunks(fact, max_chars)]
    if kind == "user_turn":
        return [
            chunk
            for turn in session.turns
            if turn.role == "user"
            for chunk in bounded_chunks(turn.content, max_chars)
        ]
    if kind == "assistant_turn":
        return [
            chunk
            for turn in session.turns
            if turn.role == "assistant"
            for chunk in bounded_chunks(turn.content, max_chars)
        ]
    if kind == "adjacent_turn":
        windows: list[str] = []
        for index, turn in enumerate(session.turns):
            if turn.role != "user":
                continue
            text = f"user: {turn.content}"
            if index + 1 < len(session.turns) and session.turns[index + 1].role == "assistant":
                text += f"\nassistant: {session.turns[index + 1].content}"
            windows.extend(bounded_chunks(text, max_chars))
        return windows
    if kind == "session_user":
        text = "\n".join(
            f"user: {turn.content}" for turn in session.turns if turn.role == "user"
        )
        return bounded_chunks(text, max_chars)
    raise ValueError(f"unsupported memory unit kind {kind!r}")


def project_units(
    request: RetrievalInput,
    unit_kinds: Sequence[str] = DEFAULT_UNIT_KINDS,
    max_chars: int = 900,
    allowed_session_ids: set[str] | None = None,
) -> list[MemoryUnit]:
    if max_chars < 128:
        raise ValueError("max_chars must be at least 128")
    units: list[MemoryUnit] = []
    for session in request.sessions:
        if allowed_session_ids is not None and session.session_id not in allowed_session_ids:
            continue
        for kind in unit_kinds:
            for ordinal, text in enumerate(unit_texts(session, kind, max_chars)):
                input_digest = digest_text(text)
                identity = "\x1f".join(
                    (
                        PROJECTOR_VERSION,
                        session.session_id,
                        session.occurred_at,
                        kind,
                        str(ordinal),
                        input_digest,
                    )
                )
                units.append(
                    MemoryUnit(
                        unit_id=digest_text(identity),
                        session_id=session.session_id,
                        occurred_at=session.occurred_at,
                        kind=kind,
                        ordinal=ordinal,
                        text=text,
                        input_digest=input_digest,
                    )
                )
    return units


def normalize(vector: Sequence[float]) -> tuple[float, ...]:
    values = tuple(float(value) for value in vector)
    norm = math.sqrt(sum(value * value for value in values))
    if not values or not math.isfinite(norm) or norm <= 0:
        raise ValueError("embedding must have a finite, nonzero norm")
    return tuple(value / norm for value in values)


class EmbeddingCache:
    """Resumable local comparison cache keyed by exact model and input digest."""

    def __init__(self, path: Path) -> None:
        self.path = path
        path.parent.mkdir(parents=True, exist_ok=True)
        self.connection = sqlite3.connect(path)
        self.connection.execute("PRAGMA journal_mode=WAL")
        self.connection.execute(
            """
            CREATE TABLE IF NOT EXISTS embedding_cache (
                model_revision TEXT NOT NULL,
                purpose TEXT NOT NULL,
                input_digest TEXT NOT NULL,
                dimension INTEGER NOT NULL,
                vector BLOB NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (model_revision, purpose, input_digest)
            )
            """
        )
        self.connection.commit()

    def close(self) -> None:
        self.connection.close()

    def get(self, model_revision: str, purpose: str, input_digest: str) -> tuple[float, ...] | None:
        row = self.connection.execute(
            """
            SELECT dimension, vector
            FROM embedding_cache
            WHERE model_revision = ? AND purpose = ? AND input_digest = ?
            """,
            (model_revision, purpose, input_digest),
        ).fetchone()
        if row is None:
            return None
        dimension, blob = row
        values = array("f")
        values.frombytes(blob)
        if len(values) != dimension:
            raise ValueError("cached embedding dimension does not match its vector")
        return tuple(values)

    def put(
        self,
        model_revision: str,
        purpose: str,
        input_digest: str,
        vector: Sequence[float],
    ) -> None:
        normalized = normalize(vector)
        values = array("f", normalized)
        self.connection.execute(
            """
            INSERT INTO embedding_cache (
                model_revision, purpose, input_digest, dimension, vector, created_at
            ) VALUES (?, ?, ?, ?, ?, ?)
            ON CONFLICT (model_revision, purpose, input_digest) DO NOTHING
            """,
            (
                model_revision,
                purpose,
                input_digest,
                len(values),
                values.tobytes(),
                datetime.now(timezone.utc).isoformat(),
            ),
        )

    def commit(self) -> None:
        self.connection.commit()


class FastEmbedProvider:
    """Lazy FastEmbed adapter so normal repository tests need no ML packages."""

    def __init__(
        self,
        model_name: str,
        model_revision: str,
        cache_dir: Path,
        batch_size: int,
        threads: int | None,
    ) -> None:
        try:
            from fastembed import TextEmbedding
        except ImportError as error:
            raise RuntimeError(
                "FastEmbed is optional; install fastembed in an experiment environment"
            ) from error
        self.model_revision = model_revision
        self.batch_size = batch_size
        self.model = TextEmbedding(
            model_name=model_name,
            cache_dir=str(cache_dir),
            threads=threads,
        )

    def embed_documents(self, texts: Sequence[str]) -> Sequence[Sequence[float]]:
        return list(self.model.embed(texts, batch_size=self.batch_size))

    def embed_query(self, text: str) -> Sequence[float]:
        return next(iter(self.model.query_embed(text)))


def cached_vectors(
    cache: EmbeddingCache,
    provider: EmbeddingProvider,
    purpose: str,
    texts: Sequence[str],
    batch_size: int,
) -> tuple[list[tuple[float, ...]], int, int]:
    vectors: list[tuple[float, ...] | None] = [None] * len(texts)
    missing_by_digest: dict[str, tuple[str, list[int]]] = {}
    hits = 0
    for position, text in enumerate(texts):
        input_digest = digest_text(text)
        cached = cache.get(provider.model_revision, purpose, input_digest)
        if cached is not None:
            vectors[position] = cached
            hits += 1
        else:
            existing = missing_by_digest.get(input_digest)
            if existing is None:
                missing_by_digest[input_digest] = (text, [position])
            else:
                existing[1].append(position)

    missing = list(missing_by_digest.items())
    for start in range(0, len(missing), batch_size):
        batch = missing[start : start + batch_size]
        batch_texts = [item[1][0] for item in batch]
        if purpose == "query":
            embedded = [provider.embed_query(text) for text in batch_texts]
        else:
            embedded = provider.embed_documents(batch_texts)
        if len(embedded) != len(batch):
            raise ValueError("embedding provider returned the wrong vector count")
        for (input_digest, (_text, positions)), vector in zip(batch, embedded):
            normalized = normalize(vector)
            cache.put(provider.model_revision, purpose, input_digest, normalized)
            for position in positions:
                vectors[position] = normalized
        cache.commit()

    if any(vector is None for vector in vectors):
        raise AssertionError("every requested embedding must be populated")
    return [vector for vector in vectors if vector is not None], hits, len(missing)


def weighted_rrf(
    candidate_ids: Sequence[str],
    lanes: Sequence[tuple[Sequence[str], float]],
    rank_constant: int = 60,
) -> list[str]:
    scores = {candidate_id: 0.0 for candidate_id in candidate_ids}
    for order, weight in lanes:
        for rank, candidate_id in enumerate(order, start=1):
            if candidate_id in scores:
                scores[candidate_id] += weight / (rank_constant + rank)
    return sorted(candidate_ids, key=lambda item: (-scores[item], opaque_tie_key(item)))


def rank_question(
    request: RetrievalInput,
    provider: EmbeddingProvider,
    cache: EmbeddingCache,
    unit_kinds: Sequence[str] = DEFAULT_UNIT_KINDS,
    max_chars: int = 900,
    embed_batch_size: int = 64,
    lexical_weight: float = 0.1,
    semantic_weight: float = 1.0,
    temporal_session_rerank: bool = False,
    semantic_candidate_count: int | None = None,
) -> tuple[list[str], list[MemoryUnit], RankDiagnostics]:
    projection_started = time.perf_counter()
    if semantic_candidate_count is not None and semantic_candidate_count < 1:
        raise ValueError("semantic_candidate_count must be positive")
    selected_ids = (
        set(request.lexical_rank[:semantic_candidate_count])
        if semantic_candidate_count is not None
        else None
    )
    if selected_ids == set():
        selected_ids = None
    units = project_units(
        request,
        unit_kinds=unit_kinds,
        max_chars=max_chars,
        allowed_session_ids=selected_ids,
    )
    if not units:
        raise ValueError("projection produced no memory units")
    projection_elapsed_ms = (time.perf_counter() - projection_started) * 1_000

    query_started = time.perf_counter()
    query_vectors, query_hits, query_misses = cached_vectors(
        cache, provider, "query", [request.question], 1
    )
    document_vectors, document_hits, document_misses = cached_vectors(
        cache,
        provider,
        "document",
        [unit.text for unit in units],
        embed_batch_size,
    )
    query_vector = query_vectors[0]
    semantic_session_ids = {unit.session_id for unit in units}
    entity_scores = {session_id: -math.inf for session_id in semantic_session_ids}
    for unit, vector in zip(units, document_vectors):
        if len(vector) != len(query_vector):
            raise ValueError("query and document embedding dimensions differ")
        score = sum(left * right for left, right in zip(query_vector, vector))
        entity_scores[unit.session_id] = max(entity_scores[unit.session_id], score)
    semantic_rank = sorted(
        entity_scores,
        key=lambda item: (-entity_scores[item], opaque_tie_key(item)),
    )
    candidate_ids = [session.session_id for session in request.sessions]
    ranked = weighted_rrf(
        candidate_ids,
        (
            (request.lexical_rank, lexical_weight),
            (semantic_rank, semantic_weight),
        ),
    )
    if temporal_session_rerank:
        ranked, temporal_range = apply_temporal_partition(request, ranked)
    else:
        temporal_range = None
    query_elapsed_ms = (time.perf_counter() - query_started) * 1_000
    return (
        ranked,
        units,
        RankDiagnostics(
            unit_count=len(units),
            cache_hits=query_hits + document_hits,
            cache_misses=query_misses + document_misses,
            projection_elapsed_ms=projection_elapsed_ms,
            query_elapsed_ms=query_elapsed_ms,
            semantic_candidate_count=semantic_candidate_count,
            semantic_candidate_sessions=len(semantic_session_ids),
            temporal_policy=temporal_range.policy if temporal_range else None,
            temporal_start=temporal_range.start.isoformat() if temporal_range else None,
            temporal_end=temporal_range.end.isoformat() if temporal_range else None,
        ),
    )


def dcg(relevances: Sequence[int], cutoff: int) -> float:
    return sum(
        relevance / (1.0 if position == 0 else math.log2(position + 1))
        for position, relevance in enumerate(relevances[:cutoff])
    )


def retrieval_metrics(ranked: Sequence[str], expected: Sequence[str]) -> dict[str, float]:
    correct = set(expected)
    relevances = [1 if item in correct else 0 for item in ranked]
    ideal = sorted(relevances, reverse=True)
    metrics: dict[str, float] = {}
    for cutoff in (1, 3, 5, 10, 30, 50):
        recalled = set(ranked[:cutoff])
        metrics[f"recall_any@{cutoff}"] = float(bool(correct & recalled))
        metrics[f"recall_all@{cutoff}"] = float(correct.issubset(recalled))
        ideal_score = dcg(ideal, cutoff)
        metrics[f"ndcg_any@{cutoff}"] = (
            dcg(relevances, cutoff) / ideal_score if ideal_score else 0.0
        )
    return metrics


def ranked_record(
    source: dict[str, Any],
    request: RetrievalInput,
    ranked: Sequence[str],
    units: Sequence[MemoryUnit],
    diagnostics: RankDiagnostics,
    *,
    model_revision: str,
    unit_kinds: Sequence[str],
    max_chars: int,
    source_watermark: str,
    lexical_weight: float,
    semantic_weight: float,
    top_k: int,
) -> dict[str, Any]:
    """Attach labels only after ranking, solely for compatible output/metrics."""
    by_id: dict[str, Session] = {}
    for session in request.sessions:
        by_id.setdefault(session.session_id, session)
    selected = [item for item in ranked if item in by_id][:top_k]
    ranked_items = [
        {
            "corpus_id": session_id,
            "text": "\n\n".join(
                f"[{turn.role}]\n{turn.content}" for turn in by_id[session_id].turns
            ),
            "timestamp": by_id[session_id].occurred_at,
        }
        for session_id in selected
    ]
    expected = source.get("answer_session_ids")
    if not isinstance(expected, list):
        raise ValueError("answer_session_ids must be a list during metric calculation")
    result = dict(source)
    result["retrieval_results"] = {
        "query": request.question,
        "ranked_items": ranked_items,
        "metrics": {"session": retrieval_metrics(selected, expected), "turn": {}},
    }
    previous_diagnostics = source.get("benchmark_diagnostics")
    result["benchmark_diagnostics"] = {
        "lexical": previous_diagnostics if isinstance(previous_diagnostics, dict) else {},
        "semantic_projection": {
            "projector_version": PROJECTOR_VERSION,
            "model_revision": model_revision,
            "unit_kinds": list(unit_kinds),
            "max_chars": max_chars,
            "aggregation_policy": AGGREGATION_POLICY,
            "fusion_policy": FUSION_POLICY,
            "lexical_weight": lexical_weight,
            "semantic_weight": semantic_weight,
            "source_watermark": source_watermark,
            "semantic_candidate_count": diagnostics.semantic_candidate_count,
            "semantic_candidate_sessions": diagnostics.semantic_candidate_sessions,
            "unit_count": diagnostics.unit_count,
            "unit_digest": digest_text("\n".join(unit.unit_id for unit in units)),
            "cache_hits": diagnostics.cache_hits,
            "cache_misses": diagnostics.cache_misses,
            "projection_elapsed_ms": round(diagnostics.projection_elapsed_ms, 3),
            "query_elapsed_ms": round(diagnostics.query_elapsed_ms, 3),
            "temporal_policy": diagnostics.temporal_policy,
            "temporal_start": diagnostics.temporal_start,
            "temporal_end": diagnostics.temporal_end,
        },
    }
    return result


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1_048_576), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True, help="Lexical JSONL baseline")
    parser.add_argument("--output", type=Path, required=True, help="Semantic JSONL output")
    parser.add_argument("--cache", type=Path, required=True, help="Disposable embedding cache")
    parser.add_argument("--model", default="sentence-transformers/all-MiniLM-L6-v2")
    parser.add_argument("--model-revision", required=True)
    parser.add_argument("--model-cache", type=Path, required=True)
    parser.add_argument("--unit-kind", action="append", choices=(
        "personal_sentence", "user_turn", "assistant_turn", "adjacent_turn", "session_user"
    ))
    parser.add_argument("--max-chars", type=int, default=900)
    parser.add_argument("--embed-batch-size", type=int, default=64)
    parser.add_argument("--threads", type=int)
    parser.add_argument("--lexical-weight", type=float, default=0.1)
    parser.add_argument("--semantic-weight", type=float, default=1.0)
    parser.add_argument(
        "--semantic-candidate-count",
        type=int,
        help="Embed only the first N PostgreSQL-eligible lexical candidates",
    )
    parser.add_argument(
        "--temporal-session-rerank",
        action="store_true",
        help="Experimental explicit-date partition using session occurrence dates",
    )
    parser.add_argument("--top-k", type=int, default=50)
    parser.add_argument("--limit", type=int)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--question-id", action="append")
    parser.add_argument("--resume", action="store_true")
    args = parser.parse_args()
    if args.input.resolve() == args.output.resolve():
        parser.error("input and output must differ")
    if args.max_chars < 128:
        parser.error("--max-chars must be at least 128")
    if args.embed_batch_size < 1:
        parser.error("--embed-batch-size must be positive")
    if args.limit is not None and args.limit < 1:
        parser.error("--limit must be positive")
    if args.offset < 0:
        parser.error("--offset must not be negative")
    if not 1 <= args.top_k <= 1_000:
        parser.error("--top-k must be between 1 and 1000")
    if args.lexical_weight < 0 or args.semantic_weight <= 0:
        parser.error("fusion weights require lexical >= 0 and semantic > 0")
    if args.semantic_candidate_count is not None and not 1 <= args.semantic_candidate_count <= 1_000:
        parser.error("--semantic-candidate-count must be between 1 and 1000")
    return args


def load_completed(path: Path) -> set[str]:
    completed: set[str] = set()
    if not path.exists():
        return completed
    with path.open(encoding="utf-8") as stream:
        for line_number, line in enumerate(stream, start=1):
            if not line.strip():
                continue
            record = json.loads(line)
            question_id = required_string(record.get("question_id"), "question_id")
            if question_id in completed:
                raise ValueError(f"output repeats {question_id!r} at line {line_number}")
            completed.add(question_id)
    return completed


def print_summary(metrics: Sequence[dict[str, float]]) -> None:
    print(f"retrieval aggregate questions (excluding _abs): {len(metrics)}")
    if not metrics:
        return
    for name in ("recall_all@5", "ndcg_any@5", "recall_all@10", "ndcg_any@10"):
        print(f"{name}: {sum(item[name] for item in metrics) / len(metrics):.4f}")


def main() -> int:
    args = parse_args()
    unit_kinds = tuple(args.unit_kind or DEFAULT_UNIT_KINDS)
    selected_ids = set(args.question_id or ())
    source_watermark = f"sha256:{file_sha256(args.input)}"
    provider: FastEmbedProvider | None = None
    cache: EmbeddingCache | None = None
    try:
        completed = load_completed(args.output) if args.resume else set()
        args.output.parent.mkdir(parents=True, exist_ok=True)
        cache = EmbeddingCache(args.cache)
        provider = FastEmbedProvider(
            args.model,
            args.model_revision,
            args.model_cache,
            args.embed_batch_size,
            args.threads,
        )
        metrics: list[dict[str, float]] = []
        emitted = 0
        mode = "a" if args.resume else "w"
        with args.input.open(encoding="utf-8") as source, args.output.open(
            mode, encoding="utf-8"
        ) as output:
            for line_number, line in enumerate(source, start=1):
                if not line.strip():
                    continue
                if line_number <= args.offset:
                    continue
                record = json.loads(line)
                request = retrieval_input(record)
                if selected_ids and request.request_key not in selected_ids:
                    continue
                if request.request_key in completed:
                    continue
                ranked, units, diagnostics = rank_question(
                    request,
                    provider,
                    cache,
                    unit_kinds=unit_kinds,
                    max_chars=args.max_chars,
                    embed_batch_size=args.embed_batch_size,
                    lexical_weight=args.lexical_weight,
                    semantic_weight=args.semantic_weight,
                    temporal_session_rerank=args.temporal_session_rerank,
                    semantic_candidate_count=args.semantic_candidate_count,
                )
                result = ranked_record(
                    record,
                    request,
                    ranked,
                    units,
                    diagnostics,
                    model_revision=args.model_revision,
                    unit_kinds=unit_kinds,
                    max_chars=args.max_chars,
                    source_watermark=source_watermark,
                    lexical_weight=args.lexical_weight,
                    semantic_weight=args.semantic_weight,
                    top_k=args.top_k,
                )
                print(json.dumps(result, ensure_ascii=False), file=output, flush=True)
                if not request.request_key.endswith("_abs"):
                    metrics.append(result["retrieval_results"]["metrics"]["session"])
                completed.add(request.request_key)
                emitted += 1
                print(
                    f"[{emitted} appended] {request.request_key}: "
                    f"{diagnostics.unit_count} units, "
                    f"{diagnostics.cache_misses} cache misses",
                    file=sys.stderr,
                    flush=True,
                )
                if args.limit is not None and emitted >= args.limit:
                    break
        if selected_ids - completed:
            raise ValueError(f"question IDs not found: {sorted(selected_ids - completed)!r}")
        print_summary(metrics)
        return 0
    except (OSError, ValueError, RuntimeError, json.JSONDecodeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    finally:
        if cache is not None:
            cache.close()


if __name__ == "__main__":
    raise SystemExit(main())
