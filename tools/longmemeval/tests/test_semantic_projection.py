#!/usr/bin/env python3
"""Correctness tests for the label-blind semantic projection experiment."""

from __future__ import annotations

import hashlib
import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).parents[1] / "semantic_projection.py"
SPEC = importlib.util.spec_from_file_location("semantic_projection", MODULE_PATH)
assert SPEC and SPEC.loader
projection = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = projection
SPEC.loader.exec_module(projection)


class TokenProvider:
    model_revision = "token-provider@fixture-1"

    @staticmethod
    def vector(text: str) -> list[float]:
        lowered = text.lower()
        return [
            float("doctor" in lowered or "physician" in lowered),
            float("seoul" in lowered or "korea" in lowered),
            float("book" in lowered),
        ]

    def embed_documents(self, texts):
        return [self.vector(text) for text in texts]

    def embed_query(self, text):
        return self.vector(text)


def fixture() -> dict:
    return {
        "question_id": "q-1",
        "question_type": "single-session-user",
        "question": "Which physician did I visit?",
        "answer": "an ENT",
        "question_date": "2023/05/30 (Tue) 23:40",
        "haystack_session_ids": ["filler", "answer-evidence"],
        "haystack_dates": [
            "2023/05/28 (Sun) 09:00",
            "2023/05/29 (Mon) 09:00",
        ],
        "haystack_sessions": [
            [{"role": "user", "content": "I read a book.", "has_answer": False}],
            [
                {
                    "role": "user",
                    "content": "I visited an ENT doctor yesterday.",
                    "has_answer": True,
                }
            ],
        ],
        "answer_session_ids": ["answer-evidence"],
        "retrieval_results": {
            "ranked_items": [
                {"corpus_id": "filler"},
                {"corpus_id": "answer-evidence"},
            ]
        },
    }


class SemanticProjectionTests(unittest.TestCase):
    def test_explicit_calendar_range_is_deterministic_and_label_blind(self) -> None:
        self.assertEqual(
            projection.infer_temporal_range(
                "Where did I attend the activity last week?",
                "2023/04/10 (Mon) 08:05",
            ),
            projection.TemporalRange(
                projection.date(2023, 4, 3),
                projection.date(2023, 4, 9),
                "calendar-last-week-v1",
            ),
        )
        self.assertIsNone(
            projection.infer_temporal_range(
                "How many months ago did I book the room?",
                "2023/05/27 (Sat) 01:55",
            )
        )
        self.assertEqual(
            projection.infer_temporal_range(
                "What happened five days ago?", "2023/03/20 (Mon) 11:50"
            ),
            projection.TemporalRange(
                projection.date(2023, 3, 15),
                projection.date(2023, 3, 15),
                "relative-days-ago-v1",
            ),
        )
        self.assertEqual(
            projection.infer_temporal_range(
                "What happened two months ago?", "2023/04/01 (Sat) 16:08"
            ),
            projection.TemporalRange(
                projection.date(2023, 2, 1),
                projection.date(2023, 2, 28),
                "relative-months-ago-v1",
            ),
        )

    def test_retrieval_boundary_ignores_all_benchmark_labels(self) -> None:
        original = fixture()
        changed = json.loads(json.dumps(original))
        changed["question_type"] = "temporal-reasoning"
        changed["answer"] = "changed"
        changed["answer_session_ids"] = ["filler"]
        changed["haystack_sessions"][0][0]["has_answer"] = True
        changed["haystack_sessions"][1][0]["has_answer"] = False

        self.assertEqual(
            projection.retrieval_input(original),
            projection.retrieval_input(changed),
        )

    def test_projection_is_deterministic_and_versioned(self) -> None:
        request = projection.retrieval_input(fixture())
        first = projection.project_units(
            request, ("personal_sentence", "adjacent_turn"), max_chars=256
        )
        second = projection.project_units(
            request, ("personal_sentence", "adjacent_turn"), max_chars=256
        )

        self.assertEqual(first, second)
        self.assertTrue(all(len(unit.input_digest) == 64 for unit in first))
        self.assertTrue(all(len(unit.unit_id) == 64 for unit in first))
        self.assertEqual(
            {unit.kind for unit in first}, {"personal_sentence", "adjacent_turn"}
        )

    def test_cache_replay_avoids_provider_work_and_preserves_rank(self) -> None:
        request = projection.retrieval_input(fixture())
        with tempfile.TemporaryDirectory() as directory:
            cache = projection.EmbeddingCache(Path(directory) / "vectors.sqlite3")
            try:
                first, first_units, first_diagnostics = projection.rank_question(
                    request,
                    TokenProvider(),
                    cache,
                    lexical_weight=1.0,
                    semantic_weight=2.0,
                )
                second, second_units, second_diagnostics = projection.rank_question(
                    request,
                    TokenProvider(),
                    cache,
                    lexical_weight=1.0,
                    semantic_weight=2.0,
                )
            finally:
                cache.close()

        self.assertEqual(first[0], "answer-evidence")
        self.assertEqual(first, second)
        self.assertEqual(first_units, second_units)
        self.assertGreater(first_diagnostics.cache_misses, 0)
        self.assertEqual(second_diagnostics.cache_misses, 0)
        self.assertEqual(second_diagnostics.cache_hits, len(second_units) + 1)

    def test_semantic_candidate_gate_embeds_only_lexical_candidates(self) -> None:
        request = projection.retrieval_input(fixture())
        with tempfile.TemporaryDirectory() as directory:
            cache = projection.EmbeddingCache(Path(directory) / "vectors.sqlite3")
            try:
                _ranked, units, diagnostics = projection.rank_question(
                    request,
                    TokenProvider(),
                    cache,
                    semantic_candidate_count=1,
                )
            finally:
                cache.close()

        self.assertEqual({unit.session_id for unit in units}, {"filler"})
        self.assertEqual(diagnostics.semantic_candidate_count, 1)
        self.assertEqual(diagnostics.semantic_candidate_sessions, 1)

    def test_changed_gold_has_byte_identical_units_and_ranking(self) -> None:
        original = fixture()
        changed = json.loads(json.dumps(original))
        changed["answer"] = "not the same answer"
        changed["answer_session_ids"] = ["filler"]
        changed["question_type"] = "knowledge-update"
        changed["haystack_sessions"][0][0]["has_answer"] = True
        changed["haystack_sessions"][1][0]["has_answer"] = False

        with tempfile.TemporaryDirectory() as directory:
            cache = projection.EmbeddingCache(Path(directory) / "vectors.sqlite3")
            try:
                first_rank, first_units, _ = projection.rank_question(
                    projection.retrieval_input(original), TokenProvider(), cache
                )
                second_rank, second_units, _ = projection.rank_question(
                    projection.retrieval_input(changed), TokenProvider(), cache
                )
            finally:
                cache.close()

        self.assertEqual(first_rank, second_rank)
        first_bytes = json.dumps(
            [unit.__dict__ for unit in first_units], sort_keys=True
        ).encode()
        second_bytes = json.dumps(
            [unit.__dict__ for unit in second_units], sort_keys=True
        ).encode()
        self.assertEqual(hashlib.sha256(first_bytes).digest(), hashlib.sha256(second_bytes).digest())


if __name__ == "__main__":
    unittest.main()
