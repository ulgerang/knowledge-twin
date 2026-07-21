# Knowledge Twin — Operations Guide

This document covers day-to-day operations for an installed Knowledge Twin
deployment: the loopback HTTP API and the dedicated PostgreSQL 17 container.

## Architecture

```
┌─────────────────────────────────────────────────────┐
│  Host (systemd)                                      │
│                                                      │
│  ┌──────────────────────┐   ┌─────────────────────┐ │
│  │  knowledge-twin-api  │   │ knowledge-twin-     │ │
│  │  User: knowledgetwin │──▶│   postgres          │ │
│  │  127.0.0.1:8787      │   │ postgres:17-alpine  │ │
│  │  (axum HTTP server)  │   │ 127.0.0.1:55432     │ │
│  └──────────────────────┘   └─────────────────────┘ │
│           │                         │                │
│           ▼                         ▼                │
│  /etc/knowledge-twin/env    /opt/knowledge-twin/     │
│  (root-readable, 0640)      pgdata/ (persistent)     │
│                              bin/twin-api             │
└─────────────────────────────────────────────────────┘
```

The existing PostgreSQL 16 cluster on port 5432 is **never touched**.

The installed copy of this guide is `/opt/knowledge-twin/OPERATIONS.md`, which
is also referenced by both systemd units.

## Service Management

| Action | Command |
|--------|---------|
| Status (API) | `systemctl status knowledge-twin-api` |
| Status (DB) | `systemctl status knowledge-twin-postgres` |
| Restart API | `sudo systemctl restart knowledge-twin-api` |
| Restart DB | `sudo systemctl restart knowledge-twin-postgres` |
| Stop both | `sudo systemctl stop knowledge-twin-api knowledge-twin-postgres` |
| Start both | `sudo systemctl start knowledge-twin-postgres knowledge-twin-api` |
| Enable on boot | Already enabled by `install.sh` |
| Disable on boot | `sudo systemctl disable knowledge-twin-api knowledge-twin-postgres` |

The API unit depends on (`Requires=` / `After=`) the PostgreSQL unit, so
starting the API also starts the database.

## Logs (journald)

All service output is captured by journald.

```bash
# API logs (last 100 lines, follow)
journalctl -u knowledge-twin-api -n 100 -f

# PostgreSQL container logs
journalctl -u knowledge-twin-postgres -n 100 -f

# Both services, since boot
journalctl -u knowledge-twin-api -u knowledge-twin-postgres -b

# Errors only
journalctl -u knowledge-twin-api -p err
```

The API writes startup and shutdown messages to stderr, which journald
captures. HTTP request bodies and database credentials are **never** logged.

## Health Checks

```bash
# Liveness (process is running)
curl http://127.0.0.1:8787/livez

# Readiness (database is reachable)
curl http://127.0.0.1:8787/readyz
```

- `GET /livez` returns `200 {"status":"ok"}` whenever the process is alive.
- `GET /readyz` returns `200 {"status":"ready"}` when PostgreSQL answers
  `SELECT 1` within 5 seconds, or `503` with a safe JSON error otherwise.

## Backup

Back up the dedicated PostgreSQL 17 database from the container:

```bash
# Full logical backup
docker exec knowledge-twin-postgres \
  pg_dump -U knowledgetwin knowledgetwin \
  > knowledge-twin-backup-$(date +%Y%m%d).sql

# Restore into a fresh container
cat knowledge-twin-backup-YYYYMMDD.sql | \
  docker exec -i knowledge-twin-postgres \
  psql -U knowledgetwin knowledgetwin
```

The persistent data directory `/opt/knowledge-twin/pgdata` can also be
snapshoted while the container is stopped, but `pg_dump` is preferred for
consistent logical backups.

## Local Trust Boundary

- The API binds **only** to `127.0.0.1:8787`. No external network interface
  is exposed.
- PostgreSQL binds **only** to `127.0.0.1:55432`.
- There is **no authentication, TLS, or CORS** on the API. All loopback
  clients are trusted.
- The environment file `/etc/knowledge-twin/env` is readable only by root
  (`0640 root:root`) and contains the generated database password.
- The API process runs as the unprivileged `knowledgetwin` user with systemd
  filesystem, privilege, and address-family restrictions.
- **Before exposing beyond loopback**, place an authenticated reverse proxy
  (e.g., nginx with TLS and client certificates) in front. Do not change
  `KT_BIND_ADDR` to a non-loopback address — the binary rejects non-loopback
  binds by design.

## Upgrade Procedure

1. Build the new release binary:

   ```bash
   cargo build --release -p twin-api
   ```

2. Re-run the installer (idempotent — preserves data and credentials):

   ```bash
   sudo ./deploy/install.sh target/release/twin-api
   ```

   The installer replaces the binary, reloads systemd, restarts the API
   (which applies migrations on startup), and verifies health. The PostgreSQL
   container is restarted but its persistent data is preserved.

3. If the API fails to start after an upgrade, check logs:

   ```bash
   journalctl -u knowledge-twin-api -n 50
   ```

   The previous binary is overwritten. To roll back, rebuild from the prior
   Git revision and re-run `install.sh`.

## Database Restart Resilience

If the PostgreSQL container is restarted:

1. systemd restarts it automatically (`Restart=on-failure`).
2. The API's readiness probe temporarily returns `503`.
3. Once PostgreSQL is healthy, the API's next readiness check succeeds.
4. No manual schema changes are needed — migrations are embedded and applied
   on API startup.

The migration ledger and all canonical tables persist in
`/opt/knowledge-twin/pgdata` across container restarts.

## Safe Uninstall (Data Preserved by Default)

```bash
# Stop and disable services
sudo systemctl stop knowledge-twin-api knowledge-twin-postgres
sudo systemctl disable knowledge-twin-api knowledge-twin-postgres

# Remove systemd units
sudo rm /etc/systemd/system/knowledge-twin-api.service
sudo rm /etc/systemd/system/knowledge-twin-postgres.service
sudo systemctl daemon-reload

# Remove the container
sudo docker rm -f knowledge-twin-postgres

# Remove the binary (optional)
sudo rm /opt/knowledge-twin/bin/twin-api
```

**The data directory `/opt/knowledge-twin/pgdata` and the env file
`/etc/knowledge-twin/env` are intentionally left in place** so that a
future reinstall resumes with the same database and credentials.

To fully purge all data (irreversible):

```bash
sudo rm -rf /opt/knowledge-twin/pgdata
sudo rm /etc/knowledge-twin/env
```

## Configuration Reference

| Variable | Default | Description |
|----------|---------|-------------|
| `KT_DATABASE_URL` | _required_ | PostgreSQL connection string |
| `KT_BIND_ADDR` | `127.0.0.1:8787` | Loopback bind address (must be loopback) |
| `KT_MAX_CONNECTIONS` | `10` | Max database pool connections (1–100) |
| `KT_PG_USER` | `knowledgetwin` | PostgreSQL superuser (container init) |
| `KT_PG_PASSWORD` | _generated_ | PostgreSQL password (container init) |
| `KT_PG_DB` | `knowledgetwin` | PostgreSQL database name (container init) |
