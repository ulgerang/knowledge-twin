#!/usr/bin/env python3
"""Project BEAM turn-group transcripts into semantic memory embeddings.

This adapter reads a BEAM chat, rebuilds the same deterministic entity IDs as
``run_retrieval.py``, embeds each turn-group transcript with the Voyage AI
embedding API, and writes the units through ``POST
/v1/candidate-projections/semantic`` so the semantic query lane can rank them.

It runs *after* ``run_retrieval.py --retrieval-mode fts`` (or any ingest) has
appended the chat transcripts. It never reads gold answers or evidence labels:
the only inputs are the transcript text and the deterministic entity ids, which
are derived from the chat structure alone.

Embeddings are produced by the Voyage AI API (``VOYAGE_API_KEY`` required). The
Knowledge Twin server validates and stores them; it never computes embeddings
itself.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

# Reuse the deterministic ingest helpers so entity ids match run_retrieval.py.
import importlib.util

_RUN_RETRIEVAL_PATH = Path(__file__).resolve().parent / "run_retrieval.py"
_SPEC = importlib.util.spec_from_file_location("beam_runner", _RUN_RETRIEVAL_PATH)
assert _SPEC and _SPEC.loader
runner = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(runner)


PROJECTOR_VERSION = "beam-memory-units-v1"
MEMORY_UNIT_POLICY = "beam-turn-group-v1"
ENTITY_AGGREGATION_POLICY = "entity-max-unit-v1"
COVERAGE_POLICY = "distinct-entity-v1"
DEFAULT_MODEL = "voyage-4-lite"
VOYAGE_EMBEDDINGS_URL = "https://api.voyageai.com/v1/embeddings"


def normalize(vector: list[float]) -> list[float]:
    """L2-normalize so the storage layer's normalized() check passes."""
    norm = sum(v * v for v in vector) ** 0.5
    if norm == 0.0:
        raise ValueError("zero-norm embedding cannot be normalized")
    return [v / norm for v in vector]


class VoyageEmbeddingProvider:
    """Voyage AI embedding API client.

    Calls ``POST https://api.voyageai.com/v1/embeddings`` with the
    ``VOYAGE_API_KEY`` environment variable. The provider is non-deterministic
    across model versions, so the resolved model name is recorded as the
    revision token for replay diagnostics.
    """

    provider_name = "voyage"

    def __init__(
        self,
        model_name: str = DEFAULT_MODEL,
        output_dimension: int | None = None,
        timeout_seconds: float = 120.0,
    ) -> None:
        self.api_key = os.environ.get("VOYAGE_API_KEY", "")
        if not self.api_key:
            raise RuntimeError(
                "VOYAGE_API_KEY is required for Voyage embeddings; "
                "set it in the environment (e.g. ~/.bashrc)"
            )
        self.model_name = model_name
        self.output_dimension = output_dimension
        self.timeout_seconds = timeout_seconds
        self.revision = model_name

    def _embed(self, texts: list[str], input_type: str) -> list[list[float]]:
        # Voyage accepts at most 128 inputs per request.
        results: list[list[float]] = []
        for chunk_start in range(0, len(texts), 128):
            chunk = texts[chunk_start : chunk_start + 128]
            payload: dict[str, Any] = {
                "input": chunk,
                "model": self.model_name,
                "input_type": input_type,
            }
            if self.output_dimension is not None:
                payload["output_dimension"] = self.output_dimension
            body = json.dumps(payload).encode("utf-8")
            request = urllib.request.Request(
                VOYAGE_EMBEDDINGS_URL,
                data=body,
                headers={
                    "content-type": "application/json",
                    "authorization": f"Bearer {self.api_key}",
                },
                method="POST",
            )
            try:
                with urllib.request.urlopen(
                    request, timeout=self.timeout_seconds
                ) as response:
                    data = json.loads(response.read().decode("utf-8"))
            except urllib.error.HTTPError as error:
                detail = error.read().decode("utf-8", errors="replace")[:512]
                raise RuntimeError(
                    f"Voyage embeddings HTTP {error.code}: {detail}"
                ) from error
            except urllib.error.URLError as error:
                raise RuntimeError(
                    f"Voyage embeddings unreachable: {error.reason}"
                ) from error
            for item in data.get("data", []):
                results.append([float(x) for x in item["embedding"]])
        return results

    def embed(self, texts: list[str]) -> list[list[float]]:
        """Embed documents (turn-group transcripts) and L2-normalize."""
        return [normalize(v) for v in self._embed(texts, "document")]

    def embed_query(self, text: str) -> list[float]:
        """Embed a single query and L2-normalize."""
        return normalize(self._embed([text], "query")[0])


