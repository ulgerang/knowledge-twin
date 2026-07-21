## Why

The foundation is implemented and validated as libraries, but it is not yet an
installed server program. This server needs a local operational boundary that
can apply the canonical migrations, accept public Pack events, execute the
structured query protocol, and survive service/database restarts without
weakening PostgreSQL authority.

## What Changes

- Add a `twin-api` binary with loopback HTTP health, event-ingest, and hybrid
  query endpoints.
- Add bounded JSON request handling and stable, non-sensitive error responses.
- Install a dedicated PostgreSQL 17 container with persistent storage without
  changing the existing PostgreSQL 16 cluster or its databases.
- Add systemd units and an installer for least-privilege API execution,
  automatic migrations, restart, readiness, and local-only network exposure.
- Add API, deployment, restart, and persistence evidence.

## Capabilities

### New Capabilities

- `knowledge-twin-service`: loopback-only HTTP runtime and reproducible
  PostgreSQL 17/systemd installation.

### Modified Capabilities

None. Canonical event, Domain Pack, and hybrid-query semantics remain owned by
the completed foundation contracts.

## Impact

The workspace gains `apps/twin-api/` and `deploy/`. The installed runtime uses
`/opt/knowledge-twin`, `/etc/knowledge-twin`, and a dedicated persistent
PostgreSQL 17 container on loopback. No external repository or existing
PostgreSQL database is modified.
