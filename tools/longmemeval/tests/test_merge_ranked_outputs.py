#!/usr/bin/env python3
"""Tests for exact ordered ranked-fragment merging."""

from __future__ import annotations

import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).parents[1] / "merge_ranked_outputs.py"
SPEC = importlib.util.spec_from_file_location("merge_ranked_outputs", MODULE_PATH)
assert SPEC and SPEC.loader
merger = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = merger
SPEC.loader.exec_module(merger)


def record(request_key, model="model-1", luna_model=None, base_revision=None):
    value = {
        "question_id": request_key,
        "benchmark_diagnostics": {
            "semantic_projection": {
                "projector_version": "projector-1",
                "model_revision": model,
                "unit_kinds": ["personal_sentence"],
                "max_chars": 900,
                "aggregation_policy": "entity-max-unit-v1",
                "fusion_policy": "weighted-rrf-v1",
                "lexical_weight": 0.1,
                "semantic_weight": 1.0,
                "source_watermark": "sha256:source",
                "semantic_candidate_count": None,
            }
        },
    }
    if luna_model is not None:
        value["benchmark_diagnostics"]["luna_candidate_reranker"] = {
            "provider": "codex-cli",
            "requested_model": luna_model,
            "provider_version": "codex-cli fixture",
            "prompt_version": "prompt-v1",
            "schema_version": "schema-v1",
            "consensus_policy": "consensus-v1",
            "fusion_policy": "fusion-v1",
            "evidence_graph_policy": "graph-v1",
            "obligation_policy": "obligation-v1",
            "max_evidence_items": 10,
            "max_obligations": 10,
            "promoted_top_k": 5,
            "candidate_count": 50,
            "max_candidate_chars": 4000,
            "repeat_count": 2,
            "min_support_strength": 1,
            "provider_retries": 1,
            "selection_policy": "all",
            "temporal_partition_policy": None,
        }
        if base_revision is not None:
            value["benchmark_diagnostics"].pop("semantic_projection")
            value["benchmark_diagnostics"]["luna_candidate_reranker"][
                "base_ranking_revision"
            ] = base_revision
    return value


def write_jsonl(path, records):
    path.write_text(
        "".join(json.dumps(item, sort_keys=True) + "\n" for item in records),
        encoding="utf-8",
    )


class MergeRankedOutputsTests(unittest.TestCase):
    def test_merge_uses_source_order_and_preserves_fragment_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source.jsonl"
            first = root / "first.jsonl"
            second = root / "second.jsonl"
            output = root / "output.jsonl"
            write_jsonl(source, [{"question_id": "q1"}, {"question_id": "q2"}])
            write_jsonl(first, [record("q2")])
            write_jsonl(second, [record("q1")])

            count, digest = merger.merge(source, [first, second], output)

            self.assertEqual(count, 2)
            expected = second.read_bytes() + first.read_bytes()
            self.assertEqual(output.read_bytes(), expected)
            self.assertEqual(digest, merger.file_sha256(output))

    def test_duplicate_missing_and_policy_mismatch_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source.jsonl"
            first = root / "first.jsonl"
            second = root / "second.jsonl"
            write_jsonl(source, [{"question_id": "q1"}, {"question_id": "q2"}])
            write_jsonl(first, [record("q1")])
            write_jsonl(second, [record("q1")])
            with self.assertRaisesRegex(ValueError, "repeat"):
                merger.merge(source, [first, second], root / "duplicate.jsonl")

            write_jsonl(second, [record("q3")])
            with self.assertRaisesRegex(ValueError, "coverage mismatch"):
                merger.merge(source, [first, second], root / "coverage.jsonl")

            write_jsonl(second, [record("q2", model="model-2")])
            with self.assertRaisesRegex(ValueError, "policy mismatch"):
                merger.merge(source, [first, second], root / "policy.jsonl")

    def test_required_luna_signature_rejects_missing_or_mismatched_policy(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source.jsonl"
            first = root / "first.jsonl"
            second = root / "second.jsonl"
            write_jsonl(source, [{"question_id": "q1"}, {"question_id": "q2"}])
            write_jsonl(first, [record("q1")])
            write_jsonl(second, [record("q2")])
            with self.assertRaisesRegex(ValueError, "no Luna"):
                merger.merge(
                    source,
                    [first, second],
                    root / "missing.jsonl",
                    require_luna=True,
                )

            write_jsonl(first, [record("q1", luna_model="gpt-5.6-luna")])
            write_jsonl(second, [record("q2", luna_model="different")])
            with self.assertRaisesRegex(ValueError, "policy mismatch"):
                merger.merge(
                    source,
                    [first, second],
                    root / "mismatch.jsonl",
                    require_luna=True,
                )

    def test_required_luna_signature_accepts_one_pinned_lexical_base(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source.jsonl"
            first = root / "first.jsonl"
            second = root / "second.jsonl"
            output = root / "output.jsonl"
            write_jsonl(source, [{"question_id": "q1"}, {"question_id": "q2"}])
            write_jsonl(
                first,
                [
                    record(
                        "q1",
                        luna_model="gpt-5.6-luna",
                        base_revision="lexical-sha256:one",
                    )
                ],
            )
            write_jsonl(
                second,
                [
                    record(
                        "q2",
                        luna_model="gpt-5.6-luna",
                        base_revision="lexical-sha256:one",
                    )
                ],
            )
            merger.merge(source, [first, second], output, require_luna=True)

            write_jsonl(
                second,
                [
                    record(
                        "q2",
                        luna_model="gpt-5.6-luna",
                        base_revision="lexical-sha256:two",
                    )
                ],
            )
            with self.assertRaisesRegex(ValueError, "policy mismatch"):
                merger.merge(
                    source,
                    [first, second],
                    root / "mismatch.jsonl",
                    require_luna=True,
                )

    def test_required_luna_signature_rejects_bound_mismatches(self):
        for field, value in (
            ("max_evidence_items", 9),
            ("max_obligations", 9),
            ("promoted_top_k", 6),
        ):
            with self.subTest(field=field), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                source = root / "source.jsonl"
                first = root / "first.jsonl"
                second = root / "second.jsonl"
                write_jsonl(source, [{"question_id": "q1"}, {"question_id": "q2"}])
                left = record("q1", luna_model="gpt-5.6-luna")
                right = record("q2", luna_model="gpt-5.6-luna")
                right["benchmark_diagnostics"]["luna_candidate_reranker"][field] = value
                write_jsonl(first, [left])
                write_jsonl(second, [right])
                with self.assertRaisesRegex(ValueError, "policy mismatch"):
                    merger.merge(
                        source,
                        [first, second],
                        root / "mismatch.jsonl",
                        require_luna=True,
                    )

    def test_required_luna_signature_rejects_old_fragment_without_bounds(self):
        old = record("q1", luna_model="gpt-5.6-luna")
        luna = old["benchmark_diagnostics"]["luna_candidate_reranker"]
        for field in ("max_evidence_items", "max_obligations", "promoted_top_k"):
            luna.pop(field)
        with self.assertRaisesRegex(ValueError, "signature is missing"):
            merger.ranking_signature(old, require_luna=True)


if __name__ == "__main__":
    unittest.main()
