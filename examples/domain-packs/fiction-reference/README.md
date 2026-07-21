# Fiction Reference Pack

## Overview

Deterministic compatibility fixtures for a cohesive fiction lifecycle flow.
These JSON files are **not adapters** — they are checked-in data that
deserializes through the `twin-domain-sdk` public protocol.

## Authority Order

The fiction pack declares the following authority precedence (pack policy,
not kernel-enforced):

1. **Author-approved** — human `PromotionEvidence::HumanApproval` (highest)
2. **Current manuscript** — text extraction from the latest manuscript revision
3. **Planning/agent inference** — machine inference with low confidence (lowest)

Agent-inferred assertions remain `candidate` and are excluded from
canonical-only queries unless explicitly promoted by a human author.

## Mixed-Profile Bridge

The fixture includes an explicit `fiction:implemented_by` relation from the
fiction Quest character entity to the coding-external Component-Y entity
(`c1c1c1c1-…`) in profile `coding.external.reference`. This relation is
provenance-bound and does **not** create containment — the two profiles
remain isolated for all state, assertion, and descendant queries.

## Adapter Ownership

All producers are external to this repository. Each receives only
`twin-domain-sdk` data contracts with no SQL, pool, table, or canonical-write
capability.

## Files

- **`manifest.json`** — Protocol v1 `PackManifest`, profile `fiction.reference`.
- **`flow.json`** — 17 `PackEventSubmission` values: bootstrap → story-time
  (v1/v2) → agent inference (candidate) → earlier canon (promoted → retracted)
  → replacement canon (promoted) → cross-profile bridge relation.

## Domain Boundary

`fiction:` vocabulary appears **only** in fixture data and test assertions.
It never enters `twin-core` kernel types or PostgreSQL canonical SQL schema.
