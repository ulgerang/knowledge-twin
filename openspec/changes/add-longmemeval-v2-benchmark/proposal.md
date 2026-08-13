## Why

LongMemEval-V2 is a distinct benchmark from V1: it evaluates whether a memory
system can turn web-agent trajectories (screenshot + AXTree state sequences)
into knowledge that a reader model uses to answer questions about a customized
environment. Success is measured by answer accuracy and query latency (LAFS),
not session recall. Knowledge Twin needs a retrieval-only adapter that fits the
official V2 harness `Memory` ABC so the benchmark can run against its
PostgreSQL public API.

## What Changes

- Add `tools/longmemeval-v2/kt_memory.py` implementing the official V2
  `Memory` ABC (`insert(trajectory)` / `query(question)`) backed by the
  Knowledge Twin API.
- Add `tools/longmemeval-v2/run_v2.py` to prepare runtime data and invoke the
  official harness with a `knowledge_twin` memory config.
- Add `tools/longmemeval-v2/download_data.py` to wrap official download,
  screenshot preparation, and validation scripts.
- Add `tools/longmemeval-v2/memory_configs/knowledge_twin.json` reference config.
- Add offline unit tests under `tools/longmemeval-v2/tests/`.
- Add `docs/acceptance/longmemeval-v2-benchmark.feature.md` BDD scenarios.

## Impact

Benchmark adapter only. No Rust kernel, storage, or query changes. The adapter
uses a new profile (`longmemeval.trajectory`) and facet (`lme:axtree`) that are
isolated from the V1 adapter (`longmemeval.conversation` / `lme:transcript`).
PostgreSQL remains the only canonical authority; the FTS index is a rebuildable
projection. Gold answers, eval specs, and answer labels never cross the ingest
or query boundary.
