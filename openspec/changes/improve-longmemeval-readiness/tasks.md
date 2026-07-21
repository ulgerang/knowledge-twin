## 1. Contracts

- [x] 1.1 Record benchmark-derived batch, FTS, timing, streaming, retry, and
  resume requirements.
- [x] 1.2 Add BDD scenarios and map them to direct tests.

## 2. Canonical batch append

- [x] 2.1 Refactor the canonical append implementation for shared
  transaction-scoped use.
- [x] 2.2 Add the bounded atomic batch store method and HTTP endpoint.
- [x] 2.3 Test success, duplicate retry, empty/oversized input, and rollback on
  a later failure.

## 3. Lexical retrieval and timing

- [x] 3.1 Implement server-side any-term FTS for Fast and AsOf modes.
- [x] 3.2 Add deterministic partial-term retrieval tests.
- [x] 3.3 Add and test secret-safe HTTP `Server-Timing` query duration.

## 4. Benchmark runner

- [x] 4.1 Replace full-file loading with incremental JSON-array decoding.
- [x] 4.2 Use bounded batch append and one FTS query per question.
- [x] 4.3 Add transient retry, JSONL flush, resume, timing, and focused tests.

## 5. Verification

- [x] 5.1 Update service, benchmark, architecture, and acceptance evidence.
- [x] 5.2 Run focused tests, workspace format/test/lint, strict OpenSpec
  validation, and a disposable LongMemEval-S diagnostic.
