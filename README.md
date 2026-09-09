# Knowledge Twin

**A temporal knowledge system with immutable events, reconstructable state, and explainable hybrid retrieval.**

Knowledge Twin tracks entities, their changing state, recursive scope hierarchies, versioned relationships, and full provenance—so you can answer "what is true now?", "what was true then?", and "why do we believe it?" from a single source of truth.

---

## The Problem

Most knowledge systems lose history. Facts get overwritten, provenance disappears, and you can't tell whether a statement is verified truth or speculative inference. When you need to understand what changed, when, and why—or combine structured queries with full-text and semantic search—existing tools fall short.

Knowledge Twin solves this by treating all changes as **immutable events**. Current state is always a projection that can be rebuilt from the event log. Search indexes (tags, full-text, graph traversal, vectors) are disposable and reconstructable. Agent inference stays clearly separate from canonical facts until explicitly promoted.

---

## Key Features

- **Append-only event ledger** — All changes are immutable records with provenance, timestamps, and source revisions
- **Temporal queries** — Query current state or reconstruct any historical point-in-time view
- **Recursive scopes** — Organization → workspace → project → group → component hierarchies with access control
- **Versioned relations** — Typed, directed edges between entities with validity intervals
- **Domain Packs** — Pluggable domain vocabularies (coding, fiction, etc.) without polluting the neutral kernel
- **Hybrid query fusion** — Combine exact match, tags, full-text search, and graph traversal in one query
- **Explainable results** — Every result includes match evidence, source references, and freshness metadata
- **PostgreSQL authority** — Single source of truth; all projections are rebuildable

---

## Architecture

Knowledge Twin uses a layered architecture where PostgreSQL is the sole canonical authority, and all search indexes are disposable projections.

### System Overview

![Architecture Overview](docs/assets/architecture-overview.png)

*Layered architecture: Domain Pack SDK for extensibility, Twin-Core for immutable events and provenance, PostgreSQL for canonical storage, hybrid query fusion for multi-strategy retrieval, and a localhost-bound HTTP API.*

### Hybrid Retrieval Flow

![Hybrid Retrieval Flow](docs/assets/hybrid-retrieval-flow.png)

*Events are appended with provenance, projections are rebuilt deterministically, and hybrid queries merge results from structured/graph and semantic lanes with ranked, explained output.*

---

## Quick Start

### Prerequisites

- Rust 2024 edition
- PostgreSQL 17
- Git

### Validation

```bash
# Check workspace status
git status --short --branch

# Run tests
cargo test --workspace

# Check formatting and lints
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

For deployment and operations, see [`deploy/OPERATIONS.md`](deploy/OPERATIONS.md).

---

## Code Layout

```
crates/
├── twin-core/           # Identity, events, temporal state, relations, provenance
├── twin-storage-postgres/  # Schema, migrations, PostgreSQL repository
├── twin-domain-sdk/     # Domain Pack contracts (events, queries, namespaces)
└── twin-query/          # Query envelopes, validation, fusion, explanations

apps/
└── twin-api/            # Localhost-bound HTTP API (health, append, query)

examples/
└── domain-packs/        # Reference fixtures (coding, fiction)

deploy/                  # Systemd/PostgreSQL installation scripts
docs/                    # Architecture, decisions, acceptance scenarios
```

---

## Current Status

**Foundation complete.** The Rust workspace implements:

- Domain-neutral kernel with temporal events and provenance
- PostgreSQL 17 canonical storage with migrations
- Public Domain Pack SDK with coding and fiction reference fixtures
- Deterministic hybrid query (exact, tag, FTS, bounded graph) with explanations
- Localhost-only HTTP API for health, event append, and queries

### What's Working

- Append-only events with idempotency
- Temporal assertions and versioned relations
- Recursive scope containment
- Cross-profile isolation (coding vs. fiction namespaces)
- Query consistency modes: Fast, Fresh, and AsOf
- Evidence Slices, Referents, Claims, and bounded Working Memory

### Deferred / Not Yet Implemented

- Approximate vector search and embedding retrieval
- Specialized ontology or graph database projections
- Production source reconciliation workers
- Automatic Lens routing and schema induction
- External authentication and multi-user deployment

The 10k-entity benchmark missed latency targets ([Decision 0004](docs/decisions/0004-specialized-projection-benchmark.md)), so specialized projections remain gated on measured evidence.

---

## Documentation

Start here:

1. [**AGENTS.md**](AGENTS.md) — Contributor guide and invariants
2. [**docs/START-HERE.md**](docs/START-HERE.md) — Project state and read order
3. [**Decision 0001: New Product Boundary**](docs/decisions/0001-new-product-boundary.md) — Why this is a standalone project
4. [**Decision 0002: PostgreSQL Storage Authority**](docs/decisions/0002-postgresql-storage-authority.md) — Single source of truth design
5. [**Architecture: Knowledge Twin**](docs/architecture/knowledge-twin.md) — System design and concepts

---

## License

[MIT](LICENSE) — Copyright (c) 2026 ulgerang
