#!/usr/bin/env python3
"""Focused contract tests for the LongMemEval public-API adapter."""

from __future__ import annotations

import importlib.util
import io
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock
import urllib.error


MODULE_PATH = Path(__file__).parents[1] / "run_retrieval.py"
SPEC = importlib.util.spec_from_file_location("longmemeval_runner", MODULE_PATH)
assert SPEC and SPEC.loader
runner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(runner)


class FakeClient:
    def __init__(self) -> None:
        self.events: list[dict] = []
        self.batches: list[dict] = []
        self.queries: list[dict] = []
        self.query_result: dict = {"results": []}

    def post(self, path: str, payload: dict) -> dict:
        if path == "/v1/events/batch":
            self.batches.append(payload)
            self.events.extend(payload["submissions"])
            return {"receipts": [{"duplicate": False} for _ in payload["submissions"]]}
        if path == "/v1/query":
            self.queries.append(payload)
            return self.query_result
        raise AssertionError(path)


def entry(question_id: str = "question-1") -> dict:
    return {
        "question_id": question_id,
        "question_type": "single-session-user",
        "question": "Which city did I visit?",
        "answer": "Seoul",
        "question_date": "2023/04/10 (Mon) 23:07",
        "haystack_session_ids": ["filler", "answer_city"],
        "haystack_dates": ["2023/04/10 (Mon) 18:00", "2023/04/10 (Mon) 17:00"],
        "haystack_sessions": [
            [{"role": "user", "content": "I read a book.", "has_answer": False}],
            [{"role": "user", "content": "I visited Seoul.", "has_answer": True}],
        ],
        "answer_session_ids": ["answer_city"],
    }


