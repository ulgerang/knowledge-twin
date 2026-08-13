#!/usr/bin/env python3
"""Offline unit tests for the Knowledge Twin LongMemEval-V2 memory backend.

These tests mirror the patterns in tools/longmemeval/tests/test_run_retrieval.py:
fully offline, deterministic, using a duck-typed FakeClient that captures every
API call.  No network, no running twin-api, no benchmark data required.
"""

from __future__ import annotations

import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

# Load kt_memory.py as a standalone module (it is not an installed package).
_MODULE_PATH = Path(__file__).resolve().parents[1] / "kt_memory.py"
_SPEC = importlib.util.spec_from_file_location("kt_memory", _MODULE_PATH)
assert _SPEC and _SPEC.loader
kt = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = kt
_SPEC.loader.exec_module(kt)


# ---------------------------------------------------------------------------
# Fakes and fixtures
# ---------------------------------------------------------------------------


class FakeClient:
    """Duck-typed replacement for ``kt_memory.ApiClient``.

    Records every POST and returns canned responses.  The code under test only
    calls ``client.post(path, payload)``, so any object implementing that works.
    """

    def __init__(self) -> None:
        self.events: list[dict[str, Any]] = []
        self.batches: list[dict[str, Any]] = []
        self.queries: list[dict[str, Any]] = []
        self.query_result: dict[str, Any] = {"results": []}
        self.query_results: list[dict[str, Any]] = []

    def post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]:
        if path == "/v1/events/batch":
            self.batches.append(payload)
            self.events.extend(payload["submissions"])
            return {
                "receipts": [
                    {"event_id": s["envelope"]["event_id"], "ledger_sequence": idx + 1, "duplicate": False}
                    for idx, s in enumerate(payload["submissions"])
                ]
            }
        if path == "/v1/query":
            self.queries.append(payload)
            if self.query_results:
                return self.query_results.pop(0)
            return self.query_result
        raise AssertionError(f"unexpected path: {path}")


def make_trajectory(
    trajectory_id: str = "traj-1",
    *,
    n_states: int = 2,
    goal: str = "Find the product page",
) -> dict[str, Any]:
    """Build a minimal V2-shaped trajectory object."""
    states: list[dict[str, Any]] = []
    for i in range(n_states):
        states.append(
            {
                "state_index": i,
                "step": i,
                "url": f"https://shop.example.com/page-{i}",
                "action": f"click(button_{i})" if i > 0 else None,
                "thoughts": f"I should look at page {i}" if i > 0 else None,
                "text": f"[button_{i}] Buy now\n[link] Home\nTitle: Product {i}",
                "screenshot": f"screenshots/{trajectory_id}/{i:04d}.png",
            }
        )
    return {
        "id": trajectory_id,
        "goal": goal,
        "outcome": "success",
        "start_url": "https://shop.example.com",
        "actions": [s["action"] for s in states if s["action"]],
        "states": states,
    }


def make_memory(client: FakeClient, **overrides: Any) -> kt.KnowledgeTwinMemory:
    """Construct a KnowledgeTwinMemory wired to ``client``."""
    # Bypass the real HTTP ApiClient by patching after construction.
    params: dict[str, Any] = {
        "api_url": "http://fake",
        "timeout_seconds": 5.0,
        "retries": 0,
        "batch_size": 64,
        "index_params": {"raw_state_slice_radius": 1},
        "retrieval_params": {"raw_state_search_top_k": 6},
    }
    params.update(overrides)
    memory = kt.KnowledgeTwinMemory(params)
    memory._client = client  # type: ignore[attr-defined]
    return memory


# ---------------------------------------------------------------------------
# Tests
# ---------------------------------------------------------------------------


