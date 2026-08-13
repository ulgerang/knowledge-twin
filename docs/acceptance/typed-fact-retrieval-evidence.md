# Typed-fact retrieval evidence

Status: Implemented and verified in the repository test suite.

| Scenario | Planned evidence | Status |
|---|---|---|
| Rebuild candidate facts without changing authority | `typed_fact_projection_and_retrieval_contract` compares stable rows after deletion/replay, reuses the common Evidence Slice ID, preserves earliest AsOf eligibility, proves JSONB numeric and PostgreSQL-microsecond identity equivalence, rejects collapsed intervals, and compares canonical event/assertion/relation counts | Verified |
| Apply only bounded Pack rules | `typed_fact_vocabulary_and_rules_are_strictly_namespaced`, `typed_fact_policy_bounds_and_roles_are_rejected_deterministically`, the length-safe four-version generator-signature test, and PostgreSQL cycle/Lens source-predicate-fan-out/bound-atomicity assertions cover the depth-32 and 10,000-output ceilings | Verified |
| Reject request/Pack inference-policy mismatch | `typed_fact_projection_is_writable_then_queryable` rejects mismatched policies on both projection and finalization before typed output or coverage can be accepted | Verified |
| Require the exact compatibility Lens | `typed_fact_projection_and_retrieval_contract` rejects missing, wrong-kind, wrong-contract, undeclared-output, per-slice, and per-batch declarations, same-version policy-body or predicate/role mutations, covered empty-to-nonempty output mutation, and cross-boundary source-output mutation. It also proves frozen Claim/link deletion is FK-protected and missing proof cannot refreeze a formerly nonempty source as empty. `typed_fact_fanout_bound_is_global_replay_safe_and_concurrent` proves coverage freezes an exact source output set before whole-run completion. Lens coverage tests prove the natural-key digest is global across profiles. General Claim and public Lens ingress reject the reserved ID. | Verified |
| Revalidate current and historical fact evidence | `typed_fact_projection_and_retrieval_contract` checks Fast current-source exclusion, AsOf historical selection, source/span digest tampering, subject identity, hidden generator, input/output contracts, derivation kind/depth/parent/rule, sole Slice ID/link tampering, candidate authority/confidence, separate row-eligibility versus completed-Lens watermarks, and readiness/watermark downgrade after partial proof loss | Verified |
| Preserve scope, profile, and authority boundaries | `fact_lane_rejects_canonical_only_and_invalid_terms` plus PostgreSQL in-scope/out-of-scope and wrong-profile assertions | Verified |

Validation commands:

- `cargo test -p twin-query --test query_tests` (50 passed)
- `cargo test -p twin-storage-postgres --test typed_fact_retrieval` (3 passed)
- `cargo test --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo fmt --all -- --check`
- `python3 -m unittest discover -s tools/longmemeval/tests -v` (58 passed)
- `git diff --check`
- `openspec validate --all --strict` (10 passed)

The final 2026-08-10 hardening sweep passed every command above. The focused
PostgreSQL contract suites also passed Claim projection 2/2, Lens coverage
1/1, typed Fact 3/3, and Working Memory 1/1.

The 2026-08-11 API integration rerun additionally passed the typed-fact
projection/finalization policy-mismatch regressions.

The specialized benchmark is still an explicitly deferred adoption gate. This
evidence establishes correctness and live-query semantics, not a LongMemEval
quality improvement.
