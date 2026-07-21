## 1. Service Contract

- [x] 1.1 Add the `twin-api` workspace binary and configuration contract.
- [x] 1.2 Add loopback liveness, readiness, event append, and hybrid query routes.
- [x] 1.3 Add bounded JSON and stable secret-safe error mapping.
- [x] 1.4 Add focused API tests for validation, idempotency, query, and readiness.

## 2. Deployment

- [x] 2.1 Add PostgreSQL 17 and API systemd unit templates.
- [x] 2.2 Add an idempotent installer with persistent directories, generated
  secrets, dedicated user, migration, and health checks.
- [x] 2.3 Document operation, logs, backup boundary, local trust boundary, and
  safe uninstall behavior.

## 3. Installation Evidence

- [x] 3.1 Build and install the release API binary.
- [x] 3.2 Install and start the isolated PostgreSQL 17 and API services without
  changing the existing PostgreSQL 16 cluster.
- [x] 3.3 Verify loopback sockets, migrations, health, process identity, restart,
  and persistent database state.
- [x] 3.4 Run workspace format, tests, lint, strict OpenSpec validation, and
  dependency-boundary checks.
