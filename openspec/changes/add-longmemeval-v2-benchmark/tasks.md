## 1. Memory backend

- [x] Implement `KnowledgeTwinMemory` with `insert(trajectory)` and `query(question)`.
- [x] Index trajectory state text (AXTree, thoughts, actions, URL) as `entity_state_facet_set` events.
- [x] Query via FTS lane and return text + screenshot context items.
- [x] Register into the official V2 `MEMORY_TYPES` registry at import time.

## 2. Harness wrapper

- [x] Add `run_v2.py` to prepare runtime questions/haystack and invoke the official harness.
- [x] Build a `knowledge_twin` memory config with `api_url` and `trajectories_root_dir`.
- [x] Support `--skip-evaluation` for memory-only smoke testing.

## 3. Data preparation

- [x] Add `download_data.py` wrapping official download/prepare/validate scripts.
- [x] Preserve the external-repository boundary (shell out, do not copy code).

## 4. Tests and acceptance

- [x] Add offline unit tests covering event construction, label isolation, query mapping, screenshot resolution, batching, and retry.
- [x] Cover shared-space global ranking across every trajectory in one haystack and reject screenshot path escapes.
- [x] Add BDD acceptance scenarios under `docs/acceptance/`.
- [x] Validate the change strictly with `openspec validate`.

## 5. Documentation

- [x] Add `tools/longmemeval-v2/README.md` with prerequisites, data, run, and LAFS instructions.
