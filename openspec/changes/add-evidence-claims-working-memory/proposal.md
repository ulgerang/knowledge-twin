## Why

The typed-fact slice proves that source-bound structured candidate evidence can
be useful, but a fact-specific storage model would make one interpretation
shape the center of the product. The actual memory requirement is broader:
preserve exact evidence, allow multiple versioned interpretations, and assemble
only the bounded interpretation needed for a task.

## What Changes

- Introduce source-bound Evidence Slices, unresolved Referents, typed candidate
  Claims, and declarative versioned Lens contracts.
- Make Claims the single writable candidate-interpretation projection.
- Retain the existing typed-fact API as a compatibility facade over Claims,
  rather than as a second projection authority.
- Add a bounded, read-only Working Memory query that explicitly selects Lenses
  and returns claims, evidence, provenance, and freshness without persisting a
  task-specific memory object.
- Add complete-coverage projection runs so a Lens watermark cannot be advanced
  by projecting only one source in a profile.

## Capabilities

### New Capabilities

- `evidence-claims-working-memory`: reconstructable evidence, interpretation,
  and task-view contracts independent of a fixed ontology.

### Related Active Capability

- `add-typed-fact-retrieval` owns the typed-fact retrieval requirements. This
  change implements its compatibility surface through the common Claim
  projection without declaring a second capability delta.

## Impact

Touches `twin-domain-sdk`, `twin-query`, `twin-storage-postgres`, the HTTP API,
the unshipped typed-fact projection, architecture, BDD evidence, and integration
tests. It adds no canonical event kind, model runtime, automatic router,
automatic schema induction, ontology database, or promotion path.
