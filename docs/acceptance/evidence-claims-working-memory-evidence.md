# Evidence-backed Claims and Working Memory evidence

Status: Implemented behavior is covered by focused PostgreSQL 17 integration
tests, the HTTP integration test, and full workspace validation. This evidence
establishes structural, authority, temporal, and compatibility behavior; it
does **not** establish a LongMemEval quality improvement.

## Evidence map

| Acceptance scenario | Direct evidence | Result |
|---|---|---|
| Public structural candidate projection remains non-canonical | `http_api_end_to_end` rejects an invalid indexed candidate request without projection or canonical writes, accepts a valid Slice/Claim, records and finalizes exact Lens coverage, reads it through `POST /v1/working-memory`, and proves event/assertion/relation counts are unchanged. | Pass |
| Reuse evidence across interpretations | `claim_projection_contract_suite` projects two declared Lenses from one common Evidence Slice, asserts one slice with two Claims and links, accepts identical later-boundary replays without hiding the earlier AsOf boundary, proves JSONB-numeric and PostgreSQL-microsecond identity equivalence, rejects collapsed intervals, and compares canonical counts before and after. | Pass |
| Keep ambiguity and contradiction visible | `claim_projection_contract_suite` asserts distinct unresolved Referent IDs with no canonical Entity creation, distinct typed endpoint tags, and both `affirmed` and `negated` candidate Claim states. | Pass |
| Reject undeclared or unbounded interpretation | `claim_projection_contract_suite` rejects undeclared Lens IDs/versions, profiles, execution kinds, predicates, facets, over-budget output, duplicate inputs, and more than 64 evidence links; query validation directly covers profile, scope-root, selected-Lens, task-key, candidate, and Claim ceilings. Every projection rejection leaves counts unchanged. | Pass |
| Keep Lens coverage Pack-exact and honest | `lens_coverage_is_complete_only_after_every_eligible_source_is_recorded` proves zero-output coverage can complete a run; partial coverage stays incomplete; Pack ID/version participates in run identity; another Pack's same-facet event neither inflates eligibility nor satisfies coverage; one natural-key run digest is enforced across profiles; and wrong-profile/facet or out-of-boundary rows are rejected. `working_memory_is_temporal_complete_and_read_only` exposes incomplete/stale Lens completeness and keeps competing-digest Claims orphaned from completeness. | Pass |
| Revalidate current and historical evidence | `working_memory_is_temporal_complete_and_read_only` verifies Fast excludes replaced Claim and Referent sources; ledger and SourceRevision AsOf reconstruct the same earlier view; Slice, Referent, and generic Claim IDs are recomputed after field tampering; inconsistent generic/reserved markers are rejected; later AsOf excludes replaced sources; and identical later replay preserves the early view. | Pass |
| Build an ephemeral scoped task view | `working_memory_is_temporal_complete_and_read_only` checks deterministic repeated reads without changing canonical, Claim, or Lens-run counts; invalid-row scanning; explicit `max_candidates`, `max_claims`, and `max_explanation_bytes` reasons; endpoint selection; type eligibility; scope/profile isolation; completeness; and watermarks. `working_memory_protocol_ceilings_are_enforced_before_execution` checks selected-Lens, task-key, candidate, and Claim ceilings. `http_api_end_to_end` covers the public read-only route and canonical-only rejection. | Pass |
| Preserve typed-fact compatibility without dual writes | `typed_fact_projection_and_retrieval_contract` checks the exact reserved deterministic Lens, policy/vocabulary fingerprint, length-safe four-version generator, common sole Slice identity, source output freeze across boundaries, protected Claim/Slice membership, fail-closed proof loss and read readiness, candidate confidence, exact generator/contracts/derivation revalidation, completed-Lens freshness, scope/profile isolation, Fast replacement exclusion, AsOf recovery, atomic bounds, later-boundary replay, and rebuild equivalence. Migration `0003_typed_fact_projection.sql` defines a marker-filtered `typed_facts` view over `claims`, not a second table; general Claim and public Lens ingress reject the reserved Lens. | Pass |

## Verified commands

Sol independently ran and passed the following focused integration and full
validation commands after reviewing the cited test contents:

```bash
cargo test -p twin-storage-postgres --test claim_projection_contract -- --nocapture
cargo test -p twin-api --test api_integration -- --nocapture
cargo test -p twin-storage-postgres --test working_memory --test lens_projection_coverage --test typed_fact_retrieval -- --nocapture
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
python3 -m unittest discover -s tools/longmemeval/tests -v
git diff --check
openspec validate --all --strict
```

The 2026-08-10 focused hardening rerun passed `twin-query` 50/50,
Claim projection 2/2, Lens coverage 1/1, typed Fact 3/3, and Working Memory
1/1. The final sweep passed the entire Rust workspace, clippy with warnings
denied, format and diff checks, all 58 Python tooling tests, and all 9 strict
OpenSpec validations.

All passed. After the mechanical clippy-only if-let-chain change, Sol also
reran and passed:

```bash
cargo test -p twin-storage-postgres --test claim_projection_contract -- --nocapture
```

The focused PostgreSQL commands use the repository's PostgreSQL 17 test
containers; they are direct runtime evidence rather than a Markdown-only
review.

## Scope and limitations

- Working Memory requires callers to select exact Lens versions; automatic or
  learned Lens routing is not implemented.
- Model-driven schema induction and Referent resolution are not implemented.
- This slice makes no LongMemEval result or quality-improvement claim.
- A `Fresh` fact query remains unavailable without a configured projector
  catch-up hook; the compatibility finalizer refuses incomplete coverage.