class LongMemEvalAdapterTests(unittest.TestCase):
    def test_working_memory_lens_selector_includes_pack_identity(self) -> None:
        class WorkingMemoryClient:
            def __init__(self) -> None:
                self.requests: list[dict] = []

            def post(self, path: str, payload: dict) -> dict:
                self.assert_path(path)
                self.requests.append(payload)
                return {
                    "completeness": "complete",
                    "lens_completeness": [],
                    "truncated": False,
                    "claims": [],
                }

            @staticmethod
            def assert_path(path: str) -> None:
                if path != "/v1/working-memory":
                    raise AssertionError(path)

        client = WorkingMemoryClient()
        self.assertEqual(
            runner.claims_ranked_entities(client, "alpha", "space", "scope", 5),
            [],
        )
        self.assertEqual(
            client.requests[0]["lenses"],
            [{
                "pack_id": runner.PACK_ID,
                "pack_version": runner.PACK_VERSION,
                "lens_id": runner.CLAIM_LENS_ID,
                "lens_version": runner.CLAIM_LENS_VERSION,
            }],
        )

    def adaptive_entry(self, question: str = "How many places did I visit?") -> dict:
        source = entry("adaptive-question")
        source["question"] = question
        source["question_type"] = "POISON_QUESTION_TYPE"
        source["answer"] = "POISON_ANSWER"
        source["answer_session_ids"] = ["POISON_ANSWER_SESSION"]
        source["haystack_session_ids"] = ["first", "second"]
        source["haystack_dates"] = ["2023/04/10 (Mon) 17:00", "2023/04/11 (Tue) 17:00"]
        source["haystack_sessions"] = [
            [{"role": "user", "content": "I visited the first place."}],
            [{"role": "user", "content": "I visited the second place."}],
        ]
        return source

    @staticmethod
    def adaptive_config(router_policy: str = "all") -> dict:
        return {
            "candidate_count": 2,
            "max_candidate_chars": 256,
            "repeat_count": 1,
            "provider_retries": 0,
            "min_support_strength": 2,
            "router_policy": router_policy,
            "temporal_partition": False,
        }

    def adaptive_record(self, source: dict, provider, config: dict | None = None) -> dict:
        question_id = source["question_id"]
        entity_ids = [
            runner.stable_uuid("session", question_id, instance_key)
            for instance_key, _session_id, _date, _session in runner.session_rows(source)
        ]
        mapping = dict(zip(entity_ids, source["haystack_session_ids"]))
        with mock.patch.object(runner, "claims_ranked_entities", return_value=entity_ids):
            return runner.retrieval_record(
                FakeClient(), source, mapping, 2, retrieval_mode="claims-evidence",
                adaptive_provider=provider, adaptive_config=config or self.adaptive_config(),
            )

    def test_claims_evidence_all_router_accepts_non_english_questions(self) -> None:
        class Provider:
            provider_name = "fake"
            requested_model = "fake-model"
            provider_version = "fake-v1"

            def generate(self, _input):
                return runner.adaptive_reranker.ProviderResult(
                    json.dumps({
                        "intent": "focused_lookup",
                        "aggregation": "none",
                        "obligations": [
                            {"obligation_id": "o01", "kind": "focused_fact"}
                        ],
                        "evidence": [{
                            "candidate_token": "c002",
                            "support_strength": 3,
                            "support_kind": "direct",
                            "event_key": "visit",
                            "evidence_unit_token": "c002u001",
                            "obligation_ids": ["o01"],
                        }],
                    }),
                    1.0,
                )

        record = self.adaptive_record(
            self.adaptive_entry("どの場所を訪れましたか？"), Provider()
        )
        diagnostic = record["benchmark_diagnostics"]["adaptive_memory_reranker"]
        self.assertEqual(diagnostic["router_decision"], "selected")
        self.assertEqual(diagnostic["status"], "accepted")

    def test_claims_evidence_never_sends_poison_labels_to_provider(self) -> None:
        class Provider:
            provider_name = "fake"
            requested_model = "fake-model"
            provider_version = "fake-v1"

            def generate(self, reranker_input):
                serialized = json.dumps(runner.adaptive_reranker.asdict(reranker_input))
                for poison in ("POISON_QUESTION_TYPE", "POISON_ANSWER", "POISON_ANSWER_SESSION"):
                    self_outer.assertNotIn(poison, serialized)
                return runner.adaptive_reranker.ProviderResult(
                    json.dumps({"intent": "collection", "aggregation": "count_distinct",
                    "obligations": [{"obligation_id": "o01", "kind": "set_member"}], "evidence": [{
                        "candidate_token": "c002", "support_strength": 3,
                        "support_kind": "direct", "event_key": "visit", "evidence_unit_token": "c002u001",
                        "obligation_ids": ["o01"],
                    }]}), 1.0
                )

        self_outer = self
        record = self.adaptive_record(self.adaptive_entry(), Provider())
        self.assertEqual(record["retrieval_results"]["ranked_items"][0]["corpus_id"], "second")

    def test_claims_evidence_accepts_valid_evidence_and_records_neutral_diagnostic(self) -> None:
        class Provider:
            provider_name = "fake"
            requested_model = "fake-model"
            provider_version = "fake-v1"

            def generate(self, _input):
                return runner.adaptive_reranker.ProviderResult(
                    json.dumps({"intent": "collection", "aggregation": "count_distinct",
                    "obligations": [{"obligation_id": "o01", "kind": "set_member"}], "evidence": [{
                        "candidate_token": "c002", "support_strength": 3,
                        "support_kind": "direct", "event_key": "visit", "evidence_unit_token": "c002u001",
                        "obligation_ids": ["o01"],
                    }]}), 1.0
                )

        record = self.adaptive_record(self.adaptive_entry(), Provider())
        diagnostic = record["benchmark_diagnostics"]["adaptive_memory_reranker"]
        self.assertEqual(diagnostic["status"], "accepted")
        self.assertEqual(diagnostic["router_decision"], "selected")
        self.assertIn("safe_input_digest", diagnostic)
        self.assertNotIn("luna_candidate_reranker", record["benchmark_diagnostics"])
        self.assertEqual(record["retrieval_results"]["query"], record["question"])

    def test_claims_evidence_can_promote_below_output_cutoff(self) -> None:
        class Provider:
            provider_name = "fake"
            requested_model = "fake-model"
            provider_version = "fake-v1"

            def generate(self, _input):
                return runner.adaptive_reranker.ProviderResult(
                    json.dumps({"intent": "collection", "aggregation": "count_distinct",
                    "obligations": [{"obligation_id": "o01", "kind": "set_member"}], "evidence": [{
                        "candidate_token": "c003", "support_strength": 3,
                        "support_kind": "direct", "event_key": "visit", "evidence_unit_token": "c003u001",
                        "obligation_ids": ["o01"],
                    }]}), 1.0
                )

        source = self.adaptive_entry()
        source["haystack_session_ids"].append("third")
        source["haystack_dates"].append("2023/04/12 (Wed) 17:00")
        source["haystack_sessions"].append(
            [{"role": "user", "content": "I visited the third place."}]
        )
        entity_ids = [
            runner.stable_uuid("session", source["question_id"], instance_key)
            for instance_key, _session_id, _date, _session in runner.session_rows(source)
        ]
        mapping = dict(zip(entity_ids, source["haystack_session_ids"]))
        config = self.adaptive_config()
        config["candidate_count"] = 3

        with mock.patch.object(
            runner, "claims_ranked_entities", return_value=entity_ids
        ) as ranked:
            record = runner.retrieval_record(
                FakeClient(), source, mapping, 2, retrieval_mode="claims-evidence",
                adaptive_provider=Provider(), adaptive_config=config,
            )

        self.assertEqual(ranked.call_args.args[-1], 3)
        self.assertEqual(
            [item["corpus_id"] for item in record["retrieval_results"]["ranked_items"]],
            ["third", "first"],
        )

    def test_claims_evidence_provider_failure_preserves_claim_rank(self) -> None:
        class Provider:
            provider_name = "fake"
            requested_model = "fake-model"
            provider_version = "fake-v1"

            def generate(self, _input):
                raise RuntimeError("offline")

        record = self.adaptive_record(self.adaptive_entry(), Provider())
        diagnostic = record["benchmark_diagnostics"]["adaptive_memory_reranker"]
        self.assertEqual(diagnostic["status"], "error")
        self.assertEqual(diagnostic["provider_failures"][0]["error_type"], "RuntimeError")
        self.assertEqual(
            [item["corpus_id"] for item in record["retrieval_results"]["ranked_items"]],
            ["first", "second"],
        )

    def test_ingest_is_chronological_and_never_sends_labels_or_answers(self) -> None:
        client = FakeClient()
        source = entry()
        mapping = runner.ingest_question(client, source)

        self.assertEqual(set(mapping.values()), {"filler", "answer_city"})
        serialised = json.dumps(client.events)
        self.assertNotIn("answer_session_ids", serialised)
        self.assertNotIn("has_answer", serialised)
        self.assertNotIn('"answer":"Seoul"', serialised)
        producer_ids = {
            item["envelope"]["producer_id"]
            for item in client.events
        }
        self.assertEqual(producer_ids, {"longmemeval-benchmark-adapter/question-1"})
        entity_events = [
            item["envelope"]
            for item in client.events
            if item["envelope"]["event"]["type"] == "entity_registered"
        ]
        self.assertEqual([event["event"]["label"] for event in entity_events], ["answer_city", "filler"])
        self.assertEqual(len(client.batches), 1)

    def test_ingest_respects_event_count_batch_bound(self) -> None:
        client = FakeClient()
        runner.ingest_question(client, entry(), batch_size=2)
        self.assertEqual([len(batch["submissions"]) for batch in client.batches], [2, 2, 2])

    def test_user_turn_spans_reconstruct_embedded_blank_lines(self) -> None:
        session = [
            {"role": "user", "content": "First paragraph.\n\nSecond paragraph."},
            {"role": "assistant", "content": "Acknowledged."},
            {"role": "user", "content": "한글\n\nwith blank lines."},
        ]
        value, slices = runner.transcript_and_user_turn_slices(session)
        encoded = value.encode("utf-8")

        self.assertEqual(
            [encoded[start:end].decode("utf-8") for start, end, _text in slices],
            ["First paragraph.\n\nSecond paragraph.", "한글\n\nwith blank lines."],
        )
        self.assertEqual([text for _start, _end, text in slices], [
            "First paragraph.\n\nSecond paragraph.", "한글\n\nwith blank lines.",
        ])

    def test_claim_projection_uses_referent_subjects_and_candidate_fields(self) -> None:
        class ClaimClient:
            def __init__(self) -> None:
                self.payloads: list[dict] = []

            def post(self, path: str, payload: dict) -> dict:
                if path != "/v1/candidate-projections/claims":
                    raise AssertionError(path)
                self.payloads.append(payload)
                return {}

        client = ClaimClient()
        runner.project_claims(client, "space", "entity", 7, [(0, 11, "Alpha beta")])
        self.assertEqual(len(client.payloads), 1)
        request = client.payloads[0]["request"]
        self.assertEqual(
            request["referents"],
            [
                {"slice_index": 0, "normalized_mention": "alpha"},
                {"slice_index": 0, "normalized_mention": "beta"},
            ],
        )
        self.assertEqual([claim["subject"] for claim in request["claims"]], [
            {"kind": "referent", "referent_index": 0},
            {"kind": "referent", "referent_index": 1},
        ])
        for claim in request["claims"]:
            self.assertEqual(claim["state"], "affirmed")
            self.assertEqual(claim["derivation_kind"], "extracted")
            self.assertEqual(
                claim["derivation_metadata"],
                {"tokenizer": "ascii-word-lower", "version": runner.TOKEN_NORMALIZER_VERSION},
            )

    def test_claim_projection_splits_user_turns_into_bounded_batches(self) -> None:
        class ClaimClient:
            def __init__(self) -> None:
                self.payloads: list[dict] = []

            def post(self, path: str, payload: dict) -> dict:
                if path != "/v1/candidate-projections/claims":
                    raise AssertionError(path)
                self.payloads.append(payload)
                return {}

        client = ClaimClient()
        tokens = " ".join(f"token{index}" for index in range(80))
        slices = [(index * 10, index * 10 + 5, tokens) for index in range(17)]
        runner.project_claims(client, "space", "entity", 7, slices)

        self.assertEqual(len(client.payloads), 2)
        for batch, payload in enumerate(client.payloads):
            request = payload["request"]
            self.assertLessEqual(len(request["evidence_slices"]), runner.MAX_USER_TURNS_PER_CLAIM_BATCH)
            self.assertEqual(request["evidence_slices"][0]["segment_metadata"], {"turn": batch * runner.MAX_USER_TURNS_PER_CLAIM_BATCH})
            self.assertLessEqual(len(request["claims"]), 1024)
            self.assertEqual(len(request["claims"]), len(request["referents"]))
            self.assertTrue(all(len(claim["evidence_slice_indices"]) == 1 for claim in request["claims"]))

    def test_duplicate_official_session_ids_get_distinct_event_instances(self) -> None:
        client = FakeClient()
        source = entry()
        source["haystack_session_ids"].append("filler")
        source["haystack_dates"].append("2023/04/10 (Mon) 19:00")
        source["haystack_sessions"].append(
            [{"role": "user", "content": "A second session with the same corpus ID."}]
        )

        mapping = runner.ingest_question(client, source)
        filler_entities = [entity for entity, corpus_id in mapping.items() if corpus_id == "filler"]
        self.assertEqual(len(filler_entities), 2)
        idempotency_keys = [item["envelope"]["idempotency_key"] for item in client.events]
        self.assertEqual(len(idempotency_keys), len(set(idempotency_keys)))

    def test_retrieval_maps_result_entity_to_official_session_and_scores_it(self) -> None:
        client = FakeClient()
        source = entry()
        source["answer"] = 3
        mapping = runner.ingest_question(client, source)
        answer_entity = next(entity_id for entity_id, session_id in mapping.items() if session_id == "answer_city")
        client.query_result = {"results": [{"entity_id": answer_entity}]}

        record = runner.retrieval_record(client, source, mapping, 50)
        self.assertEqual(record["retrieval_results"]["ranked_items"][0]["corpus_id"], "answer_city")
        self.assertEqual(record["retrieval_results"]["metrics"]["session"]["recall_all@1"], 1.0)
        self.assertEqual(record["answer"], 3)
        self.assertEqual(len(client.queries), 1)
        self.assertEqual(client.queries[0]["terms"]["fts_text"], source["question"])
        self.assertEqual(record["benchmark_diagnostics"]["query_requests"], 1)
        self.assertGreaterEqual(record["benchmark_diagnostics"]["query_elapsed_ms"], 0.0)

    def test_streaming_decoder_handles_objects_split_across_small_chunks(self) -> None:
        values = [{"question_id": "한글-1", "nested": [1, 2]}, {"question_id": "q-2"}]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "dataset.json"
            path.write_text(json.dumps(values, ensure_ascii=False), encoding="utf-8")
            self.assertEqual(list(runner.iter_json_array(path, chunk_size=7)), values)

    def test_api_client_retries_only_bounded_transient_status(self) -> None:
        transient = urllib.error.HTTPError(
            "http://127.0.0.1/v1/query",
            503,
            "unavailable",
            None,
            io.BytesIO(b'{"error":"busy"}'),
        )

        class Response:
            def __enter__(self):
                return self

            def __exit__(self, *_args):
                return False

            def read(self) -> bytes:
                return b'{"results":[]}'

        client = runner.ApiClient("http://127.0.0.1", 1.0, retries=1, retry_backoff_seconds=0.01)
        with mock.patch.object(
            runner.urllib.request,
            "urlopen",
            side_effect=[transient, Response()],
        ) as urlopen, mock.patch.object(runner.time, "sleep") as sleep:
            self.assertEqual(client.post("/v1/query", {}), {"results": []})
        self.assertEqual(urlopen.call_count, 2)
        sleep.assert_called_once_with(0.01)

    def test_api_client_does_not_retry_non_transient_status(self) -> None:
        invalid = urllib.error.HTTPError(
            "http://127.0.0.1/v1/query",
            400,
            "invalid",
            None,
            io.BytesIO(b'{"error":"invalid"}'),
        )
        client = runner.ApiClient("http://127.0.0.1", 1.0, retries=3)
        with mock.patch.object(
            runner.urllib.request, "urlopen", side_effect=invalid
        ) as urlopen, mock.patch.object(runner.time, "sleep") as sleep:
            with self.assertRaises(runner.ApiError):
                client.post("/v1/query", {})
        self.assertEqual(urlopen.call_count, 1)
        sleep.assert_not_called()

    def test_resume_skips_exact_completed_id_and_appends_missing_record(self) -> None:
        first = entry("question-1")
        second = entry("question-2")
        existing_metrics = runner.retrieval_metrics([], first["answer_session_ids"])
        existing = {
            "question_id": "question-1",
            "retrieval_results": {"metrics": {"session": existing_metrics}},
        }
        client = FakeClient()
        with tempfile.TemporaryDirectory() as directory:
            dataset = Path(directory) / "dataset.json"
            output = Path(directory) / "results.jsonl"
            dataset.write_text(json.dumps([first, second]), encoding="utf-8")
            output.write_text(json.dumps(existing) + "\n", encoding="utf-8")
            args = SimpleNamespace(
                dataset=dataset,
                output=output,
                api_url="http://127.0.0.1:8787",
                limit=None,
                top_k=50,
                timeout_seconds=1.0,
                workers=1,
                batch_size=64,
                retries=0,
                retry_backoff_seconds=0.0,
                skip_ingest=True,
                resume=True,
            )
            with mock.patch.object(runner, "parse_args", return_value=args), mock.patch.object(
                runner, "ApiClient", return_value=client
            ), mock.patch.object(runner, "print_summary"):
                self.assertEqual(runner.main(), 0)
            records = [json.loads(line) for line in output.read_text(encoding="utf-8").splitlines()]

        self.assertEqual([record["question_id"] for record in records], ["question-1", "question-2"])
        self.assertEqual(len(client.queries), 1)
        self.assertEqual(client.queries[0]["terms"]["fts_text"], second["question"])

    def test_abstention_identifier_is_not_needed_for_retrieval_record(self) -> None:
        client = FakeClient()
        source = entry("question-abs_abs")
        source["answer"] = ""
        source["answer_session_ids"] = []
        mapping = runner.ingest_question(client, source)
        record = runner.retrieval_record(client, source, mapping, 50)
        self.assertTrue(record["question_id"].endswith("_abs"))
        self.assertEqual(record["answer"], "")
        self.assertIn("session", record["retrieval_results"]["metrics"])


if __name__ == "__main__":
    unittest.main()
