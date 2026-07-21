## Why

Knowledge Twin has deterministic hybrid retrieval and temporal provenance but
no external long-term-memory benchmark evidence. LongMemEval supplies a
published, MIT-licensed, timestamped conversational-memory dataset and an
official retrieval metric, allowing the project to measure retrieval without
claiming that storage retrieval alone is a complete chat-assistant answer.

## What Changes

- Add a standard-library Python adapter that imports one LongMemEval question
  history into an isolated Knowledge Twin space through the public HTTP API.
- Add deterministic FTS retrieval output in the format consumed by the
  official LongMemEval retrieval metric script.
- Add dataset acquisition, execution, output, and answer-evaluation boundary
  documentation plus a small reproducible pilot evidence record.
- Add BDD acceptance coverage for chronological ingest, result mapping,
  abstention reporting, and the explicit separate LLM answer stage.

## Capabilities

### New Capabilities

- `longmemeval-benchmark`: reproducible public-API retrieval evaluation for
  LongMemEval histories, with official-compatible retrieval output.

### Modified Capabilities

None.

## Impact

Adds `tools/longmemeval/`, benchmark documentation, acceptance evidence, and
an OpenSpec capability. It does not change the kernel, storage schema, HTTP
API, canonical authority, or add a model provider dependency. The benchmark
dataset is downloaded outside version control and is not bundled with the
repository.