class TestIngestTrajectoryEvents(unittest.TestCase):
    """Tests for event construction without touching the API."""

    def test_returns_space_scope_and_entity_index(self) -> None:
        traj = make_trajectory("traj-A", n_states=3)
        events, space, scope, entity_index = kt.ingest_trajectory_events(traj)
        self.assertEqual(space, kt.trajectory_space("traj-A"))
        self.assertEqual(scope, kt.trajectory_scope("traj-A"))
        # 2 setup events + 2 per state (entity_registered + facet_set).
        self.assertEqual(len(events), 2 + 3 * 2)
        self.assertEqual(len(entity_index), 3)
        for idx, (entity_id, state_index, screenshot, summary) in enumerate(entity_index):
            self.assertEqual(entity_id, kt.state_entity("traj-A", idx))
            self.assertEqual(state_index, idx)
            self.assertTrue(screenshot.startswith("screenshots/traj-A/"))
            self.assertIn("Product", summary)

    def test_event_types_are_correct(self) -> None:
        events, _space, _scope, _idx = kt.ingest_trajectory_events(make_trajectory())
        event_types = [e["submission"]["envelope"]["event"]["type"] for e in events]
        self.assertEqual(event_types[0], "space_registered")
        self.assertEqual(event_types[1], "scope_created")
        self.assertEqual(event_types[2], "entity_registered")
        self.assertEqual(event_types[3], "entity_state_facet_set")

    def test_facet_value_contains_all_searchable_fields(self) -> None:
        events, _space, _scope, _idx = kt.ingest_trajectory_events(make_trajectory("t1", n_states=1))
        facet_events = [e for e in events if e["submission"]["envelope"]["event"]["type"] == "entity_state_facet_set"]
        self.assertEqual(len(facet_events), 1)
        value = facet_events[0]["submission"]["envelope"]["event"]["value"]
        self.assertIn("shop.example.com/page-0", value)
        self.assertIn("Buy now", value)
        self.assertIn("Product 0", value)

    def test_ids_are_deterministic_across_calls(self) -> None:
        traj = make_trajectory("traj-deterministic")
        events1, space1, scope1, idx1 = kt.ingest_trajectory_events(traj)
        events2, space2, scope2, idx2 = kt.ingest_trajectory_events(traj)
        self.assertEqual(space1, space2)
        self.assertEqual(scope1, scope2)
        self.assertEqual([e["submission"]["envelope"]["event_id"] for e in events1],
                         [e["submission"]["envelope"]["event_id"] for e in events2])
        self.assertEqual(idx1, idx2)

    def test_idempotency_keys_are_unique_within_trajectory(self) -> None:
        events, _space, _scope, _idx = kt.ingest_trajectory_events(make_trajectory("t-uniq", n_states=3))
        keys = [e["submission"]["envelope"]["idempotency_key"] for e in events]
        self.assertEqual(len(keys), len(set(keys)))

    def test_profile_is_isolated_from_v1(self) -> None:
        events, _space, _scope, _idx = kt.ingest_trajectory_events(make_trajectory())
        for event in events:
            self.assertEqual(event["submission"]["envelope"]["profile"], "longmemeval.trajectory")

    def test_manifest_declares_correct_vocabulary(self) -> None:
        m = kt.manifest()
        self.assertIn("lme:axtree", m["state_facets"])
        self.assertIn("lme:", m["namespace_prefixes"])
        self.assertEqual(m["profiles"], ["longmemeval.trajectory"])
        self.assertEqual(m["pack_id"], "benchmark.longmemeval-v2")


