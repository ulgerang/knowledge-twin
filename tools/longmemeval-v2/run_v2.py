#!/usr/bin/env python3
"""Run the LongMemEval-V2 evaluation with the Knowledge Twin memory backend.

This wrapper mirrors the official ``evaluation/run_eval.py`` structure but
uses ``knowledge_twin`` as the memory type.  It:

1. Validates the V2 harness clone path and adds it to ``sys.path``.
2. Imports the official ``memory_modules`` package (authoritative registry).
3. Imports ``kt_memory`` and registers ``KnowledgeTwinMemory`` into it.
4. Materializes runtime questions/haystack from the downloaded dataset.
5. Builds a ``knowledge_twin`` memory config and invokes the official harness.

The reader and evaluator models default to the official V2 values (Qwen3.5-9B)
and can be overridden via environment variables or CLI flags.  Use
``--skip-evaluation`` to build and save memory without calling a reader model.

The Knowledge Twin API (``twin-api``) must be running and reachable at
``--api-url`` before invoking this script.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

# --- Locate and import the official V2 harness ---------------------------

_HERE = Path(__file__).resolve().parent
_KT_MEMORY_PATH = _HERE / "kt_memory.py"

DEFAULT_HARNESS_ROOT = os.getenv("LME_V2_HARNESS_ROOT", "")
DEFAULT_API_URL = os.getenv("KT_API_URL", "http://127.0.0.1:8080")
DEFAULT_DATA_ROOT = os.getenv("DATA_ROOT", "")


def _load_kt_memory_module():
    """Load kt_memory.py as a module and return it."""
    import importlib.util

    spec = importlib.util.spec_from_file_location("kt_memory", _KT_MEMORY_PATH)
    assert spec and spec.loader, "could not load kt_memory.py spec"
    module = importlib.util.module_from_spec(spec)
    sys.modules["kt_memory"] = module
    spec.loader.exec_module(module)
    return module


def _ensure_harness_importable(harness_root: Path) -> None:
    """Add the official V2 repo root to sys.path so ``memory_modules`` resolves."""
    root_str = str(harness_root)
    if root_str not in sys.path:
        sys.path.insert(0, root_str)
    # Verify the package is importable.
    try:
        import memory_modules  # noqa: F401
    except ImportError as exc:
        raise SystemExit(
            f"Could not import the official LongMemEval-V2 harness from {harness_root}.\n"
            f"Clone https://github.com/xiaowu0162/LongMemEval-V2 and pass --harness-root "
            f"or set LME_V2_HARNESS_ROOT.\nOriginal error: {exc}"
        ) from exc


def _register_knowledge_twin_memory() -> None:
    """Register KnowledgeTwinMemory in the official MEMORY_TYPES registry."""
    import memory_modules.memory as official_memory  # type: ignore[import-not-found]

    kt = _load_kt_memory_module()
    official_memory.MEMORY_TYPES[kt.KnowledgeTwinMemory.memory_type] = kt.KnowledgeTwinMemory


# --- Argument parsing -----------------------------------------------------


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Run LongMemEval-V2 evaluation with the Knowledge Twin memory backend.",
    )
    parser.add_argument("--harness-root", default=DEFAULT_HARNESS_ROOT,
                        help="Path to the official LongMemEval-V2 repository clone")
    parser.add_argument("--data-root", default=DEFAULT_DATA_ROOT,
                        help="Path to the downloaded LongMemEval-V2 dataset")
    parser.add_argument("--domain", choices=["web", "enterprise"], required=True)
    parser.add_argument("--tier", choices=["small", "medium"], default="small")
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--api-url", default=DEFAULT_API_URL,
                        help="Knowledge Twin API base URL")
    parser.add_argument("--limit", type=int, default=None,
                        help="Run only the first N selected questions")
    parser.add_argument("--question-ids", nargs="*", default=None,
                        help="Optional question ids, space or comma separated")
    parser.add_argument("--top-k", type=int, default=6,
                        help="Number of state slices to retrieve per question")

    # Reader model (for full QA evaluation).
    parser.add_argument("--reader-model", default=os.getenv("READER_MODEL", "Qwen/Qwen3.5-9B"))
    parser.add_argument("--reader-base-url", default=os.getenv("READER_BASE_URL", "http://localhost:8023/v1"))
    parser.add_argument("--reader-api-key-env", default=os.getenv("READER_API_KEY_ENV", "READER_API_KEY"))
    parser.add_argument("--reader-temperature", type=float, default=float(os.getenv("READER_TEMPERATURE", "0.6")))
    parser.add_argument("--reader-top-p", type=float, default=float(os.getenv("READER_TOP_P", "0.95")))
    parser.add_argument("--reader-top-k", type=int, default=int(os.getenv("READER_TOP_K", "20")))
    parser.add_argument("--reader-max-concurrent-requests", type=int, default=16)
    parser.add_argument("--max-completion-tokens", type=int, default=20000)
    parser.add_argument("--memory-context-max-tokens", type=int, default=200000)
    parser.add_argument("--reader-enable-thinking", action=argparse.BooleanOptionalAction, default=True)

    # Evaluator model (LLM judge). Defaults to the same Ollama-routed
    # DeepSeek cloud model the V1 reranker uses, so the adapter never depends
    # on an OpenAI key or endpoint. Override via --evaluator-* flags or env.
    parser.add_argument("--evaluator-model", default=os.getenv("EVALUATOR_MODEL", "deepseek-v4-flash:0731-cloud"))
    parser.add_argument("--evaluator-base-url", default=os.getenv("EVALUATOR_BASE_URL", "http://127.0.0.1:11434/v1"))
    parser.add_argument("--evaluator-api-key-env", default=os.getenv("EVALUATOR_API_KEY_ENV", "OLLAMA_API_KEY"))
    parser.add_argument("--evaluator-reasoning-effort", choices=["low", "medium", "high"], default="medium")
    parser.add_argument("--evaluator-max-completion-tokens", type=int, default=4096)

    parser.add_argument("--prompt-build-max-workers", type=int, default=1)
    parser.add_argument("--shuffle-questions-seed", type=int, default=None)
    parser.add_argument("--skip-evaluation", action="store_true",
                        help="Build and save memory, then exit before prompt construction")
    parser.add_argument("--save-memory", action="store_true",
                        help="Save the memory state to output_dir/memory_state after indexing")
    args = parser.parse_args()

    if not args.harness_root:
        parser.error("--harness-root is required (or set LME_V2_HARNESS_ROOT)")
    if not args.data_root:
        parser.error("--data-root is required (or set DATA_ROOT)")
    if args.skip_evaluation and not args.save_memory:
        parser.error("--skip-evaluation requires --save-memory")
    if args.limit is not None and args.limit <= 0:
        parser.error("--limit must be positive")
    return args


def parse_question_ids(raw_values: list[str] | None) -> list[str] | None:
    if not raw_values:
        return None
    out: list[str] = []
    for raw in raw_values:
        for item in raw.split(","):
            stripped = item.strip()
            if stripped:
                out.append(stripped)
    return out or None


# --- Memory config --------------------------------------------------------


def build_memory_config(args: argparse.Namespace, data_root: Path) -> dict[str, object]:
    # The V2 harness's inject_runtime_memory_params only injects
    # trajectories_root_dir for built-in memory types (rag, codex, etc.).
    # knowledge_twin is not in that set, so we set it ourselves here.  The
    # data_root contains the screenshots/ directory produced by prepare_data.py.
    return {
        "memory_type": "knowledge_twin",
        "memory_params": {
            "api_url": args.api_url,
            "timeout_seconds": 60.0,
            "retries": 3,
            "batch_size": 64,
            "trajectories_root_dir": str(data_root),
            "index_params": {"raw_state_slice_radius": 1},
            "retrieval_params": {"raw_state_search_top_k": args.top_k},
        },
    }


# --- Main -----------------------------------------------------------------


def main() -> None:
    args = parse_args()
    harness_root = Path(args.harness_root).expanduser().resolve()
    data_root = Path(args.data_root).expanduser().resolve()
    output_dir = Path(args.output_dir).expanduser().resolve()

    if not harness_root.exists():
        raise SystemExit(f"Harness root does not exist: {harness_root}")
    if not data_root.exists():
        raise SystemExit(f"Data root does not exist: {data_root}")

    # Set up imports: official harness + register our memory backend.
    _ensure_harness_importable(harness_root)
    _register_knowledge_twin_memory()

    runtime_dir = output_dir / "runtime_inputs"
    runtime_dir.mkdir(parents=True, exist_ok=True)

    # Materialize runtime questions and haystack from the downloaded dataset.
    from data.public_data import (  # type: ignore[import-not-found]
        materialize_runtime_haystack,
        materialize_runtime_questions,
        write_json,
    )

    selected_questions = materialize_runtime_questions(
        data_root=data_root,
        domain=args.domain,
        question_ids=parse_question_ids(args.question_ids),
        limit=args.limit,
        output_path=runtime_dir / "questions.json",
    )
    materialize_runtime_haystack(
        data_root=data_root,
        tier=args.tier,
        selected_questions=selected_questions,
        output_path=runtime_dir / "haystack.json",
    )

    memory_config = build_memory_config(args, data_root)
    memory_config_path = runtime_dir / "memory_config.json"
    write_json(memory_config_path, memory_config)

    # Build the harness argv and invoke its main() in-process.
    harness_argv = [
        "evaluation.harness",
        "--domain", args.domain,
        "--questions-path", str(runtime_dir / "questions.json"),
        "--haystack-path", str(runtime_dir / "haystack.json"),
        "--trajectories-path", str(data_root / "trajectories.jsonl"),
        "--memory-config-path", str(memory_config_path),
        "--output-dir", str(output_dir),
        "--model", args.reader_model,
        "--base-url", args.reader_base_url,
        "--api-key-env", args.reader_api_key_env,
        "--temperature", str(args.reader_temperature),
        "--top-p", str(args.reader_top_p),
        "--top-k", str(args.reader_top_k),
        "--max-completion-tokens", str(args.max_completion_tokens),
        "--memory-context-max-tokens", str(args.memory_context_max_tokens),
        "--reader-max-concurrent-requests", str(args.reader_max_concurrent_requests),
        "--prompt-build-max-workers", str(args.prompt_build_max_workers),
        "--evaluator-model", args.evaluator_model,
        "--evaluator-base-url", args.evaluator_base_url,
        "--evaluator-api-key-env", args.evaluator_api_key_env,
        "--evaluator-reasoning-effort", args.evaluator_reasoning_effort,
        "--evaluator-max-completion-tokens", str(args.evaluator_max_completion_tokens),
    ]
    if args.save_memory:
        harness_argv.append("--save-memory")
    if args.skip_evaluation:
        harness_argv.append("--skip-evaluation")
    if not args.reader_enable_thinking:
        harness_argv.append("--reader-disable-thinking")
    if args.shuffle_questions_seed is not None:
        harness_argv.extend(["--shuffle-questions-seed", str(args.shuffle_questions_seed)])

    print(json.dumps({
        "runtime_dir": str(runtime_dir),
        "method": "knowledge_twin",
        "api_url": args.api_url,
        "domain": args.domain,
        "tier": args.tier,
    }, indent=2))

    old_argv = sys.argv
    try:
        sys.argv = harness_argv
        from evaluation.harness import (
            main as harness_main,  # type: ignore[import-not-found]
        )
        harness_main()
    finally:
        sys.argv = old_argv


if __name__ == "__main__":
    main()
