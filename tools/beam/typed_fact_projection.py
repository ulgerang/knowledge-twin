#!/usr/bin/env python3
"""Extract structured typed facts from BEAM transcripts with an LLM.

This adapter reads a BEAM chat, rebuilds the same deterministic entity IDs as
``run_retrieval.py``, sends each turn-group transcript to the deepseek-v4-flash
model (via Ollama cloud) with a schema-bound prompt, and writes the extracted
facts through ``POST /v1/candidate-projections/typed-facts`` so the fact query
lane can rank entities by structured attribute matches.

It runs *after* ``run_retrieval.py`` has appended the chat transcripts. It never
reads gold answers or evidence labels: the only inputs are the transcript text
and the deterministic entity ids, which are derived from the chat structure
alone.

The LLM returns facts as JSON; each fact carries an ``excerpt`` substring that
this script locates inside the canonical transcript to compute exact UTF-8
byte spans required by the storage layer's tamper-proof replay check.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

import importlib.util
import sys

_RUN_RETRIEVAL_PATH = Path(__file__).resolve().parent / "run_retrieval.py"
_SPEC = importlib.util.spec_from_file_location("beam_runner", _RUN_RETRIEVAL_PATH)
assert _SPEC and _SPEC.loader
runner = importlib.util.module_from_spec(_SPEC)
sys.modules["beam_runner"] = runner
_SPEC.loader.exec_module(runner)

# Reuse the Ollama JSON provider (same deepseek-v4-flash model as the reranker).
_PROVIDER_PATH = Path(__file__).resolve().parents[1] / "longmemeval" / "codex_json_provider.py"
_PSPEC = importlib.util.spec_from_file_location("codex_provider", _PROVIDER_PATH)
assert _PSPEC and _PSPEC.loader
codex_provider = importlib.util.module_from_spec(_PSPEC)
sys.modules["codex_provider"] = codex_provider
_PSPEC.loader.exec_module(codex_provider)

FACT_SCHEMA = {
    "type": "object",
    "additionalProperties": False,
    "required": ["facts"],
    "properties": {
        "facts": {
            "type": "array",
            "items": {
                "type": "object",
                "additionalProperties": False,
                "required": [
                    "predicate",
                    "subject",
                    "object",
                    "turn_role",
                    "excerpt",
                    "confidence",
                ],
                "properties": {
                    "predicate": {
                        "type": "string",
                        "enum": runner.FACT_PREDICATES,
                    },
                    "subject": {"type": "string"},
                    "object": {"type": "string"},
                    "role": {
                        "type": "string",
                        "enum": runner.FACT_ROLES,
                    },
                    "state": {
                        "type": "string",
                        "enum": ["affirmed", "negated", "uncertain"],
                    },
                    "event_time": {"type": "string"},
                    "turn_ordinal": {"type": "integer"},
                    "turn_role": {
                        "type": "string",
                        "enum": ["user", "assistant"],
                    },
                    "excerpt": {"type": "string"},
                    "confidence": {"type": "number"},
                },
            },
        }
    },
}

PROMPT_INSTRUCTIONS = """\
You are a fact extractor for a software-project memory benchmark. Read the \
turn-group transcript below and extract structured facts using exactly the \
predicates listed. Return ONLY a JSON object with a "facts" array.

Predicates and what to extract:
- beam:uses_tool — subject: a tool/library/framework name the user works with \
(e.g. "Flask", "Django", "Bootstrap"); object: the category if known \
(e.g. "web framework"), else "tool".
- beam:deadline_on / beam:sprint_ends_on — subject: project or sprint name; \
object: the date in the transcript (preserve the exact wording, e.g. "March 29").
- beam:library_version — subject: library name; object: version string \
(e.g. "Flask 2.3.1").
- beam:preference_rule — subject: a trigger topic (e.g. "implementation details", \
"libraries"); object: the action the user instructs (e.g. "syntax highlighting", \
"include version numbers"). Extract standing instructions the user registers.
- beam:feature_completed — subject: feature name (e.g. "login", "deployment"); \
object: status or detail.

