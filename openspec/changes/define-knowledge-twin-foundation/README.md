# Define Knowledge Twin Foundation

Status: Implemented and validated

This change defines the initial normative behavior for the domain-neutral Knowledge Twin kernel, Domain Pack protocol, and bounded hybrid query contract.

## Read Order

1. proposal.md
2. design.md
3. specs/knowledge-twin-kernel/spec.md
4. specs/domain-pack-protocol/spec.md
5. specs/hybrid-query/spec.md
6. tasks.md
7. ../../../docs/acceptance/knowledge-twin-foundation.feature.md

## Implementation Boundary

The staged implementation now exists in `twin-core`,
`twin-storage-postgres`, `twin-domain-sdk`, and `twin-query`, with reference
Pack fixtures under `examples/domain-packs/`. Decision 0003 records the Rust
and PostgreSQL stack. A network API and specialized/vector projections remain
outside foundation acceptance.
