#!/usr/bin/env python3
"""Focused contract tests for the BEAM public-API adapter."""

from __future__ import annotations

import importlib.util
import json
import unittest
from pathlib import Path


MODULE_PATH = Path(__file__).parents[1] / "run_retrieval.py"
SPEC = importlib.util.spec_from_file_location("beam_runner", MODULE_PATH)
assert SPEC and SPEC.loader
runner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(runner)


class FakeClient:
    def __init__(self) -> None:
        self.events: list[dict] = []
        self.batches: list[dict] = []
        self.queries: list[dict] = []
        self.query_result: dict = {"results": []}
        self.lens_runs: list[dict] = []
        self.claim_posts: list[dict] = []
        self.coverage_posts: list[dict] = []
        self.finalize_posts: list[dict] = []
        self.working_memory_calls: list[dict] = []
        # token -> list of entity_ids that mention it. Drives claims ranking.
        self.token_entities: dict[str, list[str]] = {}
        self._next_seq = 1

    def post(self, path: str, payload: dict) -> dict:
        if path == "/v1/events/batch":
            self.batches.append(payload)
            self.events.extend(payload["submissions"])
            receipts = []
            for submission in payload["submissions"]:
                event_id = submission["envelope"]["event_id"]
                receipts.append(
                    {
                        "event_id": event_id,
                        "ledger_sequence": self._next_seq,
                        "duplicate": False,
                    }
                )
                self._next_seq += 1
            return {"receipts": receipts}
        if path == "/v1/query":
            self.queries.append(payload)
            return self.query_result
        if path == "/v1/candidate-projections/lens-runs":
            self.lens_runs.append(payload)
            return {"accepted": True}
        if path == "/v1/candidate-projections/claims":
            self.claim_posts.append(payload)
            return {"projected_ledger_seq": payload["request"]["projected_ledger_seq"]}
        if path == "/v1/candidate-projections/lens-runs/coverage":
            self.coverage_posts.append(payload)
            return {"accepted": True}
        if path == "/v1/candidate-projections/lens-runs/finalize":
            self.finalize_posts.append(payload)
            return {"accepted": True}
        if path == "/v1/working-memory":
            self.working_memory_calls.append(payload)
            token = payload["selector"]["endpoint"]["value"]
            entities = self.token_entities.get(token, [])
            return {
                "completeness": "complete",
                "lens_completeness": [{"is_stale": False}],
                "truncated": False,
                "claims": [
                    {"entity_id": entity, "evidence": [{}]} for entity in entities
                ],
            }
        raise AssertionError(path)


def make_batches() -> list[dict]:
    """A minimal 2-batch chat with 3 turn-groups and known message ids."""
    return [
        {
            "batch_number": 1,
            "time_anchor": None,
            "turns": [
                [
                    {
                        "role": "user",
                        "id": 0,
                        "time_anchor": "March-15-2024",
                        "index": "1,1",
                        "question_type": "main_question",
                        "content": "I started a Flask budget tracker project.",
                    },
                    {
                        "role": "assistant",
                        "id": 1,
                        "content": "Great! Let's plan your project structure.",
                    },
                ],
                [
                    {
                        "role": "user",
                        "id": 2,
                        "question_type": "followup_question",
                        "content": "How do I set up the database?",
                    },
                    {
                        "role": "assistant",
                        "id": 3,
                        "content": "Use SQLite with Flask-SQLAlchemy.",
                    },
                ],
            ],
        },
        {
            "batch_number": 2,
            "time_anchor": None,
            "turns": [
                [
                    {
                        "role": "user",
                        "id": 4,
                        "time_anchor": "April-05-2024",
                        "index": "2,1",
                        "question_type": "main_question",
                        "content": "I deployed the app to Heroku.",
                    },
                    {
                        "role": "assistant",
                        "id": 5,
                        "content": "Heroku is a solid choice for deployment.",
                    },
                ],
            ],
        },
    ]


def make_probing_questions() -> dict:
    return {
        "information_extraction": [
            {
                "question": "When does my first sprint end?",
                "answer": "March 29",
                "source_chat_ids": [0, 2],
                "rubric": ["Mentions March 29"],
            },
        ],
        "contradiction_resolution": [
            {
                "question": "Have I used Flask?",
                "ideal_answer": "Yes.",
                "source_chat_ids": {"first_statement": [4], "second_statement": [0]},
                "rubric": ["Yes"],
            },
        ],
        "abstention": [
            {
                "question": "What is my background?",
                "ideal_response": "No information.",
                "abstention_type": "unavailable_information",
                "rubric": ["No information"],
            },
        ],
    }


