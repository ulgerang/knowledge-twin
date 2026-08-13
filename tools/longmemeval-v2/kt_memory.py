#!/usr/bin/env python3
"""Knowledge Twin memory backend for the LongMemEval-V2 benchmark harness.

This module implements the official LongMemEval-V2 ``Memory`` ABC so the
benchmark's evaluation harness can index web-agent trajectories through the
Knowledge Twin PostgreSQL public API and retrieve matched state slices as
memory context.

It is deliberately a retrieval-only adapter: trajectory text (AXTree,
thoughts, actions, URL) is appended as immutable events and queried via FTS.
Gold answers, ``eval_function`` specs, and answer-session labels never cross
the ingest or query boundary.  The FTS index is a rebuildable projection;
PostgreSQL remains the only canonical authority.

Harness compatibility
---------------------
The ``Memory`` ABC, ``MemoryContextItem``, ``MemoryConfig`` types and the
``register_memory`` decorator mirror the official
``memory_modules/memory.py`` interface contract (insert/query +
@register_memory).  When running under the official V2 harness, ``run_v2.py``
imports this module after the official ``memory_modules`` package and registers
``KnowledgeTwinMemory`` into the shared ``MEMORY_TYPES`` registry so the
harness's ``build_memory`` call resolves it.  Standalone use (tests, smoke
runs) works without the heavy ``agents``/``transformers`` dependencies that the
official RAG/codex backends pull in.
"""

from __future__ import annotations

import json
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid
from abc import ABC, abstractmethod
from copy import deepcopy
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Literal, TypedDict

# ---------------------------------------------------------------------------
# Memory interface contract (mirrors official memory_modules/memory.py)
# ---------------------------------------------------------------------------

class MemoryConfig(TypedDict):
    memory_type: str
    memory_params: dict[str, object]


class MemoryContextItem(TypedDict):
    type: Literal["text", "image"]
    value: str


def require(condition: bool, message: str) -> None:
    """Raise a runtime error when a required condition is not met."""
    if not condition:
        raise RuntimeError(message)


class Memory(ABC):
    """Base interface for memory backends used by the evaluation harness.

    This mirrors the official LongMemEval-V2 ``Memory`` ABC.  Concrete
    backends override ``insert`` and ``query``.
    """

    memory_type: str = ""

    def __init__(self, memory_params: dict[str, object]) -> None:
        self.memory_params = dict(memory_params)
        self._query_context_local = threading.local()

    @property
    def memory_config(self) -> MemoryConfig:
        return {"memory_type": self.memory_type, "memory_params": self.memory_params}

    @abstractmethod
    def insert(self, trajectory: dict[str, object]) -> None:
        raise NotImplementedError

    @abstractmethod
    def query(
        self,
        query: str,
        query_image: str | None = None,
    ) -> list[MemoryContextItem]:
        raise NotImplementedError

    def configure_runtime(self, **kwargs: object) -> None:
        return None

    def post_query_hook(
        self,
        *,
        query: str,
        query_image: str | None,
        memory_context: list[MemoryContextItem],
    ) -> dict[str, object] | None:
        return None

    @classmethod
    def reconcile_loaded_memory_config(
        cls,
        saved_config: MemoryConfig,
        requested_config: MemoryConfig | None,
    ) -> MemoryConfig:
        require(
            saved_config["memory_type"] == cls.memory_type,
            f"Saved memory type {saved_config['memory_type']} != {cls.memory_type}",
        )
        if requested_config is None:
            return deepcopy(saved_config)
        require(requested_config["memory_type"] == cls.memory_type)
        require(requested_config == saved_config)
        return deepcopy(saved_config)

    def set_query_context(self, *, query_invocation_id: str) -> None:
        require(
            isinstance(query_invocation_id, str) and query_invocation_id.strip(),
            "query_invocation_id must be a non-empty string",
        )
        self._query_context_local.context = {"query_invocation_id": query_invocation_id.strip()}

    def clear_query_context(self) -> None:
        if hasattr(self._query_context_local, "context"):
            delattr(self._query_context_local, "context")

    def get_query_context(self) -> dict[str, str]:
        context = getattr(self._query_context_local, "context", None)
        if isinstance(context, dict):
            return dict(context)
        return {}

    def save_memory(self, output_dir: str | Path) -> None:
        path = Path(output_dir)
        path.mkdir(parents=True, exist_ok=True)
        (path / "memory_config.json").write_text(
            json.dumps(self.memory_config, indent=2, ensure_ascii=True) + "\n",
            encoding="utf-8",
        )
        self._save_backend(path)

    def _save_backend(self, output_dir: Path) -> None:
        return None

    def _load_backend(self, input_dir: Path) -> None:
        return None