class TestInsert(unittest.TestCase):
    """Tests for the Memory.insert path through the API."""

    def test_insert_posts_all_events_in_batches(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-insert", n_states=2))
        # 2 setup + 2 states × 2 = 6 events total.
        self.assertEqual(len(client.events), 6)
        self.assertEqual(memory.inserted_trajectory_ids, ["traj-insert"])

    def test_insert_populates_entity_index(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-idx", n_states=2))
        # Two state entities should be indexed.
        self.assertEqual(len(memory._entity_index), 2)
        expected = kt.state_entity("traj-idx", 0)
        self.assertIn(expected, memory._entity_index)

    def test_insert_rejects_duplicate_trajectory(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-dup"))
        with self.assertRaises(RuntimeError):
            memory.insert(make_trajectory("traj-dup"))

    def test_insert_never_sends_benchmark_labels(self) -> None:
        """Gold answers, eval specs, and answer fields must never reach the API."""
        client = FakeClient()
        memory = make_memory(client)
        traj = make_trajectory("traj-labels")
        # The trajectory itself does not carry gold labels, but the harness
        # question row (which sits beside trajectories in the data) does.  We
        # verify that ingest only sends structural trajectory fields.
        memory.insert(traj)
        serialized = json.dumps(client.events, ensure_ascii=False)
        # Benchmark-only fields from the question schema must not appear.
        for poison in ("answer", "eval_function", "answer_session_ids", "has_answer"):
            self.assertNotIn(poison, serialized,
                             f"benchmark label {poison!r} leaked into ingest payload")
        # Structural fields that SHOULD appear.
        self.assertIn("lme:axtree", serialized)
        self.assertIn("entity_state_facet_set", serialized)


class TestQuery(unittest.TestCase):
    """Tests for the Memory.query retrieval path."""

    def test_query_returns_empty_when_nothing_indexed(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        self.assertEqual(memory.query("anything"), [])

    def test_query_returns_empty_when_fts_has_no_matches(self) -> None:
        client = FakeClient()
        client.query_result = {"results": []}
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-empty", n_states=1))
        self.assertEqual(memory.query("nonexistent"), [])

    def test_query_maps_entity_id_to_context_items(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-query", n_states=2))
        # Simulate FTS matching the first state entity.
        matched_entity = kt.state_entity("traj-query", 0)
        client.query_result = {"results": [{"entity_id": matched_entity}]}
        items = memory.query("Product 0")
        self.assertEqual(len(client.queries), 1)
        # One text item + one image item (if screenshot resolves), but in the
        # absence of real files only the text item is produced.
        text_items = [i for i in items if i["type"] == "text"]
        self.assertEqual(len(text_items), 1)
        self.assertIn("trajectory=traj-query state=0", text_items[0]["value"])
        self.assertIn("Product 0", text_items[0]["value"])

    def test_query_fts_text_is_the_question(self) -> None:
        client = FakeClient()
        client.query_result = {"results": []}
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-fts", n_states=1))
        memory.query("where is the buy button")
        self.assertEqual(client.queries[0]["terms"]["fts_text"], "where is the buy button")

    def test_query_never_sends_gold_labels(self) -> None:
        client = FakeClient()
        client.query_result = {"results": []}
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-safe", n_states=1))
        # The question text is the only thing sent; no gold answer or eval.
        memory.query("What color is the button?")
        serialized = json.dumps(client.queries, ensure_ascii=False)
        for poison in ("answer", "eval_function", "answer_session_ids"):
            self.assertNotIn(poison, serialized)

    def test_query_respects_top_k_limit(self) -> None:
        client = FakeClient()
        memory = make_memory(client, retrieval_params={"raw_state_search_top_k": 1})
        memory.insert(make_trajectory("traj-limit", n_states=3))
        entities = [kt.state_entity("traj-limit", i) for i in range(3)]
        client.query_result = {"results": [{"entity_id": entities[0]}, {"entity_id": entities[1]}]}
        items = memory.query("Product")
        # Only 1 text item should survive the top-k=1 cap.
        text_items = [i for i in items if i["type"] == "text"]
        self.assertEqual(len(text_items), 1)

    def test_query_uses_one_global_ranking_across_trajectory_scopes(self) -> None:
        client = FakeClient()
        memory = make_memory(client, retrieval_params={"raw_state_search_top_k": 1})
        memory.insert(make_trajectory("traj-early", n_states=1))
        memory.insert(make_trajectory("traj-late", n_states=1))
        client.query_result = {
            "results": [{"entity_id": kt.state_entity("traj-late", 0)}]
        }

        items = memory.query("Product")

        self.assertEqual(len(client.queries), 1)
        self.assertEqual(client.queries[0]["budget"]["max_results"], 1)
        self.assertEqual(
            client.queries[0]["filters"]["permitted_scope_roots"],
            [kt.trajectory_scope("traj-early"), kt.trajectory_scope("traj-late")],
        )
        text_items = [item["value"] for item in items if item["type"] == "text"]
        self.assertEqual(len(text_items), 1)
        self.assertIn("trajectory=traj-late state=0", text_items[0])

    def test_query_preserves_global_result_order(self) -> None:
        client = FakeClient()
        memory = make_memory(client, retrieval_params={"raw_state_search_top_k": 3})
        memory.insert(make_trajectory("traj-a", n_states=2))
        memory.insert(make_trajectory("traj-b", n_states=1))
        client.query_result = {
            "results": [
                {"entity_id": kt.state_entity("traj-b", 0)},
                {"entity_id": kt.state_entity("traj-a", 1)},
                {"entity_id": kt.state_entity("traj-a", 0)},
            ]
        }

        items = memory.query("Product")

        text_items = [item["value"] for item in items if item["type"] == "text"]
        self.assertEqual(
            [text.split("]", 1)[0] + "]" for text in text_items],
            [
                "[trajectory=traj-b state=0]",
                "[trajectory=traj-a state=1]",
                "[trajectory=traj-a state=0]",
            ],
        )

    def test_insert_reuses_one_space_and_registers_it_once(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-a", n_states=1))
        memory.insert(make_trajectory("traj-b", n_states=1))

        spaces = {event["envelope"]["space"] for event in client.events}
        event_types = [event["envelope"]["event"]["type"] for event in client.events]
        self.assertEqual(spaces, {kt.trajectory_space("traj-a")})
        self.assertEqual(event_types.count("space_registered"), 1)

    def test_query_ignores_unknown_entity_ids(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-known", n_states=1))
        client.query_result = {"results": [{"entity_id": "unknown-entity"}]}
        self.assertEqual(memory.query("test"), [])

    def test_query_deduplicates_across_trajectories(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        memory.insert(make_trajectory("traj-dedup-a", n_states=1))
        entity = kt.state_entity("traj-dedup-a", 0)
        # Return the same entity twice in the same response.
        client.query_result = {"results": [{"entity_id": entity}, {"entity_id": entity}]}
        items = memory.query("Product")
        text_items = [i for i in items if i["type"] == "text"]
        self.assertEqual(len(text_items), 1)


class TestScreenshotResolution(unittest.TestCase):
    """Tests for screenshot path resolution at query time."""

    def test_resolve_absolute_existing_path_under_root(self) -> None:
        client = FakeClient()
        with tempfile.TemporaryDirectory() as tmpdir:
            memory = make_memory(client, trajectories_root_dir=tmpdir)
            shot = Path(tmpdir) / "page.png"
            shot.write_bytes(b"\x89PNG")
            memory.insert(make_trajectory("traj-shot", n_states=1))
            # Override the entity index with an absolute screenshot path.
            entity = kt.state_entity("traj-shot", 0)
            _traj, _idx, _shot, summary = memory._entity_index[entity]
            memory._entity_index[entity] = ("traj-shot", 0, str(shot), summary)
            client.query_result = {"results": [{"entity_id": entity}]}
            items = memory.query("Product")
            image_items = [i for i in items if i["type"] == "image"]
            self.assertEqual(len(image_items), 1)
            self.assertEqual(image_items[0]["value"], str(shot.resolve()))

    def test_rejects_absolute_path_outside_configured_root(self) -> None:
        client = FakeClient()
        with tempfile.TemporaryDirectory() as root_dir, tempfile.TemporaryDirectory() as outside_dir:
            memory = make_memory(client, trajectories_root_dir=root_dir)
            outside = Path(outside_dir) / "outside.png"
            outside.write_bytes(b"\x89PNG")
            self.assertIsNone(memory._resolve_screenshot(str(outside)))

    def test_rejects_absolute_path_when_no_root_is_configured(self) -> None:
        client = FakeClient()
        memory = make_memory(client)
        with tempfile.TemporaryDirectory() as tmpdir:
            shot = Path(tmpdir) / "page.png"
            shot.write_bytes(b"\x89PNG")
            self.assertIsNone(memory._resolve_screenshot(str(shot)))

    def test_rejects_relative_parent_traversal(self) -> None:
        client = FakeClient()
        with tempfile.TemporaryDirectory() as parent_dir:
            root = Path(parent_dir) / "trajectories"
            root.mkdir()
            outside = Path(parent_dir) / "outside.png"
            outside.write_bytes(b"\x89PNG")
            memory = make_memory(client, trajectories_root_dir=str(root))
            self.assertIsNone(memory._resolve_screenshot("../outside.png"))

    def test_rejects_symlink_escape(self) -> None:
        client = FakeClient()
        with tempfile.TemporaryDirectory() as root_dir, tempfile.TemporaryDirectory() as outside_dir:
            root = Path(root_dir)
            outside = Path(outside_dir) / "outside.png"
            outside.write_bytes(b"\x89PNG")
            link = root / "escaped.png"
            link.symlink_to(outside)
            memory = make_memory(client, trajectories_root_dir=str(root))
            self.assertIsNone(memory._resolve_screenshot("escaped.png"))

    def test_rejects_non_image_regular_file(self) -> None:
        client = FakeClient()
        with tempfile.TemporaryDirectory() as root_dir:
            non_image = Path(root_dir) / "notes.txt"
            non_image.write_text("not an image", encoding="utf-8")
            memory = make_memory(client, trajectories_root_dir=root_dir)
            self.assertIsNone(memory._resolve_screenshot("notes.txt"))

    def test_resolve_returns_none_for_missing_relative_without_root(self) -> None:
        client = FakeClient()
        memory = make_memory(client)  # trajectories_root_dir is None
        memory.insert(make_trajectory("traj-missing", n_states=1))
        entity = kt.state_entity("traj-missing", 0)
        client.query_result = {"results": [{"entity_id": entity}]}
        items = memory.query("Product")
        # No screenshot resolves without a trajectories_root_dir.
        self.assertFalse(any(i["type"] == "image" for i in items))

    def test_resolve_via_trajectories_root_dir(self) -> None:
        client = FakeClient()
        with tempfile.TemporaryDirectory() as tmpdir:
            memory = make_memory(client, trajectories_root_dir=tmpdir)
            screenshots_dir = Path(tmpdir) / "screenshots" / "traj-root"
            screenshots_dir.mkdir(parents=True)
            shot = screenshots_dir / "0000.png"
            shot.write_bytes(b"\x89PNG")
            memory.insert(make_trajectory("traj-root", n_states=1))
            entity = kt.state_entity("traj-root", 0)
            client.query_result = {"results": [{"entity_id": entity}]}
            items = memory.query("Product")
            image_items = [i for i in items if i["type"] == "image"]
            self.assertEqual(len(image_items), 1)


class TestPostEventBatches(unittest.TestCase):
    """Tests for batch size and byte-bound enforcement."""

    def test_batch_size_split(self) -> None:
        client = FakeClient()
        events, _space, _scope, _idx = kt.ingest_trajectory_events(make_trajectory("t-batch", n_states=3))
        kt.post_event_batches(client, events, batch_size=2)
        # 2 setup + 3×2 = 8 events → batches of [2,2,2,2].
        self.assertEqual([len(b["submissions"]) for b in client.batches], [2, 2, 2, 2])

    def test_single_batch_when_under_limit(self) -> None:
        client = FakeClient()
        events, _space, _scope, _idx = kt.ingest_trajectory_events(make_trajectory("t-single", n_states=1))
        kt.post_event_batches(client, events, batch_size=64)
        self.assertEqual(len(client.batches), 1)
        self.assertEqual(len(client.batches[0]["submissions"]), 4)


class TestApiClientRetry(unittest.TestCase):
    """Tests for bounded retry on transient HTTP statuses."""

    def test_retries_on_transient_then_succeeds(self) -> None:
        from unittest import mock

        client = kt.ApiClient("http://fake", 5.0, retries=2, retry_backoff_seconds=0.0)
        response_503 = mock.MagicMock()
        response_503.code = 503
        response_503.read.return_value = b"busy"
        response_ok = mock.MagicMock()
        response_ok.__enter__ = mock.MagicMock(return_value=response_ok)
        response_ok.__exit__ = mock.MagicMock(return_value=False)
        response_ok.read.return_value = b'{"ok": true}'
        with mock.patch.object(kt.urllib.request, "urlopen", side_effect=[urllib_error(response_503), response_ok]), \
                mock.patch.object(kt.time, "sleep"):
            result = client.post("/v1/query", {})
        self.assertEqual(result, {"ok": True})

    def test_does_not_retry_non_transient_status(self) -> None:
        from unittest import mock

        client = kt.ApiClient("http://fake", 5.0, retries=2, retry_backoff_seconds=0.0)
        response_400 = mock.MagicMock()
        response_400.code = 400
        response_400.read.return_value = b"bad request"
        with (
            mock.patch.object(kt.urllib.request, "urlopen", side_effect=[urllib_error(response_400)]),
            self.assertRaises(kt.ApiError),
        ):
            client.post("/v1/query", {})


def urllib_error(http_error_mock: Any) -> Any:
    """Wrap a MagicMock so it raises like urllib.error.HTTPError."""
    import urllib.error
    return urllib.error.HTTPError(
        url="http://fake/v1/query",
        code=http_error_mock.code,
        msg="error",
        hdrs=None,  # type: ignore[arg-type]
        fp=None,  # type: ignore[arg-type]
    )


if __name__ == "__main__":
    unittest.main()
