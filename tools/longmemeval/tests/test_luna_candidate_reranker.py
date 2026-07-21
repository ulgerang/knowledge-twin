#!/usr/bin/env python3
"""Contract tests for the evidence-bound Luna candidate reranker."""

from __future__ import annotations

import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).parents[1] / "luna_candidate_reranker.py"
sys.path.insert(0, str(MODULE_PATH.parent))
SPEC = importlib.util.spec_from_file_location("luna_candidate_reranker", MODULE_PATH)
assert SPEC and SPEC.loader
reranker = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = reranker
SPEC.loader.exec_module(reranker)


class FakeProvider:
    provider_name = "fixture"
    requested_model = "fixture-model"
    provider_version = "fixture-provider-1"

    def __init__(self, outputs):
        self.outputs = iter(outputs)
        self.inputs = []

    def generate(self, reranker_input):
        self.inputs.append(reranker_input)
        return reranker.ProviderResult(next(self.outputs), 10.0)


def ranked_item(corpus_id, memory, timestamp="2023/05/29 (Mon) 09:00"):
    return {
        "corpus_id": corpus_id,
        "timestamp": timestamp,
        "text": f"[user]\n{memory}\n\n[assistant]\nAssistant text must stay private.",
    }


def source_record():
    return {
        "question_id": "q-1",
        "question": "How many projects have I led?",
        "question_date": "2023/05/30 (Tue) 23:40",
        "question_type": "multi-session",
        "answer": "two",
        "answer_session_ids": ["real-secret-b"],
        "retrieval_results": {
            "ranked_items": [
                ranked_item("real-secret-a", "I read a book."),
                ranked_item("real-secret-b", "I led a research poster project."),
                ranked_item("real-secret-c", "I organized a volunteer initiative."),
            ],
            "metrics": {"session": {"recall_all@5": 1.0}},
        },
    }


def response(*items):
    return json.dumps(
        {
            "intent": "collection",
            "aggregation": "count_distinct",
            "evidence": list(items),
        }
    )


def item(token, unit_token, strength=3, support_kind="direct"):
    return {
        "candidate_token": token,
        "support_strength": strength,
        "support_kind": support_kind,
        "event_key": "project leadership",
        "evidence_unit_token": unit_token,
    }