class TimeAnchorTests(unittest.TestCase):
    def test_parse_month_day_year(self):
        dt = runner.parse_time_anchor("March-15-2024")
        self.assertEqual(dt.year, 2024)
        self.assertEqual(dt.month, 3)
        self.assertEqual(dt.day, 15)

    def test_parse_case_insensitive_month(self):
        dt = runner.parse_time_anchor("april-05-2024")
        self.assertEqual(dt.month, 4)
        self.assertEqual(dt.day, 5)

    def test_invalid_anchor_raises(self):
        with self.assertRaises(ValueError):
            runner.parse_time_anchor("2024-03-15")

    def test_unknown_month_raises(self):
        with self.assertRaises(ValueError):
            runner.parse_time_anchor("Xyzember-15-2024")


class FlattenSourceChatIdsTests(unittest.TestCase):
    def test_list_shape(self):
        self.assertEqual(runner.flatten_source_chat_ids([4, 60, 116]), [4, 60, 116])

    def test_dict_shape_contradiction(self):
        result = runner.flatten_source_chat_ids(
            {"first_statement": [58], "second_statement": [24]}
        )
        self.assertEqual(sorted(result), [24, 58])

    def test_dict_shape_temporal(self):
        result = runner.flatten_source_chat_ids(
            {"first_event": [2], "second_event": [0]}
        )
        self.assertEqual(sorted(result), [0, 2])

    def test_dict_shape_knowledge_update(self):
        result = runner.flatten_source_chat_ids(
            {"original_info": [86], "updated_info": [114]}
        )
        self.assertEqual(sorted(result), [86, 114])

    def test_none_returns_empty(self):
        self.assertEqual(runner.flatten_source_chat_ids(None), [])

    def test_missing_key_returns_empty(self):
        self.assertEqual(runner.flatten_source_chat_ids([]), [])


class TurnGroupTests(unittest.TestCase):
    def test_build_turn_groups_count(self):
        groups = runner.build_turn_groups(make_batches())
        self.assertEqual(len(groups), 3)

    def test_build_turn_groups_batch_anchor(self):
        groups = runner.build_turn_groups(make_batches())
        self.assertEqual(groups[0][2], "March-15-2024")
        self.assertEqual(groups[2][2], "April-05-2024")

    def test_transcript_for_group_has_roles(self):
        groups = runner.build_turn_groups(make_batches())
        transcript = runner.transcript_for_group(groups[0][1])
        self.assertIn("[user]", transcript)
        self.assertIn("[assistant]", transcript)
        self.assertIn("Flask budget tracker", transcript)


class MessageMappingTests(unittest.TestCase):
    def test_message_ids_map_to_entities(self):
        msg_to_entity, _, _ = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        # All 6 message ids present
        self.assertEqual(set(msg_to_entity.keys()), {0, 1, 2, 3, 4, 5})
        # Messages 0 and 1 share the same entity (same turn-group)
        self.assertEqual(msg_to_entity[0], msg_to_entity[1])
        # Messages 4 and 5 share the same entity (different group)
        self.assertEqual(msg_to_entity[4], msg_to_entity[5])
        # Group 0 and group 2 have different entities
        self.assertNotEqual(msg_to_entity[0], msg_to_entity[4])


class GoldResolutionTests(unittest.TestCase):
    def test_gold_entities_from_list(self):
        msg_to_entity, _, _ = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        gold = runner.gold_entities([0, 2], msg_to_entity)
        self.assertEqual(len(gold), 2)

    def test_gold_entities_from_dict_flattened(self):
        msg_to_entity, _, _ = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        flat = runner.flatten_source_chat_ids(
            {"first_statement": [4], "second_statement": [0]}
        )
        gold = runner.gold_entities(flat, msg_to_entity)
        self.assertEqual(len(gold), 2)

    def test_gold_entities_empty_for_unknown(self):
        msg_to_entity, _, _ = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        gold = runner.gold_entities([999], msg_to_entity)
        self.assertEqual(gold, set())


