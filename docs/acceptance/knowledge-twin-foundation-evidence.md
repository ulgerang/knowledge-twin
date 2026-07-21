# Knowledge Twin Foundation Acceptance Evidence

Status: mapped to automated or directly reproducible runtime evidence on
2026-07-20. The authoritative scenario wording remains in
`knowledge-twin-foundation.feature.md`.

The completion run on 2026-07-20 passed strict OpenSpec validation, formatting,
`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D
warnings`, and `git diff --check`.

| BDD scenario | Direct evidence | Observable contract covered |
|---|---|---|
| Reconstruct current and historical state | `crates/twin-storage-postgres/tests/coding_flow.rs`, `rebuild_query.rs`, and `hybrid_exact.rs` sections 20–21 | Superseded current state, ledger/source-revision AsOf views, canonical-only history, source evidence, and canonical/projection watermarks. |
| Query a recursive project scope | `coding_flow.rs`, `rebuild_query.rs`, and `append_contract.rs` | Recursive descendants are unique and include paths; cross-profile descendants are excluded; a containment cycle is rejected transactionally. |
| Preserve explicit cross-project relations | `rebuild_query.rs`, `read_apis.rs`, and `hybrid_exact.rs` graph permission/tamper cases | Versioned cross-space relation endpoints remain relations rather than containment, expose provenance/validity, and are filtered by target space/profile/scope permissions. |
| Keep agent inference out of canonical state | `fiction_mixed.rs` sections 3–4 and `hybrid_exact.rs` canonical-only/AsOf cases | Candidate inference remains visible in lifecycle history, canonical-only queries exclude it, and only explicit promotion/replacement becomes canonical. |
| Accept coding evidence without embedding coding products | `crates/twin-domain-sdk/tests/protocol_tests.rs`, `coding_flow.rs`, and the `no_forbidden_runtime_dependencies` test | Checked-in OpenSpec/GDC/Git/test envelopes validate and append through protocol v1; request-to-supersession history and impact graph are queryable; Pack vocabulary stays outside `twin-core`; no GDC/Sentinel dependency is present. |
| Support fiction without changing kernel vocabulary | `fiction_mixed.rs` and `examples/domain-packs/fiction/` | Draft, canon, contradiction, retraction, replacement, story/source time, and both sources remain queryable; the production kernel is scanned for fiction vocabulary leakage. |
| Combine coding and fiction profiles safely | `fiction_mixed.rs` and `hybrid_exact.rs` mixed-profile cases | Same-label identities remain distinct, the `fiction:implemented_by` bridge is explicit and provenance-bound, wrong-profile reads return nothing, and promotion attempts in both directions fail. |
| Combine deterministic retrieval lanes | `crates/twin-query` unit tests and `hybrid_exact.rs` sections 1–19 | Exact/tag/FTS/graph candidates are permission-filtered and canonically revalidated, weighted-RRF-v1 ordering repeats exactly, minimal evidence is always present, detailed ranks/paths are opt-in, and truncation is visible. |
| Report freshness honestly | `hybrid_exact.rs` sections 17–20 | Stale external and FTS watermarks are exposed or rejected, Fast returns latest-known state, Fresh reconciles sources in order, and unavailable/failed reconciliation never claims freshness. |
| Keep PostgreSQL as sole canonical authority | `rebuild_query.rs`, `hybrid_exact.rs` external candidate tamper/staleness cases, migrations, and dependency tests | Canonical history survives projection rebuild, optional-lane IDs cannot write or promote, and every accepted external ID is revalidated against PostgreSQL permission, validity, profile, status, and watermark rules. No secondary store is installed. |
| Rebuild all projections | `rebuild_query.rs` | All seven rebuildable tables, including active relations and search documents used by tag/FTS, compare deterministically before/after rebuild; canonical counts do not change; failed rebuild rolls back. Runtime Rust has no Markdown query path. |

## Validation and Boundary Evidence

- `cargo test --workspace` runs unit, protocol, and isolated PostgreSQL 17
  integration suites; `bench_hybrid` is intentionally ignored in normal runs.
- `cargo clippy --workspace --all-targets -- -D warnings`, format checking, and
  strict OpenSpec validation are the completion commands recorded in the root
  README.
- `crates/twin-domain-sdk/tests/protocol_tests.rs` checks Cargo manifests and
  production source for forbidden OmniLite/GDC/Sentinel runtime dependencies.
- `docs/decisions/0004-specialized-projection-benchmark.md` records the actual
  10,000-entity/20,000-relation target failure and defer decision. The ignored
  benchmark exits unsuccessfully when any declared target is missed.

## Remaining Risks and Non-Claims

- **Scale:** the representative PostgreSQL workload missed all targets; FTS
  and combined requests hit the five-second query budget. Correctness evidence
  is not production throughput evidence.
- **Security:** permission and namespace leakage have deterministic tests, but
  there has been no production threat model, penetration test, row-level
  security deployment review, or secrets/operations audit.
- **External compatibility:** OpenSpec, GDC, Git, and test behavior is proven
  only with checked-in public-protocol fixtures. No live GDC or Sentinel
  revision is linked, and adapters remain owned outside this repository.
- **Freshness operations:** watermarks, stale outcomes, and the reconciler
  boundary are implemented; production source connectors, retry queues, and
  sustained projection-lag behavior are not proven.
- **Deferred retrieval:** vector search, general ontology inference, and a
  specialized graph/ontology projection are absent. Any future projection must
  pass the Decision 0002 authority/operations gate and PostgreSQL final-result
  revalidation in addition to outperforming the measured baseline.
- **Service boundary:** the later `install-knowledge-twin-service` change adds
  a loopback-only API, but authentication and production worker topology are
  still outside foundation acceptance.