MEMORY_TYPES: dict[str, type[Memory]] = {}


def register_memory(memory_cls: type[Memory]) -> type[Memory]:
    """Register a concrete memory class under its declared memory_type."""
    require(memory_cls.memory_type, "memory_type must be non-empty")
    MEMORY_TYPES[memory_cls.memory_type] = memory_cls
    return memory_cls


def _register_with_official_registry(memory_cls: type[Memory]) -> None:
    """Register ``memory_cls`` in the official V2 ``MEMORY_TYPES`` if present.

    When running under the official harness, ``memory_modules.memory`` is
    already imported and owns the authoritative ``MEMORY_TYPES`` dict that
    ``build_memory`` consults.  We add ourselves to that dict so the harness
    can resolve ``memory_type == "knowledge_twin"``.
    """
    official = sys.modules.get("memory_modules.memory")
    if official is not None:
        official_registry = getattr(official, "MEMORY_TYPES", None)
        if isinstance(official_registry, dict):
            official_registry[memory_cls.memory_type] = memory_cls


# --- Knowledge Twin Pack identity ----------------------------------------

PROFILE = "longmemeval.trajectory"
PACK_ID = "benchmark.longmemeval-v2"
PACK_VERSION = "0.1.0"
SOURCE_IDENTITY = "longmemeval-v2://trajectories"

# Deterministic namespace so reruns reuse the same space/scope/entity/event
# IDs and the append-only ledger stays idempotent.
ID_NAMESPACE = uuid.UUID("b1c2f4a0-9d8e-5f7a-bc6d-1e2f3a4b5c6d")

# Knowledge Twin wire format constants.
PROTOCOL_VERSION = 1
MAX_BATCH_PAYLOAD_BYTES = 15 * 1_048_576
TRANSIENT_HTTP_STATUSES = frozenset({408, 429, 503})
KERNEL_PAYLOAD_VERSION = 1

# Facet that carries the concatenated searchable text for one trajectory state.
AXTREE_FACET = "lme:axtree"

# Only reader-model image formats expected from the V2 screenshot preparation
# pipeline are eligible for image context.  The suffix check is defense in
# depth alongside canonical path containment under ``trajectories_root_dir``.
SAFE_SCREENSHOT_SUFFIXES = frozenset({".jpeg", ".jpg", ".png", ".webp"})


# --- HTTP client ----------------------------------------------------------


class ApiError(RuntimeError):
    """A bounded, user-safe Knowledge Twin API request failure."""


class ApiClient:
    """Thin urllib client with bounded retry on transient HTTP statuses."""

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


# --- Pack manifest --------------------------------------------------------


def manifest() -> dict[str, Any]:
    """Pack manifest declaring the V2 trajectory vocabulary.

    The namespace prefix ``lme:`` and profile ``longmemeval.trajectory`` keep
    this benchmark isolated from the V1 conversation adapter
    (``longmemeval.conversation``) so the two never collide in one database.
    """
    return {
        "protocol_version": PROTOCOL_VERSION,
        "pack_id": PACK_ID,
        "pack_version": PACK_VERSION,
        "kernel_range": ">=0.1.0",
        "profiles": [PROFILE],
        "namespace_prefixes": ["lme:"],
        "entity_types": ["lme:trajectory-state"],
        "event_types": [
            "space_registered",
            "scope_created",
            "entity_registered",
            "entity_state_facet_set",
        ],
        "relation_types": [],
        "state_facets": [AXTREE_FACET],
        "authority_policy": "benchmark.longmemeval-v2/source-v1",
        "query_policy": "benchmark.longmemeval-v2/fts-v1",
        "migrations": [],
    }