class RetrievalMetricsTests(unittest.TestCase):
    def test_perfect_recall(self):
        gold = {"a", "b"}
        ranked = ["a", "b", "c", "d"]
        metrics = runner.retrieval_metrics(ranked, gold)
        self.assertEqual(metrics["recall_all@5"], 1.0)
        self.assertEqual(metrics["recall_any@1"], 1.0)
        self.assertAlmostEqual(metrics["ndcg_any@5"], 1.0, places=6)

    def test_partial_recall(self):
        gold = {"a", "b"}
        ranked = ["c", "a", "d", "b"]
        metrics = runner.retrieval_metrics(ranked, gold)
        self.assertEqual(metrics["recall_any@1"], 0.0)
        self.assertEqual(metrics["recall_any@3"], 1.0)
        self.assertEqual(metrics["recall_all@5"], 1.0)

    def test_empty_gold(self):
        metrics = runner.retrieval_metrics(["a", "b"], set())
        self.assertEqual(metrics["recall_all@5"], 0.0)


class AnswerFieldTests(unittest.TestCase):
    def test_information_extraction_uses_answer(self):
        self.assertEqual(
            runner.answer_field_for_type("information_extraction"), "answer"
        )

    def test_abstention_uses_ideal_response(self):
        self.assertEqual(runner.answer_field_for_type("abstention"), "ideal_response")

    def test_summarization_uses_ideal_summary(self):
        self.assertEqual(runner.answer_field_for_type("summarization"), "ideal_summary")

    def test_contradiction_uses_ideal_answer(self):
        self.assertEqual(
            runner.answer_field_for_type("contradiction_resolution"), "ideal_answer"
        )

    def test_instruction_following_has_no_answer(self):
        self.assertIsNone(runner.answer_field_for_type("instruction_following"))

    def test_preference_following_has_no_answer(self):
        self.assertIsNone(runner.answer_field_for_type("preference_following"))


class IngestChatTests(unittest.TestCase):
    def test_ingest_posts_space_scope_and_groups(self):
        client = FakeClient()
        ingested = runner.ingest_chat(
            client, "100K", "1", make_batches(), batch_size=32
        )
        event_types = [e["envelope"]["event"]["type"] for e in client.events]
        self.assertIn("space_registered", event_types)
        self.assertIn("scope_created", event_types)
        self.assertEqual(event_types.count("entity_registered"), 3)
        self.assertEqual(event_types.count("entity_state_facet_set"), 3)

    def test_ingest_entity_count(self):
        client = FakeClient()
        ingested = runner.ingest_chat(
            client, "100K", "1", make_batches(), batch_size=32
        )
        self.assertEqual(len(ingested.entity_to_group_id), 3)

    def test_ingest_transcripts_nonempty(self):
        client = FakeClient()
        ingested = runner.ingest_chat(
            client, "100K", "1", make_batches(), batch_size=32
        )
        for transcript in ingested.group_to_transcript.values():
            self.assertTrue(transcript.strip())


