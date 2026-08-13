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


def obligation(obligation_id="o01", kind="focused_fact"):
    return {"obligation_id": obligation_id, "kind": kind}


def response(
    *items,
    obligations=None,
    intent="collection",
    aggregation="count_distinct",
):
    obligations = (
        list(obligations)
        if obligations is not None
        else ([obligation()] if items else [])
    )
    default_ids = [obligations[0]["obligation_id"]] if obligations else []
    evidence = []
    for value in items:
        value = dict(value)
        value.setdefault("obligation_ids", default_ids)
        evidence.append(value)
    return json.dumps(
        {
            "intent": intent,
            "aggregation": aggregation,
            "obligations": obligations,
            "evidence": evidence,
        }
    )


def item(
    token,
    unit_token,
    strength=3,
    support_kind="direct",
    obligation_ids=None,
):
    result = {
        "candidate_token": token,
        "support_strength": strength,
        "support_kind": support_kind,
        "event_key": "project leadership",
        "evidence_unit_token": unit_token,
    }
    if obligation_ids is not None:
        result["obligation_ids"] = list(obligation_ids)
    return result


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
        self.assertIn("question in its original language", prompt)
        self.assertIn("opaque obligations", prompt)
        self.assertIn("do not put descriptions", prompt)
        self.assertIn("Do not use comparison_side for a temporal ordering", prompt)

    def test_unknown_or_mismatched_memory_unit_token_is_rejected(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        with self.assertRaisesRegex(ValueError, "unknown token"):
            reranker.parse_response(
                response(item("c999", "c002u001")),
                pack.provider_input,
            )

    def test_unknown_obligation_is_rejected(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        with self.assertRaisesRegex(ValueError, "unknown obligation"):
            reranker.parse_response(
                response(
                    item("c002", "c002u001", obligation_ids=["o02"]),
                    obligations=[obligation("o01")],
                ),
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

    def test_duplicate_token_cannot_transfer_obligations_between_memory_units(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"][1]["text"] = (
            "[user]\nFirst source unit.\n\n[assistant]\nprivate\n\n"
            "[user]\nSecond source unit."
        )
        pack = reranker.safe_candidate_pack(
            record, candidate_count=3, max_candidate_chars=1000
        )
        attempt = response(
            item("c002", "c002u001", obligation_ids=["o01"]),
            item("c002", "c002u002", obligation_ids=["o02"]),
            obligations=[obligation("o01"), obligation("o02")],
        )
        with self.assertRaisesRegex(ValueError, "same memory-unit token"):
            reranker.parse_response(attempt, pack.provider_input)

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

    def test_one_attempt_only_evidence_is_not_promoted(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                response(item("c002", "c002u001")),
                response(
                    item("c002", "c002u001"),
                    item("c003", "c003u001"),
                ),
            ]
        )

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(
            ranked[:3], ["real-secret-b", "real-secret-a", "real-secret-c"]
        )
        self.assertEqual(evidence["promoted_tokens"], ["c002"])
        self.assertEqual(
            evidence["consensus_mode"], "stable-obligation-intersection"
        )

    def test_stable_obligations_do_not_use_event_key_or_memory_heuristics(self):
        record = source_record()
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("selected-a", "I led the Alpha survey research."),
            ranked_item("selected-b", "I presented the Alpha survey research."),
            ranked_item("filler-1", "I watered the balcony herbs."),
            ranked_item("filler-2", "I repaired a bicycle tire."),
            ranked_item("filler-3", "I cooked lentil soup."),
            ranked_item("similar-unselected", "I documented the Alpha survey research."),
        ]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=6, max_candidate_chars=1000
        )
        attempt = response(
            item("c001", "c001u001"),
            item("c002", "c002u001"),
        )
        provider = FakeProvider([attempt, attempt])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(ranked[:5], [
            "selected-a",
            "selected-b",
            "filler-1",
            "filler-2",
            "filler-3",
        ])
        self.assertEqual(evidence["evidence_graph"]["status"], "disabled")
        self.assertEqual(evidence["evidence_graph"]["expanded_tokens"], [])

    def test_obligation_ids_may_change_when_the_frame_and_coverage_agree(self):
        record = source_record()
        record["question"] = "해안 여행과 새 렌즈 도착 중 어떤 일이 먼저였나요?"
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("coast", "친구들과 해안으로 자동차 여행을 갔다."),
            ranked_item("filler-1", "발코니 식물에 물을 줬다."),
            ranked_item("filler-2", "자전거 타이어를 고쳤다."),
            ranked_item("filler-3", "렌틸 수프를 만들었다."),
            ranked_item("filler-4", "피아노를 연습했다."),
            ranked_item("lens", "새 단렌즈가 오늘 도착했다."),
        ]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=6, max_candidate_chars=1000
        )
        first = response(
            item("c001", "c001u001", obligation_ids=["o01"]),
            item("c006", "c006u001", obligation_ids=["o02"]),
            obligations=[
                obligation("o01", "comparison_side"),
                obligation("o02", "comparison_side"),
            ],
            intent="comparison",
            aggregation="ordered",
        )
        second = response(
            item("c001", "c001u001", obligation_ids=["o04"]),
            item("c006", "c006u001", obligation_ids=["o03"]),
            obligations=[
                obligation("o03", "comparison_side"),
                obligation("o04", "comparison_side"),
            ],
            intent="comparison",
            aggregation="ordered",
        )
        provider = FakeProvider([first, second])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(ranked[:2], ["coast", "lens"])
        self.assertEqual(evidence["obligation_frame_status"], "stable")
        self.assertEqual(
            evidence["obligation_coverage"]["covered_obligation_ids"],
            ["o01", "o02"],
        )

    def test_conflicting_llm_frames_preserve_the_original_rank(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        comparison = response(
            item("c002", "c002u001", obligation_ids=["o01"]),
            item("c003", "c003u001", obligation_ids=["o02"]),
            obligations=[
                obligation("o01", "comparison_side"),
                obligation("o02", "comparison_side"),
            ],
            intent="comparison",
            aggregation="ordered",
        )
        focused = response(
            item("c002", "c002u001"),
            obligations=[obligation("o01", "focused_fact")],
            intent="focused_lookup",
            aggregation="none",
        )
        provider = FakeProvider([comparison, focused])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(
            ranked, ["real-secret-a", "real-secret-b", "real-secret-c"]
        )
        self.assertEqual(evidence["status"], "unstable_obligation_frame")
        self.assertEqual(evidence["consensus_mode"], "original-rank-fallback")

    def test_multilingual_set_completion_is_driven_by_llm_obligations(self):
        record = source_record()
        record["question"] = "参加したワークショップをすべて挙げてください。"
        record["retrieval_results"]["ranked_items"] = [
            ranked_item("workshop-a", "陶芸ワークショップに参加した。"),
            ranked_item("filler-1", "植物に水をやった。"),
            ranked_item("filler-2", "自転車を修理した。"),
            ranked_item("filler-3", "スープを作った。"),
            ranked_item("filler-4", "ピアノを練習した。"),
            ranked_item("workshop-b", "文章講座のワークショップに参加した。"),
            ranked_item("workshop-c", "写真ワークショップに参加した。"),
        ]
        pack = reranker.safe_candidate_pack(
            record, candidate_count=7, max_candidate_chars=1000
        )
        obligations = [
            obligation("o01", "set_member"),
            obligation("o02", "set_member"),
            obligation("o03", "set_member"),
        ]
        attempt = response(
            item("c001", "c001u001", obligation_ids=["o01"]),
            item("c006", "c006u001", obligation_ids=["o02"]),
            item("c007", "c007u001", obligation_ids=["o03"]),
            obligations=obligations,
            intent="collection",
            aggregation="set",
        )
        provider = FakeProvider([attempt, attempt])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=1
        )

        self.assertEqual(
            ranked[:3], ["workshop-a", "workshop-b", "workshop-c"]
        )
        self.assertEqual(evidence["obligation_coverage"]["status"], "complete")

    def test_coverage_order_prefers_the_largest_marginal_obligation_gain(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        attempt = response(
            item("c001", "c001u001", obligation_ids=["o01"]),
            item("c002", "c002u001", obligation_ids=["o02"]),
            item("c003", "c003u001", obligation_ids=["o01", "o02"]),
            obligations=[
                obligation("o01", "comparison_side"),
                obligation("o02", "comparison_side"),
            ],
            intent="comparison",
            aggregation="ordered",
        )
        provider = FakeProvider([attempt])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )

        # The obligation-coverage order still prefers the largest marginal gain,
        # so c003 (covering both obligations) leads the coverage ordering.
        self.assertEqual(
            evidence["obligation_coverage"]["ordered_tokens"],
            ["c003", "c001", "c002"],
        )
        # Final promotion preserves that exact coverage order; it is not
        # silently sorted back to source rank.
        self.assertEqual(ranked[0], "real-secret-c")
        self.assertEqual(
            evidence["promoted_tokens"], ["c003", "c001", "c002"]
        )

    def test_minimum_strength_cannot_leave_a_required_obligation_uncovered(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        attempt = response(
            item("c002", "c002u001", 3, obligation_ids=["o01"]),
            item("c003", "c003u001", 1, obligation_ids=["o02"]),
            obligations=[
                obligation("o01", "set_member"),
                obligation("o02", "set_member"),
            ],
        )
        provider = FakeProvider([attempt, attempt])

        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=2, min_support_strength=2
        )

        self.assertEqual(
            ranked, ["real-secret-a", "real-secret-b", "real-secret-c"]
        )
        self.assertEqual(evidence["status"], "incomplete_min_strength_coverage")
        self.assertEqual(
            evidence["obligation_coverage"]["uncovered_obligation_ids"], ["o02"]
        )

    def test_single_output_preserves_the_bounded_valid_set(self):
        pack = reranker.safe_candidate_pack(
            source_record(), candidate_count=3, max_candidate_chars=1000
        )
        provider = FakeProvider(
            [
                response(
                    item("c001", "c001u001", 3),
                    item("c002", "c002u001", 2),
                    item("c003", "c003u001", 1, "strong_implication"),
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

    def test_all_selection_policy_is_language_neutral(self):
        self.assertTrue(reranker.should_rerank("몇 번 방문했나요?", "all"))
        self.assertTrue(reranker.should_rerank("何をしましたか？", "all"))
        with self.assertRaisesRegex(ValueError, "unsupported selection policy"):
            reranker.should_rerank("How many doctors did I visit?", "aggregation-v1")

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

        frozen_replay = reranker.replay_provider(evidence, pack, live, 1)
        self.assertIsNotNone(frozen_replay)
        ranked, run_evidence = reranker.rerank_pack(
            pack,
            frozen_replay,
            repeat_count=1,
            min_support_strength=1,
        )
        self.assertEqual(ranked[0], "real-secret-b")
        self.assertEqual(run_evidence["status"], "accepted")
        self.assertEqual(
            run_evidence["obligation_coverage"]["covered_obligation_ids"],
            ["o01"],
        )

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

    # --- Schema v4 capacity experiments -------------------------------------
    # See docs/architecture/longmemeval-obligation-reranker-next-steps.md
    # experiment 1: separate evidence-window capacity from displayed top-k.
    # The v3 cap (5 evidence items, 5 obligations) made questions with six
    # gold sessions mathematically unrepresentable. v4 raises both bounds to
    # ten while the displayed top-five/two-ten semantics are preserved by
    # PROMOTED_TOP_K.

    @staticmethod
    def _capacity_record(candidate_count):
        """Build a record with ``candidate_count`` distinct ranked items."""
        return {
            "question_id": "q-capacity",
            "question": "List every workshop I attended.",
            "question_date": "2023/05/30 (Tue) 23:40",
            "question_type": "multi-session",
            "answer": "ignored",
            "answer_session_ids": ["ignored"],
            "retrieval_results": {
                "ranked_items": [
                    ranked_item(
                        f"session-{index:02d}",
                        f"I attended workshop number {index}.",
                        timestamp=f"2023/0{(index % 9) + 1}/0{(index % 28) + 1} (Mon) 09:00",
                    )
                    for index in range(candidate_count)
                ],
                "metrics": {"session": {"recall_all@5": 1.0}},
            },
        }

    def test_schema_v4_accepts_six_distinct_obligations(self):
        record = self._capacity_record(8)
        pack = reranker.safe_candidate_pack(
            record, candidate_count=8, max_candidate_chars=1000
        )
        six_obligations = [
            obligation(f"o0{index}", "set_member") for index in range(1, 7)
        ]
        attempt = response(
            *[
                item(
                    f"c00{index}",
                    f"c00{index}u001",
                    obligation_ids=[f"o0{index}"],
                )
                for index in range(1, 7)
            ],
            obligations=six_obligations,
            intent="collection",
            aggregation="set",
        )
        provider = FakeProvider([attempt])
        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )
        self.assertEqual(evidence["status"], "accepted")
        self.assertEqual(
            evidence["obligation_coverage"]["status"], "complete"
        )
        # All six evidence sessions are representable, but only five can be
        # promoted into the displayed top-five window.
        self.assertEqual(
            evidence["promoted_tokens"],
            ["c001", "c002", "c003", "c004", "c005"],
        )

    def test_schema_v4_accepts_ten_evidence_items_and_obligations(self):
        record = self._capacity_record(12)
        pack = reranker.safe_candidate_pack(
            record, candidate_count=12, max_candidate_chars=1000
        )
        ten_obligations = [
            obligation(f"o{index:02d}", "set_member") for index in range(1, 11)
        ]
        attempt = response(
            *[
                item(
                    f"c{index:03d}",
                    f"c{index:03d}u001",
                    obligation_ids=[f"o{index:02d}"],
                )
                for index in range(1, 11)
            ],
            obligations=ten_obligations,
            intent="collection",
            aggregation="set",
        )
        # parse_response must accept all ten items rather than rejecting them
        # the way schema v3 did.
        parsed = reranker.parse_response(attempt, pack.provider_input)
        self.assertEqual(len(parsed.evidence), 10)
        self.assertEqual(len(parsed.obligations), 10)

    def test_schema_v4_still_rejects_eleven_obligations_and_evidence(self):
        record = self._capacity_record(12)
        pack = reranker.safe_candidate_pack(
            record, candidate_count=12, max_candidate_chars=1000
        )
        eleven_obligations = [
            obligation(f"o{index:02d}", "set_member") for index in range(1, 12)
        ]
        attempt = response(
            *[
                item(
                    f"c{index:03d}",
                    f"c{index:03d}u001",
                    obligation_ids=[f"o{index:02d}"],
                )
                for index in range(1, 12)
            ],
            obligations=eleven_obligations,
            intent="collection",
            aggregation="set",
        )
        with self.assertRaisesRegex(ValueError, "at most 10"):
            reranker.parse_response(attempt, pack.provider_input)

    def test_promoted_top_k_still_limits_displayed_ranks_to_five(self):
        # PROMOTED_TOP_K remains decoupled from the larger evidence window.
        self.assertEqual(reranker.PROMOTED_TOP_K, 5)
        record = self._capacity_record(12)
        pack = reranker.safe_candidate_pack(
            record, candidate_count=12, max_candidate_chars=1000
        )
        eight_obligations = [
            obligation(f"o{index:02d}", "set_member") for index in range(1, 9)
        ]
        attempt = response(
            *[
                item(
                    f"c{index:03d}",
                    f"c{index:03d}u001",
                    obligation_ids=[f"o{index:02d}"],
                )
                for index in range(1, 9)
            ],
            obligations=eight_obligations,
            intent="collection",
            aggregation="set",
        )
        provider = FakeProvider([attempt])
        ranked, evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )
        self.assertEqual(evidence["status"], "accepted")
        # Eight distinct obligations are all covered by the consensus.
        self.assertEqual(
            len(evidence["obligation_coverage"]["covered_obligation_ids"]), 8
        )
        self.assertEqual(len(evidence["promoted_tokens"]), 5)
        self.assertEqual(
            evidence["promoted_tokens"],
            ["c001", "c002", "c003", "c004", "c005"],
        )
        self.assertEqual(ranked[:5], ["session-00", "session-01", "session-02",
                                      "session-03", "session-04"])

    def test_deterministic_tie_break_at_higher_capacity(self):
        # With v4 capacity, two items with equal marginal obligation gain must
        # still resolve by (support_strength desc, is_direct, source_rank asc).
        record = self._capacity_record(6)
        pack = reranker.safe_candidate_pack(
            record, candidate_count=6, max_candidate_chars=1000
        )
        attempt = response(
            item("c001", "c001u001", strength=2, obligation_ids=["o01"]),
            item("c002", "c002u001", strength=3, obligation_ids=["o02"]),
            item("c003", "c003u001", strength=3, obligation_ids=["o01", "o02"]),
            obligations=[
                obligation("o01", "set_member"),
                obligation("o02", "set_member"),
            ],
            intent="collection",
            aggregation="set",
        )
        provider = FakeProvider([attempt])
        evidence = reranker.rerank_pack(
            pack, provider, repeat_count=1, min_support_strength=1
        )[1]
        ordered = evidence["obligation_coverage"]["ordered_tokens"]
        # c003 covers both obligations first; then c002 (strength 3) before
        # c001 (strength 2) because the deterministic tie-break prefers the
        # higher support strength at equal remaining marginal gain (zero).
        self.assertEqual(ordered[0], "c003")
        self.assertEqual(ordered[1], "c002")
        self.assertEqual(ordered[2], "c001")
        ranked = reranker.rerank_pack(
            pack, FakeProvider([attempt]), repeat_count=1, min_support_strength=1
        )[0]
        self.assertEqual(ranked[:3], ["session-02", "session-01", "session-00"])

    def test_codex_evidence_provider_is_real_and_tool_locked_without_calling_it(self):
        self.assertTrue(issubclass(reranker.CodexEvidenceProvider, reranker.CodexCliJsonProvider))
        self.assertEqual(reranker.DEFAULT_MODEL, "gpt-5.6-luna")
        provider = object.__new__(reranker.CodexEvidenceProvider)
        provider.executable = "codex"
        provider.requested_model = reranker.DEFAULT_MODEL
        provider.reasoning_effort = "high"
        provider.schema_path = reranker.DEFAULT_SCHEMA
        command = provider.command(Path("/tmp/output.json"), Path("/tmp/empty"))
        self.assertIn("gpt-5.6-luna", command)
        self.assertIn("read-only", command)
        self.assertIn("--ephemeral", command)

    def test_v3_evidence_cache_is_rejected_under_v4_schema(self):
        # The schema/prompt/consensus/fusion versions are bumped together, so a
        # v3 attempt cache must NOT be replayable as if it were current. The
        # replay match is keyed on schema_version, so a stale value is rejected
        # before any provider call.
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
        self.assertIsNotNone(reranker.replay_provider(evidence, pack, live, 1))

        evidence["schema_version"] = "luna-candidate-evidence-v3"
        self.assertIsNone(reranker.replay_provider(evidence, pack, live, 1))

        evidence["schema_version"] = reranker.SCHEMA_VERSION
        evidence["prompt_version"] = "luna-candidate-evidence-v8"
        self.assertIsNone(reranker.replay_provider(evidence, pack, live, 1))


if __name__ == "__main__":
    unittest.main()
