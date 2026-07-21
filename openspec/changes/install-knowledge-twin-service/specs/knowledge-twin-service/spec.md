## ADDED Requirements

### Requirement: Loopback service boundary

The installed service SHALL bind HTTP only to the configured loopback address,
which SHALL default to `127.0.0.1:8787`. The supplied deployment SHALL NOT
enable CORS or expose the API on a wildcard interface.

#### Scenario: Installed sockets are inspected

- **WHEN** the PostgreSQL and API services are running
- **THEN** the API is listening only on `127.0.0.1:8787`
- **AND** the dedicated PostgreSQL 17 endpoint is listening only on
  `127.0.0.1:55432`
- **AND** the existing PostgreSQL 16 endpoint and databases are unchanged

### Requirement: Health and readiness

The service SHALL expose `GET /livez` for process liveness and `GET /readyz`
for bounded PostgreSQL readiness. Error responses SHALL NOT reveal database
credentials, connection strings, SQL text, or internal backtraces.

#### Scenario: PostgreSQL is ready

- **WHEN** a local client requests `/readyz`
- **THEN** it receives HTTP 200 with a stable JSON status

#### Scenario: PostgreSQL is unavailable

- **WHEN** PostgreSQL cannot answer within the readiness budget
- **THEN** `/readyz` returns HTTP 503
- **AND** the response contains no secret or raw database error

### Requirement: Public event append endpoint

`POST /v1/events` SHALL accept a Pack manifest and Pack event submission, SHALL
validate them through the public protocol, and SHALL write only through the
canonical `append_pack_event` transaction. Duplicate submissions SHALL return
the original ledger receipt and identify the duplicate.

#### Scenario: A valid Pack event is submitted twice

- **WHEN** the same valid manifest and submission are posted twice
- **THEN** both responses identify the same event and ledger sequence
- **AND** the second response reports `duplicate: true`
- **AND** PostgreSQL contains one canonical event

### Requirement: Structured hybrid query endpoint

`POST /v1/query` SHALL accept the foundation `HybridQueryRequest`, SHALL
execute it through PostgreSQL hard filters and final revalidation, and SHALL
return its consistency, evidence, watermarks, truncation, and results. The
installed service SHALL NOT accept caller-supplied external projection
candidates.

#### Scenario: An AsOf query is submitted

- **WHEN** a local client posts a valid AsOf request
- **THEN** the response is reconstructed from PostgreSQL at the requested
  boundary
- **AND** no later state enters the result

#### Scenario: Fresh reconciliation is requested

- **WHEN** Fresh mode names a source and no reconciler is installed
- **THEN** the latest-known result may be returned
- **AND** the consistency outcome explicitly reports freshness unavailable

### Requirement: Bounded and stable HTTP behavior

The service SHALL reject JSON request bodies larger than 1 MiB, SHALL use a
stable JSON error envelope, and SHALL map protocol/validation errors to 400,
conflicts to 409, missing canonical records to 404, query timeouts to 408,
and unavailable dependencies to 503 without exposing secrets.

#### Scenario: Invalid JSON is submitted

- **WHEN** a client posts malformed or contract-invalid JSON
- **THEN** the service returns a bounded 4xx JSON error
- **AND** no canonical write occurs

### Requirement: PostgreSQL 17 sole authority installation

The supplied installation SHALL use a dedicated PostgreSQL 17 database with
persistent storage and a generated secret. The API SHALL apply embedded
migrations before serving. No existing PostgreSQL cluster, role, database, or
configuration SHALL be modified.

#### Scenario: Database service is restarted

- **WHEN** the dedicated PostgreSQL container is restarted
- **THEN** its migration ledger and canonical tables remain present
- **AND** API readiness recovers without manual schema changes

### Requirement: Managed and least-privilege runtime

The supplied systemd installation SHALL start PostgreSQL before the API, run
the API as a dedicated unprivileged user, restart on failure, use a
root-readable environment file, and apply service hardening that prevents the
API from writing its installed binary or PostgreSQL data directory.

#### Scenario: Host service state is inspected

- **WHEN** an operator inspects both units
- **THEN** both are enabled and active
- **AND** the API process has the configured unprivileged identity
- **AND** logs are available through journald without credentials