class ProcessQuestionTests(unittest.TestCase):
    def test_information_extraction_retrieval(self):
        client = FakeClient()
        _, group_to_transcript, group_to_timestamp = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        # Simulate the API returning the entity for group 0 (message id 0)
        key = runner.chat_key("100K", "1")
        group0_entity = runner.stable_uuid("group", key, "0")
        client.query_result = {"results": [{"entity_id": group0_entity}]}
        record = runner.process_question(
            client,
            "100K",
            "1",
            "information_extraction",
            0,
            {
                "question": "When does my sprint end?",
                "answer": "March 29",
                "source_chat_ids": [0],
            },
            {
                0: group0_entity,
                1: group0_entity,
                2: runner.stable_uuid("group", key, "1"),
            },
            group_to_transcript,
            group_to_timestamp,
            top_k=5,
            ingest_elapsed_ms=10.0,
            ingest_skipped=False,
        )
        self.assertEqual(record["question_type"], "information_extraction")
        self.assertEqual(record["answer"], "March 29")
        self.assertFalse(record.get("abstention"))
        self.assertGreater(len(record["retrieval_results"]["ranked_items"]), 0)
        self.assertIn("recall_any@1", record["retrieval_results"]["metrics"]["session"])

    def test_abstention_excluded_from_metrics(self):
        client = FakeClient()
        _, group_to_transcript, group_to_timestamp = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        record = runner.process_question(
            client,
            "100K",
            "1",
            "abstention",
            0,
            {"question": "What is my background?", "ideal_response": "No info."},
            {},
            group_to_transcript,
            group_to_timestamp,
            top_k=5,
            ingest_elapsed_ms=0.0,
            ingest_skipped=False,
        )
        self.assertTrue(record.get("abstention"))
        self.assertEqual(record["retrieval_results"]["metrics"]["session"], {})

    def test_gold_uses_dict_source_chat_ids(self):
        client = FakeClient()
        msg_to_entity, group_to_transcript, group_to_timestamp = (
            runner.message_ids_to_entities("100K", "1", make_batches())
        )
        key = runner.chat_key("100K", "1")
        # Simulate API returning group 2 entity (contains message id 4)
        group2_entity = runner.stable_uuid("group", key, "2")
        client.query_result = {"results": [{"entity_id": group2_entity}]}
        record = runner.process_question(
            client,
            "100K",
            "1",
            "contradiction_resolution",
            0,
            {
                "question": "Have I used Flask?",
                "ideal_answer": "Yes.",
                "source_chat_ids": {"first_statement": [4], "second_statement": [0]},
            },
            msg_to_entity,
            group_to_transcript,
            group_to_timestamp,
            top_k=5,
            ingest_elapsed_ms=0.0,
            ingest_skipped=False,
        )
        metrics = record["retrieval_results"]["metrics"]["session"]
        # Group 2 (message 4) is in gold and was retrieved
        self.assertEqual(metrics["recall_any@1"], 1.0)


class LoadCompletedOutputTests(unittest.TestCase):
    def test_resume_skips_abstention_in_aggregate(self):
        import tempfile

        with tempfile.NamedTemporaryFile(
            mode="w", suffix=".jsonl", delete=False, encoding="utf-8"
        ) as f:
            f.write(
                json.dumps(
                    {
                        "question_id": "beam-100K-1-abstention-0",
                        "abstention": True,
                        "retrieval_results": {"metrics": {"session": {}}},
                    }
                )
                + "\n"
            )
            f.write(
                json.dumps(
                    {
                        "question_id": "beam-100K-1-information_extraction-0",
                        "retrieval_results": {
                            "metrics": {"session": {"recall_all@5": 1.0}}
                        },
                    }
                )
                + "\n"
            )
            path = Path(f.name)
        try:
            completed, aggregate = runner.load_completed_output(path)
            self.assertEqual(len(completed), 2)
            self.assertEqual(len(aggregate), 1)
            self.assertAlmostEqual(aggregate[0]["recall_all@5"], 1.0)
        finally:
            path.unlink()


class ManifestTests(unittest.TestCase):
    def test_manifest_isolated_from_longmemeval(self):
        m = runner.manifest()
        self.assertEqual(m["pack_id"], "benchmark.beam")
        self.assertEqual(m["profiles"], ["beam.conversation"])
        self.assertNotIn("longmemeval", m["pack_id"])
        self.assertNotIn("lme:", m["namespace_prefixes"])

    def test_manifest_declares_token_mention_lens(self):
        m = runner.manifest()
        claim_lens = [l for l in m["lenses"] if l["lens_id"] == "beam:token-mention"]
        self.assertEqual(len(claim_lens), 1)
        lens = claim_lens[0]
        self.assertEqual(lens["lens_id"], "beam:token-mention")
        self.assertEqual(lens["lens_version"], "beam:token-mention-v1")
        self.assertEqual(lens["execution_kind"], "external_projection")
        self.assertEqual(lens["source_facets"], ["beam:transcript"])
        self.assertEqual(lens["output_predicates"], ["beam:mentions-token"])
        self.assertEqual(lens["max_claims_per_slice"], 64)

    def test_manifest_declares_typed_fact_lens(self):
        m = runner.manifest()
        fact_lens = [l for l in m["lenses"] if l["lens_id"] == "compat:typed-fact"]
        self.assertEqual(len(fact_lens), 1)
        lens = fact_lens[0]
        self.assertEqual(lens["lens_version"], "compat:v1")
        self.assertEqual(lens["execution_kind"], "deterministic")
        self.assertEqual(lens["source_facets"], ["beam:transcript"])
        self.assertIn("beam:uses_tool", lens["output_predicates"])
        self.assertIn("beam:preference_rule", lens["output_predicates"])
        # fact_predicates and fact_inference_policy must be declared.
        self.assertTrue(m.get("fact_predicates"))
        self.assertIsNotNone(m.get("fact_inference_policy"))


