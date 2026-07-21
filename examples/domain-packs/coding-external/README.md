# Coding External Reference Pack

## Overview

This directory contains **deterministic compatibility fixtures** for a cohesive
external coding lifecycle flow. These JSON files are **not adapters** — they
are checked-in data that deserializes through the `twin-domain-sdk` public
protocol (`PackManifest`, `PackEventSubmission`).

## Adapter Ownership

Every producer is external to this repository:

| Producer | Source URI | Adapter Location |
|----------|-----------|-----------------|
| OpenSpec (approved intent) | `openspec://coding-external-reference` | External adapter |
| Design (reviewed design) | `design-doc://coding-external` | External adapter |
| Git (revision evidence) | `git://repo@commit` | External adapter |
| Test report (verification) | `test-report://suite` | External adapter |
| Structure analysis | `structure://analysis` | External adapter |
| Sentinel (if used) | N/A | External adapter |

Each external adapter receives only `twin-domain-sdk` data contracts. No
producer has access to SQL connections, connection pools, table names, or
canonical-write paths. All canonical writes flow exclusively through
`PostgresStore::append_pack_event`.

## Files

- **`manifest.json`** — Protocol v1 `PackManifest` for profile
  `coding.external.reference`, pack `coding.external.reference` v0.1.0.
- **`flow.json`** — Ordered array of 17 `PackEventSubmission` values modeling
  the full lifecycle: bootstrap → request → design → observation →
  verification → supersession, with an explicit `code:impacts` relation.

## Flow Summary

1. **Bootstrap**: space/profile, recursive scopes (organization → workspace →
   project A → group B → component C, D), feature and component entities.
2. **Request**: OpenSpec-approved source sets `code:lifecycle` =
   `code:requested`.
3. **Design**: Design source sets `code:lifecycle` = `code:designed`.
4. **Observation**: Git evidence sets `code:lifecycle` = `code:observed`.
5. **Verification**: Candidate assertion proposed → promoted via
   `PromotionEvidence::DeterministicVerification` → lifecycle set to
   `code:verified`.
6. **Supersession**: OpenSpec revision sets `code:lifecycle` =
   `code:superseded` as an appended later event; earlier events are never
   mutated.
7. **Relation**: `code:impacts` from feature to component with provenance.

## Domain Boundary

Pack-specific vocabulary (`code:lifecycle`, `code:implements`, `code:impacts`,
`code:requested`, etc.) appears **only** in this fixture data and test
assertions. It never enters `twin-core` kernel types, PostgreSQL canonical SQL
schema, or storage layer code.
