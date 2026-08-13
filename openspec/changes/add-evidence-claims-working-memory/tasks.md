## 1. Contracts

- [x] 1.1 Record the evidence-first memory boundary and typed-fact compatibility decision
- [x] 1.2 Add normative requirements for slices, Referents, Claims, Lenses, coverage, and Working Memory
- [x] 1.3 Add BDD scenarios for rebuild, ambiguity, contradiction, time, isolation, and compatibility

## 2. Public types and validation

- [x] 2.1 Add backward-compatible Pack Lens declarations and strict bounds
- [x] 2.2 Add typed Claim endpoints and Working Memory request/response types
- [x] 2.3 Validate explicit Lens selection, selectors, budgets, consistency, and canonical-only rejection

## 3. Single interpretation projection

- [x] 3.1 Replace the unshipped fact-specific schema with Evidence Slice, Referent, Claim, link, and coverage tables
- [x] 3.2 Implement the restricted Claim projection sink with stable IDs, exact-source validation, atomic replay checks, and fan-out limits
- [x] 3.3 Implement complete-run coverage accounting and honest Lens watermarks
- [x] 3.4 Adapt the typed-fact writer and Fact lane to the Claim projection without dual writes

## 4. Working Memory

- [x] 4.1 Implement deterministic Fast and AsOf Working Memory assembly after PostgreSQL eligibility and source revalidation
- [x] 4.2 Expose the bounded read-only Working Memory endpoint

## 5. Evidence and validation

- [x] 5.1 Prove endpoint typing, ambiguity, contradiction, collision, and atomic bound rejection
- [x] 5.2 Prove partial coverage, deletion/rebuild equivalence, and unchanged canonical counts
- [x] 5.3 Prove typed-fact parity, Fast replacement exclusion, AsOf recovery, and scope/profile isolation
- [x] 5.4 Run format, focused tests, workspace tests, clippy, and strict OpenSpec validation
- [x] 5.5 Prove global Lens-run digest uniqueness, PostgreSQL JSONB/time
  canonical identities, exact Slice/Referent/Claim/typed-Fact recomputation,
  evidence-link bounds, source output freeze, and bidirectional reserved marker
  rejection.
- [x] 5.6 Re-run focused and workspace Rust tests, Python tooling tests,
  format, clippy, diff checks, and strict OpenSpec validation after hardening.

`5.4` complete: Sol independently passed the focused PostgreSQL claim
projection test (including its post-clippy rerun), workspace tests, workspace
clippy, format and diff checks, and strict validation for this, typed-fact,
and foundation OpenSpec changes. See
`docs/acceptance/evidence-claims-working-memory-evidence.md`.

`5.5` and `5.6` complete: the 2026-08-10 hardening sweep additionally proved
typed source-output proof loss, protected Claim/Slice membership, fail-closed
readiness, and cross-boundary exact replay, then passed the full Rust, Python,
format, clippy, diff, and strict OpenSpec validation commands recorded in the
same evidence document.

## Deferred

- D.1 Add automatic or learned Lens routing after measured explicit-Lens evidence
- D.2 Add model-driven schema induction and candidate Referent resolution behind separate changes
- D.3 Re-run the complete LongMemEval quality gate with a real extractor and routing policy