class NormalizedTokensTests(unittest.TestCase):
    def test_lowercases_and_splits(self):
        self.assertEqual(
            runner.normalized_tokens("Flask-SQLAlchemy v3.0!"),
            ["flask", "sqlalchemy", "v3", "0"],
        )

    def test_empty_string(self):
        self.assertEqual(runner.normalized_tokens(""), [])


class TranscriptSlicesTests(unittest.TestCase):
    def test_user_turn_byte_spans(self):
        messages = [
            {"role": "user", "content": "abc"},
            {"role": "assistant", "content": "def"},
        ]
        transcript, slices = runner.transcript_and_user_turn_slices(messages)
        # Only user content is sliced.
        self.assertEqual(len(slices), 1)
        start, end, text = slices[0]
        self.assertEqual(text, "abc")
        # The slice must point at "abc" within the assembled transcript.
        self.assertEqual(transcript.encode("utf-8")[start:end], b"abc")

    def test_multiple_user_turns(self):
        messages = [
            {"role": "user", "content": "first"},
            {"role": "assistant", "content": "ok"},
            {"role": "user", "content": "second"},
        ]
        transcript, slices = runner.transcript_and_user_turn_slices(messages)
        self.assertEqual(len(slices), 2)
        for start, end, text in slices:
            self.assertEqual(
                transcript.encode("utf-8")[start:end], text.encode("utf-8")
            )

    def test_matches_legacy_transcript_for_group(self):
        messages = [
            {"role": "user", "content": "Hello"},
            {"role": "assistant", "content": "Hi there"},
        ]
        self.assertEqual(
            runner.transcript_for_group(messages),
            runner.transcript_and_user_turn_slices(messages)[0],
        )


class IngestReceiptsTests(unittest.TestCase):
    def test_ingest_extracts_boundary_and_transcript_sources(self):
        client = FakeClient()
        ingested = runner.ingest_chat(
            client, "100K", "1", make_batches(), batch_size=32
        )
        # 2 system events + 3 groups × 2 events = 8 events posted.
        self.assertEqual(len(client.events), 8)
        # boundary is the max ledger_sequence across all receipts.
        self.assertEqual(ingested.boundary, 8)
        # Each turn-group entity has a transcript source mapped to its ledger seq.
        key = runner.chat_key("100K", "1")
        group0 = runner.stable_uuid("group", key, "0")
        self.assertIn(group0, ingested.transcript_sources)
        source_seq, slices = ingested.transcript_sources[group0]
        self.assertIsInstance(source_seq, int)
        # Group 0 has one user message -> one slice.
        self.assertEqual(len(slices), 1)


class ClaimProjectionTests(unittest.TestCase):
    def test_project_claims_builds_referents_and_claims(self):
        client = FakeClient()
        key = runner.chat_key("100K", "1")
        entity = runner.stable_uuid("group", key, "0")
        slices = [(0, 11, "flask sql")]
        runner.project_claims(client, "100K", "1", entity, 5, slices)
        self.assertEqual(len(client.claim_posts), 1)
        request = client.claim_posts[0]["request"]
        self.assertEqual(request["entity"], entity)
        self.assertEqual(request["projected_ledger_seq"], 5)
        self.assertEqual(request["execution_kind"], "external_projection")
        self.assertEqual(
            request["evidence_slices"][0]["source_facet"], "beam:transcript"
        )
        # Two distinct tokens -> two referents and two claims.
        self.assertEqual(len(request["referents"]), 2)
        self.assertEqual(len(request["claims"]), 2)
        self.assertTrue(
            all(c["predicate"] == "beam:mentions-token" for c in request["claims"])
        )

    def test_project_claims_caps_tokens_per_slice(self):
        client = FakeClient()
        # 80 distinct tokens in one user turn.
        text = " ".join(f"tok{i}" for i in range(80))
        runner.project_claims(
            client, "100K", "1", "entity", 1, [(0, len(text.encode()), text)]
        )
        request = client.claim_posts[0]["request"]
        self.assertEqual(len(request["claims"]), 64)

    def test_project_chat_claims_runs_full_lifecycle(self):
        client = FakeClient()
        ingested = runner.ingest_chat(
            client, "100K", "1", make_batches(), batch_size=32
        )
        client.lens_runs.clear()
        client.claim_posts.clear()
        client.coverage_posts.clear()
        client.finalize_posts.clear()
        runner.project_chat_claims(client, "100K", "1", ingested)
        self.assertEqual(len(client.lens_runs), 1)
        self.assertEqual(len(client.claim_posts), 3)
        self.assertEqual(len(client.coverage_posts), 1)
        self.assertEqual(len(client.finalize_posts), 1)

    def test_project_chat_claims_rejects_empty_receipts(self):
        ingested = runner.IngestedChat({}, {}, {})
        with self.assertRaises(ValueError):
            runner.project_chat_claims(FakeClient(), "100K", "1", ingested)


