# Phase 4 Acceptance

## Automated Checks

- [ ] Hard-filtered entities never reappear through another lane.
- [ ] Golden fixture ranking is deterministic.
- [ ] Minimal explanation includes match, source, authority, profile, and freshness.
- [ ] Detailed mode includes bounded paths and lane ranks.
- [ ] Fast, fresh, and as-of modes report correct watermarks.
- [ ] Budget truncation is visible.
- [ ] Every candidate from an optional external projection is revalidated in PostgreSQL.
- [ ] Deleting and rebuilding an optional projection changes no canonical data.

## Manual Scenarios

- [ ] Run the same conceptual query across coding and fiction and inspect Pack-specific meaning with shared kernel evidence.
- [ ] Request fresh mode while a source is unavailable and confirm the result does not claim freshness.

## Phase Done Criteria

- [ ] PostgreSQL tag, FTS, and graph lanes work across all fixtures.
- [ ] Query behavior is bounded and explainable.
- [ ] Vector and specialized ontology storage remain deferred unless benchmark and authority gates pass.

## Carry-Forward Risks

- production ranking quality is not proven
- the measured 10k/20k graph and FTS workload missed its declared targets;
  FTS and combined requests timed out at the five-second budget
- ontology, graph, and vector projection interfaces may change after real workloads
