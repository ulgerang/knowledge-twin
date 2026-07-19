# Phase 2 Acceptance

## Automated Checks

- [ ] Producer-owned canonical IDs remain stable across fixture rename evidence.
- [ ] Request, design, observation, and verification are separate events.
- [ ] A stale producer or Git revision is visible in freshness.
- [ ] Superseding intent retires the active intent without deleting history.
- [ ] Impact traversal stays within configured scope and graph budgets.
- [ ] Unsupported protocol versions fail explicitly.
- [ ] External envelopes cannot bypass kernel validation or write storage directly.

## Manual Scenarios

- [ ] Ask why feature A is in its current state and inspect the complete evidence chain.
- [ ] Ask for the project graph and confirm recursive descendants and explicit external edges.
- [ ] Inspect the runtime dependency graph and confirm it does not embed GDC or GDC Sentinel.

## Phase Done Criteria

- [ ] External coding integration uses the Phase 1 kernel without domain changes.
- [ ] No external repository was modified.
- [ ] No in-repository GDC/Sentinel adapter or direct database access exists.
- [ ] Coding fixture results have minimal explanation and watermarks.

## Carry-Forward Risks

- a live GDC/Sentinel adapter is not yet required
- real repository scale is not yet proven
- producer contract evolution needs compatibility testing
- query fusion remains deterministic and limited