class ClaimsRankingTests(unittest.TestCase):
    def test_ranking_prefers_more_distinct_token_matches(self):
        client = FakeClient()
        key = runner.chat_key("100K", "1")
        group0 = runner.stable_uuid("group", key, "0")
        group1 = runner.stable_uuid("group", key, "1")
        # group0 matches both "flask" and "budget"; group1 only "flask".
        client.token_entities = {"flask": [group0, group1], "budget": [group0]}
        ranked = runner.claims_ranked_entities(
            client, "100K", "1", "flask budget", top_k=5
        )
        self.assertEqual(ranked[0], group0)
        self.assertIn(group1, ranked)

    def test_ranking_raises_on_stale_lens(self):
        client = FakeClient()
        stale_client = FakeClient()

        # Override working-memory to return stale.
        def stale_post(path, payload):
            if path == "/v1/working-memory":
                return {
                    "completeness": "complete",
                    "lens_completeness": [{"is_stale": True}],
                    "truncated": False,
                    "claims": [],
                }
            return client.post(path, payload)

        stale_client.post = stale_post  # type: ignore[assignment]
        with self.assertRaises(runner.ApiError):
            runner.claims_ranked_entities(stale_client, "100K", "1", "flask", top_k=5)


class ProcessChatRetrievalModeTests(unittest.TestCase):
    def test_claims_mode_runs_projection_then_query(self):
        client = FakeClient()
        key = runner.chat_key("100K", "1")
        group0 = runner.stable_uuid("group", key, "0")
        client.token_entities = {"sprint": [group0]}
        records, _, _ = runner.process_chat(
            client,
            "100K",
            "1",
            _chat_dir(),
            top_k=5,
            skip_ingest=False,
            retrieval_mode="claims",
        )
        # Projection lifecycle ran.
        self.assertEqual(len(client.lens_runs), 1)
        self.assertGreater(len(client.claim_posts), 0)
        self.assertEqual(len(client.finalize_posts), 1)
        # Question queried via working-memory, not /v1/query.
        self.assertEqual(len(client.queries), 0)
        self.assertGreater(len(client.working_memory_calls), 0)
        self.assertTrue(
            all(
                r["benchmark_diagnostics"]["retrieval_mode"] == "claims"
                for r in records
            )
        )

    def test_claims_mode_rejects_skip_ingest(self):
        with self.assertRaises(ValueError):
            runner.process_chat(
                FakeClient(),
                "100K",
                "1",
                _chat_dir(),
                top_k=5,
                skip_ingest=True,
                retrieval_mode="claims",
            )


class SemanticRequestTests(unittest.TestCase):
    def test_semantic_request_enables_both_lanes(self):
        request = runner.semantic_request(
            "100K", "1", "question", 10, [0.1, 0.2, 0.3], "model", "rev1"
        )
        self.assertEqual(request["enabled_lanes"], ["fts", "semantic"])
        self.assertIn("semantic", request["terms"])
        sem = request["terms"]["semantic"]
        self.assertEqual(sem["projector_version"], runner.SEMANTIC_PROJECTOR_VERSION)
        self.assertEqual(sem["memory_unit_policy"], runner.SEMANTIC_MEMORY_UNIT_POLICY)
        self.assertEqual(sem["entity_aggregation_policy"], "entity-max-unit-v1")
        self.assertEqual(sem["coverage_policy"], "distinct-entity-v1")
        self.assertEqual(sem["model_provider"], "voyage")
        self.assertEqual(sem["query_vector"], [0.1, 0.2, 0.3])

    def test_semantic_request_preserves_fts_text(self):
        request = runner.semantic_request(
            "100K", "1", "budget tracker", 10, [0.5, 0.5], "model", "rev1"
        )
        self.assertEqual(request["terms"]["fts_text"], "budget tracker")


