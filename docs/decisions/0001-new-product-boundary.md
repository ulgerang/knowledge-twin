# Decision 0001 - Create a New Product Boundary

Status: Accepted

Date: 2026-07-17

Amended by: 0002-postgresql-storage-authority.md

## Context

The source ideas span three existing products:

- OmniLiteDB provides prior-art concepts around object, statement, provenance, graph, search, OKF, and memory.
- GDC provides a design-first code structure graph and machine-readable code contracts.
- GDC Sentinel provides code drift watching and external coding-agent orchestration.

The proposed system is broader than all three. It must support coding, fiction, generic knowledge, mixed-domain projects, recursive scopes, temporal state, and combined retrieval.

Extending one existing product in place would blur product authority and preserve domain-specific coupling, especially Risu-specific knowledge ingest and automatic OKF projection in the current OmniLite daemon.

## Decision

Create Knowledge Twin as a new project and product boundary.

Knowledge Twin does not reuse OmniLite crates, daemon, database, or recall. Concepts that remain useful are rewritten as project-owned requirements and implementations.

GDC and GDC Sentinel remain separate products. They may integrate through an external machine contract, but no GDC or Sentinel package belongs in the Knowledge Twin kernel repository.

Fiction behavior integrates through a separate Fiction Domain Pack.

## Consequences

Positive:

- the kernel can remain free of coding and fiction vocabulary
- existing products keep their own authority and release lifecycle
- mixed-domain projects can attach multiple profiles
- storage and query engines can be replaced behind explicit adapters

Costs:

- a new repository, release lifecycle, and compatibility policy are required
- the project must implement and own its persistence model
- cross-repository integration tests are necessary
- external adapters require separate versioning and deployment

## Rejected Alternatives

### Depend on or expand OmniLite

Rejected by the user. Knowledge Twin may learn from its tracked contracts but cannot depend on its runtime, storage, or source packages.

### Put temporal intent history in GDC

Rejected because GDC is a coding-specific design and structural graph authority.

### Put all orchestration in GDC Sentinel

Rejected because Sentinel is a coding-domain adapter and process manager, not a general fiction or knowledge kernel.

## Revisit Conditions

Revisit only if:

- the user explicitly changes the no-OmniLite dependency decision, or
- the project-owned persistence model cannot meet the accepted PostgreSQL contract, or
- validated vertical slices show that the shared kernel abstraction is false.