class LunaCandidateRerankerTests(unittest.TestCase):
    def test_candidate_boundary_covers_complete_longmemeval_space(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"] = [
            ranked_item(f"session-{index:03d}", f"I recorded memory {index}.")
            for index in range(65)
        ]

        pack = reranker.safe_candidate_pack(
            record, candidate_count=64, max_candidate_chars=1000
        )
        self.assertEqual(len(pack.provider_input.candidates), 64)
        with self.assertRaisesRegex(ValueError, "between 1 and 64"):
            reranker.safe_candidate_pack(
                record, candidate_count=65, max_candidate_chars=1000
            )

    def test_safe_boundary_excludes_gold_real_ids_and_assistant_text(self):
        original = source_record()
        changed = json.loads(json.dumps(original))
        changed["answer"] = "changed"
        changed["answer_session_ids"] = ["real-secret-a"]
        changed["question_type"] = "temporal"
        original_pack = reranker.safe_candidate_pack(
            original, candidate_count=3, max_candidate_chars=1000
        )
        changed_pack = reranker.safe_candidate_pack(
            changed, candidate_count=3, max_candidate_chars=1000
        )

        self.assertEqual(original_pack.provider_input, changed_pack.provider_input)
        prompt = reranker.reranker_prompt(original_pack.provider_input)
        self.assertNotIn("real-secret", prompt)
        self.assertNotIn("Assistant text", prompt)
        self.assertIn("c002", prompt)
        self.assertIn("each candidate_token at most once", prompt)
        self.assertIn("mutually coherent set", prompt)
        self.assertIn("largest internally coherent set", prompt)
        self.assertIn("single largest internally coherent personal-", prompt)
        self.assertIn("weak but useful same-cluster instance", prompt)
        self.assertIn("every distinct candidate session", prompt)

    def test_unknown_or_mismatched_memory_unit_token_is_rejected(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        with self.assertRaisesRegex(ValueError, "unknown token"):
            reranker.parse_response(
                response(item("c999", "c002u001")),
                pack.provider_input,
            )
        with self.assertRaisesRegex(ValueError, "belongs to another"):
            reranker.parse_response(
                response(item("c002", "c003u001")),
                pack.provider_input,
            )

    def test_valid_duplicate_token_is_consolidated_without_extra_rank_weight(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        parsed = reranker.parse_response(
            response(
                item("c002", "c002u001", 2),
                item("c002", "c002u001", 3),
            ),
            pack.provider_input,
        )
        self.assertEqual(len(parsed.evidence), 1)
        self.assertEqual(parsed.evidence[0].candidate_token, "c002")
        self.assertEqual(parsed.evidence[0].support_strength, 3)

    def test_repeat_consensus_promotes_only_shared_evidence(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                response(
                    {
                        **item("c002", "c002u001", 3),
                        "event_key": "research data analysis",
                    },
                    {
                        **item("c003", "c003u001", 2, "strong_implication"),
                        "event_key": "volunteer community work",
                    },
                ),
                response(
                    {
                        **item("c002", "c002u001", 2),
                        "event_key": "research data analysis",
                    }
                ),
            ]
        )
        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=2
        )

        self.assertEqual(ranked[:3], ["real-secret-b", "real-secret-a", "real-secret-c"])
        self.assertEqual(evidence["status"], "accepted")
        self.assertEqual(evidence["promoted_tokens"], ["c002"])
        self.assertEqual(
            evidence["consensus"]["evidence"][0]["support_strength"], 2
        )

    def test_repeated_direct_anchor_corroborates_one_attempt_direct_evidence(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                response(
                    {
                        **item("c002", "c002u001", 3),
                        "event_key": "NovaTech start date",
                    }
                ),
                response(
                    {
                        **item("c002", "c002u001", 3),
                        "event_key": "NovaTech start date",
                    },
                    {
                        **item("c003", "c003u001", 3),
                        "event_key": "professional background length",
                    },
                ),
            ]
        )

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(ranked[:2], ["real-secret-b", "real-secret-c"])
        self.assertEqual(evidence["consensus_promoted_tokens"], ["c002"])
        self.assertEqual(evidence["anchored_direct_tokens"], ["c003"])
        self.assertEqual(evidence["model_promoted_tokens"], ["c002", "c003"])

    def test_stable_repeat_membership_is_not_reduced_by_event_key_graph(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        attempt = response(
            {
                **item("c002", "c002u001", 3),
                "event_key": "research analysis",
            },
            {
                **item("c003", "c003u001", 3),
                "event_key": "volunteer initiative",
            },
        )
        provider = FakeProvider([attempt, attempt])
        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )
        self.assertEqual(ranked[:2], ["real-secret-b", "real-secret-c"])
        self.assertEqual(
            evidence["consensus_mode"], "stable-membership-intersection"
        )

    def test_unique_largest_coherent_component_recovers_variable_evidence(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        first = response(
            {
                **item("c001", "c001u001", 3),
                "event_key": "isolated product launch project",
            },
            {
                **item("c002", "c002u001", 2),
                "event_key": "class research data analysis project",
            },
        )
        second = response(
            {
                **item("c002", "c002u001", 3),
                "event_key": "marketing research class project",
            },
            {
                **item("c003", "c003u001", 1, "strong_implication"),
                "event_key": "research volunteer initiative",
            },
        )
        provider = FakeProvider([first, second])
        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(ranked[:2], ["real-secret-b", "real-secret-c"])
        self.assertEqual(
            evidence["consensus_mode"], "unique-largest-coherent-component"
        )
        self.assertEqual(evidence["promoted_tokens"], ["c002", "c003"])

    def test_single_output_preserves_the_bounded_valid_set(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                response(
                    {
                        **item("c001", "c001u001", 3),
                        "event_key": "isolated product launch",
                    },
                    {
                        **item("c002", "c002u001", 2),
                        "event_key": "research class data analysis",
                    },
                    {
                        **item("c003", "c003u001", 1, "strong_implication"),
                        "event_key": "research volunteer initiative",
                    },
                )
            ]
        )
        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )
        self.assertEqual(
            ranked[:3], ["real-secret-a", "real-secret-b", "real-secret-c"]
        )
        self.assertEqual(evidence["consensus_mode"], "single-valid-output")

    def test_two_anchor_graph_recovers_a_repeated_evidence_session(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("a", "I led the Alpha customer survey research and analysis."),
            ranked_item("b", "I presented the Alpha customer survey research dashboard."),
            ranked_item("c", "I documented the Alpha customer survey research results."),
            ranked_item("d", "I watered the balcony herbs."),
            ranked_item("e", "I repaired a bicycle tire."),
            ranked_item("f", "I visited a coastal museum."),
            ranked_item("g", "I practiced a piano sonata."),
            ranked_item("h", "I cooked a lentil soup."),
            ranked_item("i", "I photographed a lunar eclipse."),
            ranked_item("j", "I adopted a rescue cat."),
        ]
        record["answer_session_ids"] = ["a", "b", "c"]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=10, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                response(
                    item("c001", "c001u001"),
                    item("c002", "c002u001"),
                )
            ]
        )

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )

        self.assertEqual(ranked[:3], ["a", "b", "c"])
        self.assertEqual(evidence["model_promoted_tokens"], ["c001", "c002"])
        self.assertEqual(evidence["evidence_graph"]["expanded_tokens"], ["c003"])

    def test_stable_full_set_prunes_one_lexically_isolated_outlier(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("a", "I baked an almond cake recipe in my oven."),
            ranked_item("b", "I baked a chocolate cake recipe in my oven."),
            ranked_item("c", "I baked a lemon cake recipe in my oven."),
            ranked_item("d", "I baked a vanilla cake recipe in my oven."),
            ranked_item("e", "I planned a software release with my team."),
            ranked_item("f", "I watered the balcony herbs."),
            ranked_item("g", "I repaired a bicycle tire."),
            ranked_item("h", "I visited a coastal museum."),
            ranked_item("i", "I practiced a piano sonata."),
            ranked_item("j", "I adopted a rescue cat."),
        ]
        record["answer_session_ids"] = ["a", "b", "c", "d"]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=10, max_candidate_chars=1000
        )
        attempt = response(
            *(item(f"c{position:03d}", f"c{position:03d}u001") for position in range(1, 6))
        )
        provider = FakeProvider([attempt, attempt])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(ranked[:4], ["a", "b", "c", "d"])
        self.assertEqual(evidence["evidence_graph"]["pruned_tokens"], ["c005"])

    def test_two_anchor_expansion_can_recover_a_late_bounded_candidate(self):
        record = source_record()
        memories = [
            "I led the Alpha customer survey research and analysis.",
            "I presented the Alpha customer survey research dashboard.",
        ]
        memories.extend(
            f"I completed unrelated activity number {position}."
            for position in range(3, 16)
        )
        memories.append("I documented the Alpha customer survey research results.")
        record["retrieval_results"]["ranked_items"] = [
            ranked_item(f"session-{position}", memory)
            for position, memory in enumerate(memories, start=1)
        ]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=16, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [response(item("c001", "c001u001"), item("c002", "c002u001"))]
        )

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )

        self.assertEqual(evidence["evidence_graph"]["expanded_tokens"], ["c016"])
        self.assertEqual(ranked[:3], ["session-1", "session-2", "session-16"])

    def test_candidate_idf_counts_documents_not_repeated_memory_units(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"][0]["text"] = (
            "[user]\nI reviewed the Alpha survey.\n\n"
            "[user]\nI presented the Alpha survey.\n\n"
            "[user]\nI revised the Alpha survey."
        )
        pack = reranker.safe_candidate_pack(
            record, candidate_count=3, max_candidate_chars=1000
        )

        vectors = reranker.candidate_tfidf_vectors(pack.provider_input)

        self.assertTrue(vectors["c001"])
        self.assertTrue(all(value >= 0.0 for value in vectors["c001"].values()))

    def test_bounded_provider_retry_recovers_before_fallback(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                '{"not":"the required schema"}',
                response(item("c002", "c002u001")),
            ]
        )

        ranked, evidence = reranker.rerank_pack(
            pack,
            provider,
            repeat_count=1,
            min_support_strength=1,
            provider_retries=1,
        )

        self.assertEqual(ranked[0], "real-secret-b")
        self.assertEqual(evidence["status"], "accepted")
        self.assertEqual(len(evidence["provider_failures"]), 1)
        self.assertEqual(len(provider.inputs), 2)

    def test_how_many_selection_is_question_only(self):
        self.assertTrue(reranker.should_rerank("How many doctors did I visit?", "how-many-v1"))
        self.assertFalse(reranker.should_rerank("Which doctor did I visit?", "how-many-v1"))
        self.assertTrue(reranker.should_rerank("What was the total amount?", "aggregation-v1"))
        self.assertTrue(reranker.should_rerank("What is our average age?", "aggregation-v1"))
        self.assertFalse(reranker.should_rerank("Which doctor did I visit?", "aggregation-v1"))
        self.assertTrue(reranker.should_rerank("Anything", "all"))

    def test_relative_temporal_partition_is_question_only_and_stable(self):
        record = source_record()
        record["question"] = "What did I do two months ago?"
        record["question_date"] = "2023/04/01 (Sat) 16:08"
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("march", "I visited in March.", "2023/03/02 (Thu) 09:00"),
            ranked_item("february-b", "I returned in February.", "2023/02/25 (Sat) 09:00"),
            ranked_item("february-a", "I started in February.", "2023/02/01 (Wed) 09:00"),
        ]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=3, max_candidate_chars=1000
        )

        ranked, evidence = reranker.apply_temporal_candidate_partition(
            pack, list(pack.ranked_keys)
        )

        self.assertEqual(ranked, ["february-b", "february-a", "march"])
        self.assertEqual(evidence["range_policy"], "relative-months-ago-v1")
        self.assertEqual(evidence["matched_candidates"], 2)

    def test_provider_failure_and_empty_consensus_preserve_original_rank(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        invalid = FakeProvider(['{"intent":"collection"}'])
        ranked, evidence = reranker.rerank_pack(
            pack, invalid, repeat_count=1, min_support_strength=2
        )
        self.assertEqual(ranked, ["real-secret-a", "real-secret-b", "real-secret-c"])
        self.assertEqual(evidence["status"], "error")
        self.assertIn("missing or additional", evidence["error_message"])

        disjoint = FakeProvider(
            [
                response(
                    {
                        **item("c002", "c002u001"),
                        "event_key": "research data analysis",
                    }
                ),
                response(
                    {
                        **item("c003", "c003u001"),
                        "event_key": "volunteer community work",
                    }
                ),
            ]
        )
        ranked, evidence = reranker.rerank_pack(
            pack, disjoint, repeat_count=2, min_support_strength=2
        )
        self.assertEqual(ranked, ["real-secret-a", "real-secret-b", "real-secret-c"])
        self.assertEqual(evidence["status"], "empty_consensus")

    def test_bounded_memory_distributes_budget_across_user_turns(self):
        blocks = ["first " * 100, "middle " * 100, "last " * 100]
        memory, source_chars = reranker.bounded_user_memory(blocks, 300)
        supplied = memory.splitlines()
        self.assertEqual(len(supplied), 3)
        self.assertTrue(supplied[0].startswith("first"))
        self.assertTrue(supplied[1].startswith("middle"))
        self.assertTrue(supplied[2].startswith("last"))
        self.assertGreater(source_chars, len(memory))
        self.assertLessEqual(len(memory), 300)

    def test_assistant_only_candidate_is_not_sent_but_keeps_its_source_rank(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"][0]["text"] = (
            "[assistant]\nAssistant-only candidate."
        )
        pack = reranker.safe_candidate_pack(
            record, candidate_count=3, max_candidate_chars=1000
        )
        self.assertEqual(
            [candidate.candidate_token for candidate in pack.provider_input.candidates],
            ["c002", "c003"],
        )
        self.assertEqual(
            [item["corpus_id"] for item in pack.ranked_items],
            ["real-secret-a", "real-secret-b", "real-secret-c"],
        )

    def test_duplicate_corpus_ids_keep_distinct_ranked_occurrences(self):
        record = source_record()
        record["answer_session_ids"] = ["duplicate-session"]
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("duplicate-session", "I read a book."),
            ranked_item("duplicate-session", "I led the Alpha research project."),
            ranked_item("other-session", "I watered the balcony herbs."),
        ]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider([response(item("c002", "c002u001"))])

        ranked_keys, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )
        result = reranker.reranked_record(
            record,
            pack,
            ranked_keys,
            evidence,
            provider,
            candidate_count=3,
            max_candidate_chars=1000,
            repeat_count=1,
            min_support_strength=1,
            provider_retries=0,
            base_ranking_revision="lexical-sha256:fixture",
        )

        items = result["retrieval_results"]["ranked_items"]
        self.assertEqual(len(items), 3)
        self.assertEqual([entry["corpus_id"] for entry in items[:2]], [
            "duplicate-session",
            "duplicate-session",
        ])
        self.assertIn("Alpha research", items[0]["text"])
        self.assertEqual(result["retrieval_results"]["metrics"]["session"]["recall_all@1"], 1.0)
        self.assertEqual(
            result["benchmark_diagnostics"]["luna_candidate_reranker"][
                "base_ranking_revision"
            ],
            "lexical-sha256:fixture",
        )

    def test_replay_requires_exact_safe_and_versioned_evidence(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        live = FakeProvider([])
        evidence = {
            "provider": live.provider_name,
            "requested_model": live.requested_model,
            "provider_version": live.provider_version,
            "prompt_version": reranker.PROMPT_VERSION,
            "schema_version": reranker.SCHEMA_VERSION,
            "safe_input_digest": reranker.safe_input_digest(pack.provider_input),
            "attempts": [json.loads(response(item("c002", "c002u001")))],
        }
        replay = reranker.replay_provider(evidence, pack, live, 1)
        self.assertIsNotNone(replay)
        parsed = reranker.parse_response(
            replay.generate(pack.provider_input).raw_output, pack.provider_input
        )
        self.assertEqual(parsed.evidence[0].candidate_token, "c002")

        evidence["provider_version"] = "codex-cli fixture;policy=pre-lockdown"
        self.assertIsNone(reranker.replay_provider(evidence, pack, live, 1))
        evidence["provider_version"] = live.provider_version
        evidence["safe_input_digest"] = "wrong"
        self.assertIsNone(reranker.replay_provider(evidence, pack, live, 1))

    def test_partial_replay_uses_cached_attempt_before_one_live_attempt(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        live = FakeProvider([response(item("c003", "c003u001"))])
        evidence = {
            "provider": live.provider_name,
            "requested_model": live.requested_model,
            "provider_version": live.provider_version,
            "prompt_version": reranker.PROMPT_VERSION,
            "schema_version": reranker.SCHEMA_VERSION,
            "safe_input_digest": reranker.safe_input_digest(pack.provider_input),
            "attempts": [json.loads(response(item("c002", "c002u001")))],
        }
        provider = reranker.replay_provider(evidence, pack, live, 2)
        self.assertIsInstance(provider, reranker.CachedThenLiveEvidenceProvider)
        first = reranker.parse_response(
            provider.generate(pack.provider_input).raw_output, pack.provider_input
        )
        second = reranker.parse_response(
            provider.generate(pack.provider_input).raw_output, pack.provider_input
        )
        self.assertEqual(first.evidence[0].candidate_token, "c002")
        self.assertEqual(second.evidence[0].candidate_token, "c003")
        self.assertEqual(len(live.inputs), 1)

    def test_attempt_cache_ignores_rows_without_model_attempts(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "cache.jsonl"
            path.write_text(
                json.dumps(
                    {
                        "question_id": "q-not-selected",
                        "benchmark_diagnostics": {
                            "luna_candidate_reranker": {
                                "status": "not_selected",
                                "selection_policy": "aggregation-v1",
                            }
                        },
                    }
                )
                + "\n",
                encoding="utf-8",
            )

            self.assertEqual(reranker.load_attempt_cache(path), {})


if __name__ == "__main__":
    unittest.main()