# --- Deterministic ID helpers --------------------------------------------


def stable_uuid(kind: str, trajectory_id: str, suffix: str = "") -> str:
    """Create a deterministic UUID so reruns are idempotent."""
    return str(uuid.uuid5(ID_NAMESPACE, f"{kind}/{trajectory_id}/{suffix}"))


def trajectory_space(trajectory_id: str) -> str:
    return stable_uuid("space", trajectory_id)


def trajectory_scope(trajectory_id: str) -> str:
    return stable_uuid("scope", trajectory_id)


def state_entity(trajectory_id: str, state_index: int) -> str:
    return stable_uuid("state", trajectory_id, str(state_index))


# --- Trajectory text construction ----------------------------------------


def state_searchable_text(state: dict[str, Any]) -> str:
    """Concatenate the searchable text fields of one trajectory state.

    The FTS search document is built by the kernel as ``facet || ' ' ||
    value::text``.  Storing all searchable content as one string value keeps
    the document coherent and lets the any-term FTS lane match across AXTree
    text, thoughts, actions, and the page URL.
    """
    url = str(state.get("url", "")).strip()
    action = str(state.get("action") or "").strip()
    thoughts = str(state.get("thoughts") or state.get("thought") or "").strip()
    text = str(state.get("text") or state.get("accessibility_tree") or "").strip()
    parts = [part for part in (url, action, thoughts, text) if part]
    return "\n".join(parts)


def state_summary(state: dict[str, Any]) -> str:
    """Human-readable summary shown to the reader model as text context."""
    url = str(state.get("url", "")).strip()
    action = str(state.get("action") or "").strip()
    thoughts = str(state.get("thoughts") or state.get("thought") or "").strip()
    text = str(state.get("text") or state.get("accessibility_tree") or "").strip()
    lines: list[str] = []
    if url:
        lines.append(f"URL: {url}")
    if action:
        lines.append(f"Action: {action}")
    if thoughts:
        lines.append(f"Thoughts: {thoughts}")
    if text:
        lines.append(text)
    return "\n".join(lines) if lines else "(empty state)"


# --- Event submission envelopes ------------------------------------------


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
            "protocol_version": PROTOCOL_VERSION,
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
                    "actor": "longmemeval-v2-benchmark-adapter",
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
                client.post("/v1/events/batch", payload(list(pending))).get("receipts", [])
            )
            pending.clear()
            pending_bytes = empty_payload_bytes

    for request in events:
        submission = request["submission"]
        submission_bytes = len(json.dumps(submission, separators=(",", ":")).encode("utf-8"))
        separator_bytes = 1 if pending else 0
        if pending and (
            len(pending) == batch_size
            or pending_bytes + separator_bytes + submission_bytes > max_payload_bytes
        ):
            flush()
            separator_bytes = 0
        if empty_payload_bytes + submission_bytes > max_payload_bytes:
            raise ValueError("one trajectory event exceeds the safe batch request size")
        pending.append(submission)
        pending_bytes += separator_bytes + submission_bytes
    flush()
    return receipts


# --- Query request --------------------------------------------------------


