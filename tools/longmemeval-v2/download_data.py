#!/usr/bin/env python3
"""Download and prepare the LongMemEval-V2 dataset for benchmark runs.

This is a convenience wrapper around the official V2 data scripts
(``data/download_data.py``, ``data/prepare_data.py``, ``data/validate_data.py``).
It does not copy any official code; it shells out to a local clone of the
repository so the external-repository boundary (AGENTS.md §5) is preserved.

Prerequisites
-------------
- The official LongMemEval-V2 repository cloned locally.
- Python dependencies from the V2 ``requirements.txt``
  (``huggingface_hub``, ``pillow``).

Usage
-----
::

    python3 tools/longmemeval-v2/download_data.py \\
        --harness-root /path/to/LongMemEval-V2 \\
        --data-root .local/longmemeval-v2 \\
        --tier small
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Download and prepare LongMemEval-V2 data.")
    parser.add_argument("--harness-root", required=True,
                        help="Path to a local clone of xiaowu0162/LongMemEval-V2")
    parser.add_argument("--data-root", required=True,
                        help="Directory where the dataset will be stored")
    parser.add_argument("--tier", choices=["small", "medium"], default="small")
    parser.add_argument("--mode", choices=["symlink", "copy"], default="symlink",
                        help="Screenshot layout mode (symlink is faster)")
    parser.add_argument("--no-extract-archives", action="store_true",
                        help="Skip extracting screenshot tarballs")
    parser.add_argument("--force", action="store_true",
                        help="Remove an existing data-root before downloading")
    parser.add_argument("--repo-id", default="xiaowu0162/longmemeval-v2",
                        help="Hugging Face dataset repository id")
    return parser.parse_args()


def _run(cmd: list[str], harness_root: Path) -> None:
    print(f"$ {' '.join(cmd)}", flush=True)
    result = subprocess.run(cmd, cwd=str(harness_root), check=False)
    if result.returncode != 0:
        raise SystemExit(f"Command failed with exit code {result.returncode}: {' '.join(cmd)}")


def main() -> None:
    args = parse_args()
    harness_root = Path(args.harness_root).expanduser().resolve()
    data_root = Path(args.data_root).expanduser().resolve()

    if not harness_root.exists():
        raise SystemExit(f"Harness root does not exist: {harness_root}")

    python = sys.executable or "python3"

    # Step 1: Download the dataset snapshot from Hugging Face.
    download_cmd = [
        python, "data/download_data.py",
        "--repo-id", args.repo_id,
        "--data-root", str(data_root),
    ]
    if args.force:
        download_cmd.append("--force")
    _run(download_cmd, harness_root)

    # Step 2: Prepare the screenshot runtime layout.
    prepare_cmd = [
        python, "data/prepare_data.py",
        "--data-root", str(data_root),
        "--mode", args.mode,
    ]
    if args.no_extract_archives:
        prepare_cmd.append("--no-extract-archives")
    _run(prepare_cmd, harness_root)

    # Step 3: Validate the prepared dataset.
    validate_cmd = [
        python, "data/validate_data.py",
        "--data-root", str(data_root),
        "--tier", args.tier,
    ]
    _run(validate_cmd, harness_root)

    print(
        f"\nDataset ready at {data_root}\n"
        f"Next: run the benchmark with\n"
        f"  python3 tools/longmemeval-v2/run_v2.py"
        f" --harness-root {harness_root}"
        f" --data-root {data_root}"
        f" --domain <web|enterprise> --tier {args.tier}"
        f" --output-dir <dir> --api-url http://127.0.0.1:8080"
    )


if __name__ == "__main__":
    main()