def post_semantic_batch(
    client: runner.ApiClient, payload: dict[str, Any]
) -> dict[str, Any]:
    return client.post("/v1/candidate-projections/semantic", payload)


def semantic_projection_payload(
    *,
    space: str,
    entity: str,
    source_seq: int,
    transcript: str,
    embedding: list[float],
    model_name: str,
    model_revision: str,
) -> dict[str, Any]:
    return {
        "manifest": runner.manifest(),
        "request": {
            "space": space,
            "profile": runner.PROFILE,
            "entity": entity,
            "source_facet": "beam:transcript",
            "source_set_seq": source_seq,
            "projected_ledger_seq": source_seq,
            "projector_version": PROJECTOR_VERSION,
            "memory_unit_policy": MEMORY_UNIT_POLICY,
            "model_provider": "voyage",
            "model_name": model_name,
            "model_revision": model_revision,
            "units": [
                {
                    "unit_kind": "beam:turn_group",
                    "unit_ordinal": 0,
                    "body": transcript,
                    "embedding": embedding,
                }
            ],
        },
    }


def project_chat(
    client: runner.ApiClient,
    size: str,
    chat_id: str,
    batches: list[dict[str, Any]],
    provider: VoyageEmbeddingProvider,
    model_name: str,
) -> int:
    """Embed and project every turn-group transcript for one chat.

    Ingest is idempotent (deterministic UUIDs), so re-running ``ingest_chat``
    returns the exact same entity ids and transcript source sequences whether or
    not the chat was already appended. The returned ``IngestedChat`` carries
    ``transcript_sources`` mapping each entity to its exact transcript
    ``facet_set`` ledger sequence, which is the source boundary the semantic
    projection must reference.
    """
    key = runner.chat_key(size, chat_id)
    space = runner.stable_uuid("space", key)
    ingested = runner.ingest_chat(client, size, chat_id, batches)
    # transcript_sources: entity -> (source_set_seq, user_turn_slices)
    entities = []
    transcripts = []
    source_seqs = []
    for group_index in range(len(ingested.entity_to_group_id)):
        group_id_str = str(group_index)
        entity = runner.stable_uuid("group", key, group_id_str)
        source = ingested.transcript_sources.get(entity)
        if source is None:
            continue
        source_seq, _slices = source
        entities.append(entity)
        transcripts.append(ingested.group_to_transcript[group_id_str])
        source_seqs.append(source_seq)
    if not entities:
        raise ValueError(f"chat {key}: no transcript sources resolved from ingest")
    embeddings = provider.embed(transcripts)
    projected = 0
    for entity, transcript, embedding, source_seq in zip(
        entities, transcripts, embeddings, source_seqs
    ):
        payload = semantic_projection_payload(
            space=space,
            entity=entity,
            source_seq=source_seq,
            transcript=transcript,
            embedding=embedding,
            model_name=model_name,
            model_revision=provider.revision,
        )
        post_semantic_batch(client, payload)
        projected += 1
    return projected


def iter_chat_dirs(beam_root: Path, size: str):
    return runner.iter_chat_dirs(beam_root, size)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--beam-root", type=Path, required=True)
    parser.add_argument("--chat-size", choices=runner.VALID_SIZES, required=True)
    parser.add_argument("--api-url", default="http://127.0.0.1:8787")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument(
        "--output-dimension",
        type=int,
        default=None,
        help="Embedding dimension (voyage-4-lite supports 256/512/1024/2048; default 1024)",
    )
    parser.add_argument("--start-index", type=int, default=0)
    parser.add_argument("--end-index", type=int, default=None)
    parser.add_argument("--timeout-seconds", type=float, default=120.0)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    client = runner.ApiClient(args.api_url, args.timeout_seconds)
    provider = VoyageEmbeddingProvider(
        model_name=args.model,
        output_dimension=args.output_dimension,
        timeout_seconds=args.timeout_seconds,
    )
    print(f"voyage model: {args.model} (revision {provider.revision})", file=sys.stderr)
    chat_dirs = list(iter_chat_dirs(args.beam_root, args.chat_size))
    end = args.end_index if args.end_index is not None else len(chat_dirs)
    selected = chat_dirs[args.start_index : end]
    total_units = 0
    started = time.perf_counter()
    for chat_id, chat_dir in selected:
        chat_path = chat_dir / "chat.json"
        batches = runner.load_chat(chat_path)
        units = project_chat(
            client, args.chat_size, chat_id, batches, provider, args.model
        )
        total_units += units
        print(f"[{chat_id}] projected {units} units", file=sys.stderr)
    elapsed = time.perf_counter() - started
    print(
        f"projected {total_units} units across {len(selected)} chats in {elapsed:.1f}s",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