def fts_request(
    space: str,
    scopes: str | list[str],
    question: str,
    max_results: int,
) -> dict[str, Any]:
    permitted_scope_roots = [scopes] if isinstance(scopes, str) else list(scopes)
    return {
        "filters": {
            "target_space": space,
            "target_profiles": [PROFILE],
            "permitted_scope_roots": permitted_scope_roots,
            "recursive_scopes": True,
            "type_constraints": [],
            "canonical_assertions_only": False,
        },
        "terms": {
            "entity_ids": [],
            "facet_constraints": [],
            "fts_text": question,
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


# --- Trajectory ingestion ------------------------------------------------


def _default_timestamp() -> str:
    # Deterministic epoch so idempotent reruns share the same occurred_at.
    return datetime(2024, 1, 1, tzinfo=timezone.utc).isoformat().replace("+00:00", "Z")


def _occurred_at_for_state(state: dict[str, Any], fallback: str) -> str:
    """Best-effort RFC3339 timestamp for a state; falls back to a fixed base."""
    raw = state.get("timestamp") or state.get("occurred_at")
    if isinstance(raw, str) and raw.strip():
        return raw
    return fallback


def ingest_trajectory_events(
    trajectory: dict[str, Any],
    *,
    target_space: str | None = None,
    register_space: bool = True,
) -> tuple[list[dict[str, Any]], str, str, list[tuple[str, int, str, str]]]:
    """Build the ordered event list for one trajectory.

    Returns ``(events, space, scope, entity_index)`` where ``entity_index`` is
    a list of ``(entity_id, state_index, screenshot_path, summary_text)``
    tuples used later to map FTS result entity IDs back to context.
    """
    trajectory_id = trajectory.get("id")
    require(isinstance(trajectory_id, str) and trajectory_id, "trajectory id must be a non-empty string")
    states = trajectory.get("states")
    require(isinstance(states, list) and states, f"trajectory {trajectory_id} needs a non-empty states list")

    space = target_space or trajectory_space(trajectory_id)
    scope = trajectory_scope(trajectory_id)
    producer_id = f"longmemeval-v2-benchmark-adapter/{trajectory_id}"
    revision_base = f"trajectory/{trajectory_id}"
    occurred_at = _default_timestamp()

    events: list[dict[str, Any]] = []
    if register_space:
        events.append(
            event_submission(
                event_id=stable_uuid("event", trajectory_id, "space"),
                idempotency_key=f"longmemeval-v2/{trajectory_id}/space",
                producer_id=producer_id,
                space=space,
                scope=None,
                entity=None,
                occurred_at=occurred_at,
                source_revision=f"{revision_base}/space",
                event={"type": "space_registered", "payload_version": KERNEL_PAYLOAD_VERSION},
            )
        )
    events.append(
        event_submission(
            event_id=stable_uuid("event", trajectory_id, "scope"),
            idempotency_key=f"longmemeval-v2/{trajectory_id}/scope",
            producer_id=producer_id,
            space=space,
            scope=scope,
            entity=None,
            occurred_at=occurred_at,
            source_revision=f"{revision_base}/scope",
            event={
                "type": "scope_created",
                "payload_version": KERNEL_PAYLOAD_VERSION,
                "parent": None,
                "label": f"LongMemEval-V2 trajectory {trajectory_id}",
            },
        )
    )

    entity_index: list[tuple[str, int, str, str]] = []
    for state_index, state in enumerate(states):
        require(isinstance(state, dict), f"trajectory {trajectory_id} state {state_index} must be an object")
        entity = state_entity(trajectory_id, state_index)
        searchable = state_searchable_text(state)
        require(searchable.strip(), f"trajectory {trajectory_id} state {state_index} has no searchable text")
        summary = state_summary(state)
        screenshot = state.get("screenshot")
        # Preserve the raw screenshot path; the harness resolves it at query time.
        screenshot_path = str(screenshot) if isinstance(screenshot, str) and screenshot.strip() else ""
        entity_index.append((entity, state_index, screenshot_path, summary))

        state_occurred = _occurred_at_for_state(state, occurred_at)
        state_revision = f"{revision_base}/state/{state_index}"
        events.append(
            event_submission(
                event_id=stable_uuid("event", trajectory_id, f"entity/{state_index}"),
                idempotency_key=f"longmemeval-v2/{trajectory_id}/entity/{state_index}",
                producer_id=producer_id,
                space=space,
                scope=scope,
                entity=entity,
                occurred_at=state_occurred,
                source_revision=state_revision,
                event={
                    "type": "entity_registered",
                    "payload_version": KERNEL_PAYLOAD_VERSION,
                    "scope": scope,
                    "label": f"{trajectory_id}#state-{state_index}",
                },
            )
        )
        events.append(
            event_submission(
                event_id=stable_uuid("event", trajectory_id, f"axtree/{state_index}"),
                idempotency_key=f"longmemeval-v2/{trajectory_id}/axtree/{state_index}",
                producer_id=producer_id,
                space=space,
                scope=scope,
                entity=entity,
                occurred_at=state_occurred,
                source_revision=state_revision,
                event={
                    "type": "entity_state_facet_set",
                    "payload_version": KERNEL_PAYLOAD_VERSION,
                    "entity": entity,
                    "facet": AXTREE_FACET,
                    "value": searchable,
                },
            )
        )

    return events, space, scope, entity_index


# --- Memory backend ------------------------------------------------------


@register_memory
class KnowledgeTwinMemory(Memory):
    """LongMemEval-V2 memory backend backed by the Knowledge Twin API.

    Each trajectory is indexed as immutable events through the public Pack
    API.  Querying appends nothing and only retrieves state entities that FTS
    matches.  The adapter never sends gold answers, eval specs, or answer
    labels to Knowledge Twin.
    """

    memory_type = "knowledge_twin"

    def __init__(self, memory_params: dict[str, object]) -> None:
        super().__init__(memory_params)
        params = dict(memory_params)

        api_url_value = params.get("api_url")
        require(isinstance(api_url_value, str) and api_url_value.strip(), "api_url must be a non-empty string")
        self.api_url = str(api_url_value).strip()

        timeout_value = params.get("timeout_seconds", 60.0)
        self.timeout_seconds = float(timeout_value)

        retries_value = params.get("retries", 3)
        self.retries = int(retries_value)

        batch_value = params.get("batch_size", 64)
        self.batch_size = int(batch_value)

        index_params_obj = params.get("index_params", {})
        require(isinstance(index_params_obj, dict), "index_params must be an object")
        index_params = dict(index_params_obj)
        self.raw_state_slice_radius = int(index_params.get("raw_state_slice_radius", 1))

        retrieval_params_obj = params.get("retrieval_params", {})
        require(isinstance(retrieval_params_obj, dict), "retrieval_params must be an object")
        retrieval_params = dict(retrieval_params_obj)
        self.raw_state_search_top_k = int(retrieval_params.get("raw_state_search_top_k", 6))

        # Screenshot root is injected by the harness as trajectories_root_dir.
        trajectories_root_value = params.get("trajectories_root_dir")
        self.trajectories_root_dir = (
            Path(str(trajectories_root_value)).resolve()
            if isinstance(trajectories_root_value, str) and trajectories_root_value.strip()
            else None
        )

        self._client = ApiClient(
            self.api_url,
            self.timeout_seconds,
            retries=self.retries,
        )
        # entity_id -> (trajectory_id, state_index, screenshot_path, summary_text)
        self._entity_index: dict[str, tuple[str, int, str, str]] = {}
        self.inserted_trajectory_ids: list[str] = []
        self._space_id: str | None = None
        self._scope_ids: list[str] = []

    # -- Memory ABC -------------------------------------------------------

    @property
    def memory_config(self) -> MemoryConfig:
        memory_params: dict[str, Any] = {
            "api_url": self.api_url,
            "timeout_seconds": self.timeout_seconds,
            "retries": self.retries,
            "batch_size": self.batch_size,
            "trajectories_root_dir": (
                str(self.trajectories_root_dir) if self.trajectories_root_dir is not None else None
            ),
            "index_params": {"raw_state_slice_radius": self.raw_state_slice_radius},
            "retrieval_params": {"raw_state_search_top_k": self.raw_state_search_top_k},
        }
        return {"memory_type": self.memory_type, "memory_params": memory_params}

    def insert(self, trajectory: dict[str, object]) -> None:
        require(isinstance(trajectory, dict), "trajectory must be an object")
        trajectory_id = str(trajectory.get("id"))
        require(trajectory_id and trajectory_id not in set(self.inserted_trajectory_ids),
                f"Duplicate trajectory insert attempted: {trajectory_id}")
        target_space = self._space_id or trajectory_space(trajectory_id)
        events, space, scope, entity_index = ingest_trajectory_events(  # type: ignore[arg-type]
            trajectory,
            target_space=target_space,
            register_space=self._space_id is None,
        )
        post_event_batches(self._client, events, self.batch_size)
        for entity_id, state_index, screenshot_path, summary in entity_index:
            self._entity_index[entity_id] = (trajectory_id, state_index, screenshot_path, summary)
        self._space_id = space
        self._scope_ids.append(scope)
        self.inserted_trajectory_ids.append(trajectory_id)

    def query(
        self,
        query: str,
        query_image: str | None = None,
    ) -> list[MemoryContextItem]:
        require(isinstance(query, str) and query.strip(), "query must be non-empty")
        if not self._entity_index:
            return []

        # All trajectories in one V2 haystack share one space and retain
        # distinct scopes. A single FTS query therefore computes one genuine
        # global ranking; fused score_micros values from separate requests are
        # reciprocal-rank scores and cannot be compared as raw FTS strength.
        require(self._space_id is not None and self._scope_ids, "indexed trajectories need a query space")
        response = self._client.post(
            "/v1/query",
            fts_request(
                self._space_id,
                self._scope_ids,
                query,
                self.raw_state_search_top_k,
            ),
        )
        seen_entities: set[str] = set()
        merged: list[str] = []
        for result in response.get("results", []):
            entity_id = result.get("entity_id")
            if not isinstance(entity_id, str) or entity_id not in self._entity_index:
                continue
            if entity_id in seen_entities:
                continue
            seen_entities.add(entity_id)
            merged.append(entity_id)
            if len(merged) == self.raw_state_search_top_k:
                break

        return self._build_context_items(merged)

    def configure_runtime(self, **kwargs: object) -> None:
        # The harness injects trajectories_root_dir after construction.  We
        # accept it here so screenshot paths resolve correctly at query time.
        trajectories_root = kwargs.get("trajectories_root_dir")
        if isinstance(trajectories_root, str) and trajectories_root.strip():
            self.trajectories_root_dir = Path(trajectories_root).resolve()

    # -- Backend persistence (no-op: PostgreSQL is the authority) --------

    def _save_backend(self, output_dir: Path) -> None:
        return None

    def _load_backend(self, input_dir: Path) -> None:
        return None

    # -- Context construction --------------------------------------------

    def _build_context_items(self, entity_ids: list[str]) -> list[MemoryContextItem]:
        items: list[MemoryContextItem] = []
        for entity_id in entity_ids:
            entry = self._entity_index.get(entity_id)
            if entry is None:
                continue
            trajectory_id, state_index, screenshot_path, summary = entry
            header = f"[trajectory={trajectory_id} state={state_index}]\n{summary}"
            items.append({"type": "text", "value": header})
            screenshot = self._resolve_screenshot(screenshot_path)
            if screenshot is not None:
                items.append({"type": "image", "value": str(screenshot)})
        return items

    def _resolve_screenshot(self, screenshot_path: str) -> Path | None:
        if not screenshot_path or self.trajectories_root_dir is None:
            return None
        candidate = Path(screenshot_path)
        if candidate.suffix.lower() not in SAFE_SCREENSHOT_SUFFIXES:
            return None
        if ".." in candidate.parts:
            return None

        root = self.trajectories_root_dir.resolve()
        possible_paths = [candidate] if candidate.is_absolute() else [
            root / candidate,
            # Some prepared V2 rows store a path relative to the screenshot
            # directory rather than to the full trajectories root.
            root / "screenshots" / candidate,
        ]
        for possible_path in possible_paths:
            try:
                resolved = possible_path.resolve(strict=True)
                resolved.relative_to(root)
            except (FileNotFoundError, OSError, ValueError):
                continue
            if resolved.is_file():
                return resolved
        return None


# Register into the official harness registry when running under it.
_register_with_official_registry(KnowledgeTwinMemory)


__all__ = [
    "AXTREE_FACET",
    "PACK_ID",
    "PACK_VERSION",
    "PROFILE",
    "ApiClient",
    "ApiError",
    "KnowledgeTwinMemory",
    "Memory",
    "MemoryConfig",
    "MemoryContextItem",
    "event_submission",
    "fts_request",
    "ingest_trajectory_events",
    "manifest",
    "post_event_batches",
    "register_memory",
    "stable_uuid",
    "state_entity",
    "state_searchable_text",
    "state_summary",
    "trajectory_scope",
    "trajectory_space",
]