Rules:
- Each fact MUST include an "excerpt" field: a short verbatim substring copied \
exactly from the transcript that supports the fact. The excerpt must appear \
character-for-character in the transcript.
- Only extract facts that are directly supported by the transcript text.
- turn_role is "user" for user statements, "assistant" for assistant replies.
- confidence is 0.0 to 1.0.
- If no facts are supported, return {"facts": []}.
"""


class OllamaFactExtractor:
    """LLM-backed typed-fact extractor using deepseek-v4-flash via Ollama."""

    def __init__(self, model: str = "deepseek-v4-flash:0731-cloud", timeout: int = 180) -> None:
        import tempfile

        self.schema_path = Path(tempfile.gettempdir()) / "beam_fact_schema.json"
        self.schema_path.write_text(json.dumps(FACT_SCHEMA), encoding="utf-8")
        self.provider = codex_provider.OllamaJsonProvider(
            model=model,
            schema_path=self.schema_path,
            timeout_seconds=timeout,
            num_predict=8192,
        )
        self.model = model

    def extract(self, transcript: str) -> list[dict[str, Any]]:
        prompt = PROMPT_INSTRUCTIONS + "\n\nTranscript:\n" + transcript
        # deepseek-v4-flash sometimes exhausts its token budget on the thinking
        # field and returns an empty response. Retry up to 3 times; if still
        # empty, treat the transcript as having zero extractable facts rather
        # than aborting the whole chat.
        raw_output = ""
        for attempt in range(3):
            try:
                result = self.provider.generate_json(prompt)
                raw_output = result.raw_output
                if raw_output.strip():
                    break
            except RuntimeError:
                pass
            time.sleep(1.0 * (attempt + 1))
        if not raw_output.strip():
            return []
        try:
            parsed = json.loads(raw_output)
        except json.JSONDecodeError:
            return []
        facts = parsed.get("facts", [])
        if not isinstance(facts, list):
            return []
        # Locate each excerpt's byte span in the transcript.
        transcript_bytes = transcript.encode("utf-8")
        located: list[dict[str, Any]] = []
        for fact in facts:
            if not isinstance(fact, dict):
                continue
            excerpt = fact.get("excerpt", "")
            if not isinstance(excerpt, str) or not excerpt.strip():
                continue
            # Find the excerpt in the transcript; prefer exact, then fuzzy prefix.
            pos = transcript.find(excerpt)
            if pos < 0:
                # Fall back to a short unique prefix of the excerpt.
                prefix = excerpt[: min(40, len(excerpt))]
                pos = transcript.find(prefix)
            if pos < 0:
                continue  # excerpt not found — skip to avoid span errors
            byte_start = len(transcript[:pos].encode("utf-8"))
            byte_end = len(transcript[: pos + len(excerpt)].encode("utf-8"))
            if byte_end <= byte_start:
                continue
            fact["byte_start"] = byte_start
            fact["byte_end"] = byte_end
            fact.setdefault("state", "affirmed")
            fact.setdefault("role", "beam:subject")
            fact.setdefault("turn_ordinal", 0)
            fact.setdefault("confidence", 0.8)
            located.append(fact)
        return located


def fact_payload(
    *,
    space: str,
    entity: str,
    source_seq: int,
    facts: list[dict[str, Any]],
    projected_ledger_seq: int | None = None,
) -> dict[str, Any]:
    return {
        "manifest": runner.manifest(),
        "request": {
            "space": space,
            "profile": runner.PROFILE,
            "entity": entity,
            "source_facet": "beam:transcript",
            "source_set_seq": source_seq,
            "projected_ledger_seq": projected_ledger_seq or source_seq,
            "projector_version": runner.FACT_PROJECTOR_VERSION,
            "extraction_version": runner.FACT_EXTRACTION_VERSION,
            "normalization_version": runner.FACT_NORMALIZATION_VERSION,
            "fact_inference_policy": runner.manifest()["fact_inference_policy"],
            "facts": facts,
        },
    }


def project_chat_facts(
    client: runner.ApiClient,
    size: str,
    chat_id: str,
    batches: list[dict[str, Any]],
    extractor: OllamaFactExtractor,
) -> tuple[int, int]:
    """Extract and project facts for every turn-group transcript in one chat.

    Returns (entities_projected, total_facts). Every eligible transcript source
    must be projected + finalized (including zero-fact ones) for the typed-fact
    run to become ready, so we always call both endpoints per entity.
    """
    key = runner.chat_key(size, chat_id)
    space = runner.stable_uuid("space", key)
    ingested = runner.ingest_chat(client, size, chat_id, batches)
    boundary = ingested.boundary
    entities_projected = 0
    total_facts = 0
    payloads: list[dict[str, Any]] = []
    # Phase 1: extract facts for every source, build payloads, project (only).
    # All sources share the same projected_ledger_seq (= chat boundary) so
    # they land in the same typed-fact run.
    for group_index in range(len(ingested.entity_to_group_id)):
        group_id_str = str(group_index)
        entity = runner.stable_uuid("group", key, group_id_str)
        source = ingested.transcript_sources.get(entity)
        if source is None:
            continue
        source_seq, _slices = source
        transcript = ingested.group_to_transcript[group_id_str]
        facts = extractor.extract(transcript)
        wire_facts = []
        for f in facts:
            wire_facts.append(
                {
                    "subject": f["subject"],
                    "predicate": f["predicate"],
                    "object": f["object"],
                    "role": f.get("role", "beam:subject"),
                    "state": f.get("state", "affirmed"),
                    "event_time_start": None,
                    "event_time_end": None,
                    "turn_ordinal": int(f.get("turn_ordinal", 0)),
                    "turn_role": f.get("turn_role", "user"),
                    "byte_start": int(f["byte_start"]),
                    "byte_end": int(f["byte_end"]),
                    "confidence": float(f.get("confidence", 0.8)),
                }
            )
        payload = fact_payload(
            space=space,
            entity=entity,
            source_seq=source_seq,
            facts=wire_facts,
            projected_ledger_seq=boundary,
        )
        client.post("/v1/candidate-projections/typed-facts", payload)
        payloads.append(payload)
        entities_projected += 1
        total_facts += len(wire_facts)
    # Phase 2: finalize the run once. The typed-fact compatibility Lens
    # requires every eligible source to be projected before finalization.
    if payloads:
        client.post("/v1/candidate-projections/typed-facts/finalize", payloads[-1])
    return entities_projected, total_facts


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--beam-root", type=Path, required=True)
    parser.add_argument("--chat-size", choices=runner.VALID_SIZES, required=True)
    parser.add_argument("--api-url", default="http://127.0.0.1:8787")
    parser.add_argument("--model", default="deepseek-v4-flash:0731-cloud")
    parser.add_argument("--start-index", type=int, default=0)
    parser.add_argument("--end-index", type=int, default=None)
    parser.add_argument("--timeout-seconds", type=float, default=180.0)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    client = runner.ApiClient(args.api_url, args.timeout_seconds)
    extractor = OllamaFactExtractor(model=args.model, timeout=int(args.timeout_seconds))
    print(f"fact extractor model: {args.model}", file=sys.stderr)
    chat_dirs = list(runner.iter_chat_dirs(args.beam_root, args.chat_size))
    end = args.end_index if args.end_index is not None else len(chat_dirs)
    selected = chat_dirs[args.start_index : end]
    total_entities = 0
    total_facts = 0
    started = time.perf_counter()
    for chat_id, chat_dir in selected:
        chat_path = chat_dir / "chat.json"
        batches = runner.load_chat(chat_path)
        entities, facts = project_chat_facts(
            client, args.chat_size, chat_id, batches, extractor
        )
        total_entities += entities
        total_facts += facts
        print(f"[{chat_id}] projected {entities} entities, {facts} facts", file=sys.stderr)
    elapsed = time.perf_counter() - started
    print(
        f"projected {total_facts} facts across {total_entities} entities "
        f"in {elapsed:.1f}s",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
