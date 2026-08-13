## 1. Contracts and evidence

- [x] 1.1 Record the representation gap and authority boundary.
- [x] 1.2 Define Pack vocabulary, fact schema, bounded rules, retrieval,
  Fast/AsOf, rebuild, and explanation requirements.
- [x] 1.3 Add BDD scenarios and evidence mapping.

## 2. Pack and query contracts

- [x] 2.1 Add backward-compatible Pack fact vocabulary and bounded subtype and
  inverse rule declarations with validation.
- [x] 2.2 Add Fact lane request, policy, explanation, budget validation, and
  deterministic fusion weight.

## 3. PostgreSQL projection and retrieval

- [x] 3.1 Add the disposable Evidence Slice/Claim projection, marker-filtered
  typed-fact compatibility view, and restricted typed sink without dual writes.
- [x] 3.2 Implement deterministic bounded subtype and inverse derivation.
- [x] 3.3 Implement Fast and AsOf Fact lanes after hard filters with exact
  source and final entity revalidation.

## 4. Correctness and operations

- [x] 4.1 Test namespace/rule validation, scope/profile isolation,
  canonical-only rejection, inference bounds, and deterministic ordering.
- [x] 4.2 Test source replacement, AsOf history, digest/span tampering,
  projection deletion/rebuild, unchanged canonical counts, and visible lag.
- [x] 4.3 Run focused tests, workspace tests, format, clippy, and strict
  OpenSpec validation.
- [x] 4.4 Prove global Lens-digest conflicts, typed vocabulary/policy binding,
  source-coverage output freeze, JSONB/time canonical identity, read-time
  Fact/Slice ID recomputation, exact generator/contracts, derivation identity,
  and reserved marker rejection.
- [x] 4.5 Re-run focused and workspace Rust tests, Python tooling tests,
  format, clippy, diff checks, and strict OpenSpec validation after hardening.
- [x] 4.6 Reject inference-policy mismatches on both projection and finalization.

## 5. Deferred follow-up

- 5.1 Evaluate a schema-bound extractor and non-benchmark live fixtures in
  a later accepted change.
- 5.2 Run a complete label-blind LongMemEval ablation before claiming
  quality benefit or adopting the Fact lane by default.
