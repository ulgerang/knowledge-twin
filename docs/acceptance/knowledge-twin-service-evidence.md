# Knowledge Twin Service Installation Evidence

Status: installed and directly verified on this host on 2026-07-21.

The normative requirements remain in
`openspec/changes/install-knowledge-twin-service/specs/knowledge-twin-service/spec.md`.
No credential or connection string is recorded in this evidence.

| Contract | Direct runtime evidence | Result |
|---|---|---|
| Release artifact | SHA-256 of the workspace and installed binaries | Both matched `937d26c915917d560fb11a23b01d5f21a5b819c1fc811bd232fd4999ac8ff7ac`. |
| Managed services | `systemctl is-enabled` and `systemctl is-active` for both units | `knowledge-twin-postgres` and `knowledge-twin-api` were enabled and active. |
| Loopback boundary | `ss -ltnp` | API listened on `127.0.0.1:8787`; dedicated PostgreSQL listened on `127.0.0.1:55432`. No wildcard listener was introduced. |
| Health | `curl /livez` and `curl /readyz` | Returned `{"status":"ok"}` and `{"status":"ready"}`. |
| PostgreSQL authority | `SHOW server_version`, migration ledger, and canonical-table inspection inside the container | Dedicated authority was PostgreSQL 17.10; one embedded migration was applied; `events` existed. |
| Persistent restart | PostgreSQL system identifier and migration count before and after service restart | Identifier `7664649723443277873` and migration count `1` were unchanged; readiness recovered. |
| Least privilege | `systemctl show` and `stat` | API ran as `knowledgetwin`; `NoNewPrivileges=yes`, `ProtectSystem=strict`, `ProtectHome=yes`, and `PrivateTmp=yes`; environment file was `0640 root:root`. |
| Existing database isolation | `pg_lsclusters` and PostgreSQL 16 queries before and after installation/restart | Existing PostgreSQL 16.14 cluster remained online on port 5432 with the same 13 non-template databases. |
| Static unit validation | `systemd-analyze verify` | Installed unit files passed without diagnostics. |
| Workspace regression | format check, workspace tests, clippy with warnings denied, strict OpenSpec validation, and dependency-boundary tests | 219 tests passed; the declared performance benchmark remained intentionally ignored; all other checks passed. |
| Installer idempotency | Re-run installer and compare hashes/cluster identity | Existing environment file and database system identifier were preserved; both services returned ready. |

## Acceptance Scenario Mapping

- Installed sockets: the API and dedicated PostgreSQL listeners are loopback
  only, while the existing PostgreSQL 16 listener remains unchanged.
- PostgreSQL ready: `/readyz` returns HTTP 200 with stable JSON.
- PostgreSQL unavailable: the API integration suite stops its isolated test
  container and observes a secret-safe HTTP 503 response.
- Duplicate event append, AsOf query, Fresh unavailable, invalid JSON, and
  oversized-body behavior are covered by `apps/twin-api/tests/api_integration.rs`.
- Database restart: the system identifier, migration ledger, and canonical
  schema persisted and API readiness recovered.
- Host service state: both units are enabled and active, the API uses its
  dedicated identity, and startup/restart logs are available in journald.

## Operational Boundary

This is a local trusted-client deployment. The API has no authentication, TLS,
or CORS and rejects non-loopback bind addresses. It must not be exposed beyond
the host without a separately accepted authenticated ingress design. Fresh
source reconciliation is not installed, so requests for it report freshness
as unavailable rather than claiming reconciliation.
