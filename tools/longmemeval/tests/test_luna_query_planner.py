#!/usr/bin/env python3
"""Contract tests for the schema-bound Luna query planner."""

from __future__ import annotations

import importlib.util
import json
import sys
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).parents[1] / "luna_query_planner.py"
sys.path.insert(0, str(MODULE_PATH.parent))
SPEC = importlib.util.spec_from_file_location("luna_query_planner", MODULE_PATH)
assert SPEC and SPEC.loader
planner = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = planner
SPEC.loader.exec_module(planner)


class FakeProvider:
    provider_name = "fixture"
    requested_model = "fixture-model"
    provider_version = "fixture-provider-1"

    def __init__(self, outputs):
        self.outputs = iter(outputs)
        self.calls = []

    def generate(self, planner_input):
        self.calls.append(planner_input)
        return planner.ProviderResult(next(self.outputs), 12.5)


def source_record():
    return {
        "question_id": "opaque-q-1",
        "question": "How many projects have I led or am currently leading?",
        "question_date": "2023/05/30 (Tue) 23:40",
        "question_type": "multi-session",
        "answer": "four",
        "answer_session_ids": ["secret-evidence"],
        "haystack_sessions": [[{"role": "user", "content": "secret"}]],
        "retrieval_results": {"metrics": {"recall_all@5": 0.0}},
    }


def valid_output(aspect="I led or managed a project or organized activity"):
    return json.dumps(
        {
            "intent": "collection",
            "aggregation": "count_distinct",
            "event_time_required": False,
            "retrieval_aspects": [aspect],
        }
    )


class LunaQueryPlannerTests(unittest.TestCase):
    def test_safe_boundary_ignores_corpus_and_every_benchmark_label(self):
        original = source_record()
        changed = json.loads(json.dumps(original))
        changed["question_type"] = "temporal-reasoning"
        changed["answer"] = "changed"
        changed["answer_session_ids"] = ["different"]
        changed["haystack_sessions"] = [[{"role": "assistant", "content": "changed"}]]
        changed["retrieval_results"] = {"metrics": {"recall_all@5": 1.0}}

        original_input = planner.safe_planner_input(original)
        changed_input = planner.safe_planner_input(changed)
        self.assertEqual(original_input, changed_input)
        self.assertEqual(
            planner.safe_input_digest(original_input),
            planner.safe_input_digest(changed_input),
        )

    def test_valid_plan_is_normalized_and_bounded(self):
        plan = planner.parse_plan(valid_output("  I led   a project  "))
        self.assertEqual(plan.intent, "collection")
        self.assertEqual(plan.aggregation, "count_distinct")
        self.assertEqual(plan.retrieval_aspects, ("I led a project",))

        invalid = json.loads(valid_output())
        invalid["retrieval_aspects"] = [f"aspect-{index}" for index in range(5)]
        with self.assertRaisesRegex(ValueError, "1..4"):
            planner.validate_plan(invalid)

    def test_additional_properties_and_duplicate_aspects_are_rejected(self):
        invalid = json.loads(valid_output())
        invalid["answer"] = "four"
        with self.assertRaisesRegex(ValueError, "additional"):
            planner.validate_plan(invalid)

        duplicate = json.loads(valid_output())
        duplicate["retrieval_aspects"] = ["I led a project", " i led a project "]
        with self.assertRaisesRegex(ValueError, "distinct"):
            planner.validate_plan(duplicate)

    def test_stable_repeats_are_accepted_with_digest_evidence(self):
        planner_input = planner.safe_planner_input(source_record())
        provider = FakeProvider([valid_output(), valid_output()])
        artifact = planner.plan_artifact(planner_input, provider, repeat_count=2)

        self.assertEqual(artifact["status"], "accepted")
        self.assertEqual(artifact["plan"]["aggregation"], "count_distinct")
        self.assertEqual(len(set(artifact["planner_evidence"]["output_digests"])), 1)
        self.assertEqual(len(artifact["planner_evidence"]["attempt_plans"]), 2)
        self.assertEqual(provider.calls, [planner_input, planner_input])

    def test_unstable_or_invalid_output_falls_back_without_a_plan(self):
        planner_input = planner.safe_planner_input(source_record())
        unstable = FakeProvider(
            [valid_output("first aspect"), valid_output("second aspect")]
        )
        artifact = planner.plan_artifact(planner_input, unstable, repeat_count=2)
        self.assertEqual(artifact["status"], "unstable")
        self.assertIsNone(artifact["plan"])
        self.assertEqual(
            [
                item["retrieval_aspects"][0]
                for item in artifact["planner_evidence"]["attempt_plans"]
            ],
            ["first aspect", "second aspect"],
        )

        invalid = FakeProvider(['{"intent":"collection"}'])
        artifact = planner.plan_artifact(planner_input, invalid)
        self.assertEqual(artifact["status"], "error")
        self.assertIsNone(artifact["plan"])
        self.assertEqual(artifact["planner_evidence"]["error_type"], "ValueError")

    def test_codex_command_is_ephemeral_read_only_and_model_pinned(self):
        provider = object.__new__(planner.CodexCliProvider)
        provider.executable = "codex"
        provider.requested_model = "gpt-5.6-luna"
        provider.reasoning_effort = "low"
        provider.schema_path = Path("/tmp/schema.json")
        command = provider.command(Path("/tmp/output.json"), Path("/tmp/empty"))

        self.assertEqual(planner.DEFAULT_MODEL, "gpt-5.6-luna")
        self.assertIn("gpt-5.6-luna", command)
        self.assertIn("read-only", command)
        self.assertIn("--ephemeral", command)
        self.assertIn("--ignore-user-config", command)
        self.assertIn("--ignore-rules", command)
        self.assertIn("--strict-config", command)
        self.assertIn('approval_policy="never"', command)
        self.assertIn("mcp_servers={}", command)
        disabled = {
            command[position + 1]
            for position, value in enumerate(command[:-1])
            if value == "--disable"
        }
        self.assertEqual(disabled, set(planner.DISABLED_FEATURES))
        self.assertIn("apps", disabled)
        self.assertIn("plugins", disabled)
        self.assertIn("shell_tool", disabled)
        self.assertIn("unified_exec", disabled)
        self.assertNotIn("danger-full-access", command)


if __name__ == "__main__":
    unittest.main()
