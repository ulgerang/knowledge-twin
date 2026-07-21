#!/usr/bin/env python3
"""Contract tests for bounded full-space candidate expansion."""

from __future__ import annotations

import copy
import importlib.util
import sys
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).parents[1] / "expand_full_space_candidates.py"
sys.path.insert(0, str(MODULE_PATH.parent))
SPEC = importlib.util.spec_from_file_location("expand_full_space_candidates", MODULE_PATH)
assert SPEC and SPEC.loader
expander = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = expander
SPEC.loader.exec_module(expander)


def record():
    return {
        "question_id": "q1",
        "answer_session_ids": ["s2"],
        "haystack_session_ids": ["s1", "s2", "s3"],
        "haystack_dates": ["d1", "d2", "d3"],
        "haystack_sessions": [
            [{"role": "user", "content": "I read a book.", "has_answer": False}],
            [{"role": "user", "content": "I visited Seoul.", "has_answer": True}],
            [{"role": "assistant", "content": "How can I help?"}],
        ],
        "benchmark_diagnostics": {"ingest_skipped": False},
        "retrieval_results": {
            "ranked_items": [
                {"corpus_id": "s1", "timestamp": "d1", "text": "[user]\nI read a book."}
            ]
        },
    }


class FullSpaceExpansionTests(unittest.TestCase):
    def test_expansion_is_complete_stable_and_label_blind(self):
        original = record()
        changed = copy.deepcopy(original)
        changed["answer_session_ids"] = ["s3"]
        changed["haystack_sessions"][0][0]["has_answer"] = True
        changed["haystack_sessions"][1][0]["has_answer"] = False

        first = expander.expanded_ranked_items(original)
        second = expander.expanded_ranked_items(changed)
        self.assertEqual(first, second)
        self.assertEqual(first[0]["corpus_id"], "s1")
        self.assertEqual({item["corpus_id"] for item in first}, {"s1", "s2", "s3"})
        self.assertNotIn("has_answer", "".join(item["text"] for item in first))

    def test_ingest_evidence_is_required_when_requested(self):
        value = record()
        value["benchmark_diagnostics"]["ingest_skipped"] = True
        with self.assertRaisesRegex(ValueError, "successful ingest"):
            expander.expanded_record(value, "sha256:test", True)


if __name__ == "__main__":
    unittest.main()
