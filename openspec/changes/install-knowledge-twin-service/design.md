## Context

The host runs systemd and Docker. Its existing server is PostgreSQL 16.14 on
loopback port 5432, while Knowledge Twin's accepted storage contract requires
PostgreSQL 17. Installing beside the existing cluster is safer than upgrading
or sharing it.

## Goals

- provide a useful local HTTP process for canonical append and query
- keep PostgreSQL 17 as the sole writable authority
- preserve the existing PostgreSQL 16 cluster and every unrelated service
- make installation, migration, restart, logs, and removal understandable
- default to a closed local trust boundary

## Non-Goals

- public internet exposure, TLS termination, multi-user authentication, or CORS
- a web UI or external GDC/Sentinel adapter
- production source reconciliation workers
- a second graph, ontology, or vector store
- changing the foundation event or query contracts

## Decisions

### Loopback HTTP boundary

The installed API listens on `127.0.0.1:8787`. It has no CORS layer and is not
an internet authentication boundary. Operators MUST add an authenticated proxy
before any non-loopback exposure.

### PostgreSQL 17 isolation

A dedicated `postgres:17-alpine` container listens on
`127.0.0.1:55432`, uses a persistent host directory, and receives a generated
credential through a root-readable environment file. The existing PostgreSQL
16 service, roles, databases, and port 5432 are out of scope.

### Canonical API paths

`POST /v1/events` accepts a manifest plus `PackEventSubmission` and calls only
`PostgresStore::append_pack_event`. `POST /v1/query` accepts the foundation
`HybridQueryRequest`, supplies no external candidates, and calls only
`PostgresStore::execute_hybrid_query`. No route writes projection tables.

### Startup and readiness

The API creates its SQLx pool and runs the embedded migration before binding.
Liveness reports process health. Readiness performs a bounded PostgreSQL query
and reports unavailable without leaking the connection string or SQL error.

### Service hardening

The API runs as a dedicated unprivileged OS user with systemd filesystem,
privilege, and address-family restrictions. The database container is managed
by a separate systemd unit and its persistent directory is not writable by the
API user.

## Risks

- Loopback clients are trusted; there is no tenant authentication layer.
- Docker and the local filesystem remain operational dependencies.
- Fresh mode has no production reconciler and therefore reports
  `fresh_unavailable` for nonempty source requests.
- PostgreSQL query performance retains the Decision 0004 limitations.