class FakeEmbedder:
    """Stand-in for SemanticEmbedder that avoids loading FastEmbed."""

    def __init__(self) -> None:
        self.model_name = "fake-model"
        self.revision = "fake-rev"

    def embed_query(self, text: str) -> list[float]:
        # Deterministic pseudo-embedding from text length.
        n = max(len(text), 1)
        return [1.0 / (n**0.5)] * 4


class SemanticModeTests(unittest.TestCase):
    def test_process_question_semantic_uses_embedder_and_query(self):
        client = FakeClient()
        key = runner.chat_key("100K", "1")
        group0 = runner.stable_uuid("group", key, "0")
        client.query_result = {"results": [{"entity_id": group0}]}
        _, group_to_transcript, group_to_timestamp = runner.message_ids_to_entities(
            "100K", "1", make_batches()
        )
        record = runner.process_question(
            client,
            "100K",
            "1",
            "information_extraction",
            0,
            {
                "question": "When does sprint end?",
                "answer": "March 29",
                "source_chat_ids": [0],
            },
            {0: group0},
            group_to_transcript,
            group_to_timestamp,
            top_k=5,
            ingest_elapsed_ms=0.0,
            ingest_skipped=False,
            retrieval_mode="semantic",
            semantic_embedder=FakeEmbedder(),
        )
        # Query went to /v1/query with the semantic lane.
        self.assertEqual(len(client.queries), 1)
        request = client.queries[0]
        self.assertIn("semantic", request["enabled_lanes"])
        self.assertIn("semantic", request["terms"])
        self.assertEqual(record["benchmark_diagnostics"]["retrieval_mode"], "semantic")

    def test_process_question_semantic_requires_embedder(self):
        with self.assertRaises(ValueError):
            runner.process_question(
                FakeClient(),
                "100K",
                "1",
                "information_extraction",
                0,
                {"question": "q?", "source_chat_ids": [0]},
                {},
                {},
                {},
                top_k=5,
                ingest_elapsed_ms=0.0,
                ingest_skipped=False,
                retrieval_mode="semantic",
                semantic_embedder=None,
            )


class FactRequestTests(unittest.TestCase):
    def test_infer_fact_predicate_sprint(self):
        self.assertEqual(
            runner.infer_fact_predicate("When does my first sprint end?"),
            "beam:sprint_ends_on",
        )

    def test_infer_fact_predicate_library(self):
        self.assertEqual(
            runner.infer_fact_predicate("Which libraries are used?"),
            "beam:library_version",
        )

    def test_infer_fact_predicate_default(self):
        self.assertEqual(
            runner.infer_fact_predicate("What is the project about?"),
            "beam:uses_tool",
        )

    def test_fact_request_enables_fact_lane(self):
        request = runner.fact_request("100K", "1", "When does sprint end?", 10)
        self.assertIn("fact", request["enabled_lanes"])
        fact = request["terms"]["fact"]
        self.assertEqual(fact["predicate"], "beam:sprint_ends_on")
        self.assertEqual(fact["projector_version"], runner.FACT_PROJECTOR_VERSION)
        self.assertEqual(fact["rule_set_version"], runner.FACT_POLICY_VERSION)
        self.assertEqual(fact["state"], "affirmed")


def _chat_dir() -> Path:
    """Build a throwaway directory with the fixture chat + probing questions."""
    import tempfile

    tmp = Path(tempfile.mkdtemp())
    (tmp / "chat.json").write_text(json.dumps(make_batches()), encoding="utf-8")
    pq_dir = tmp / "probing_questions"
    pq_dir.mkdir()
    (pq_dir / "probing_questions.json").write_text(
        json.dumps(make_probing_questions()), encoding="utf-8"
    )
    return tmp


if __name__ == "__main__":
    unittest.main()
