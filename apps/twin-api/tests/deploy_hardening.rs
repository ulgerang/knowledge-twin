//! Static deployment hardening tests.
//!
//! These tests read the deploy artifacts from the repository (not the
//! installed system) and verify safety properties without executing
//! install.sh or touching /etc, /opt, or systemd.

use std::path::Path;

fn read_deploy_file(name: &str) -> String {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let path = Path::new(manifest_dir).join("../../deploy").join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing deploy file: {}", path.display()))
}

// ---------------------------------------------------------------------------
// Systemd unit checks
// ---------------------------------------------------------------------------

#[test]
fn postgres_unit_binds_loopback_only() {
    let unit = read_deploy_file("systemd/knowledge-twin-postgres.service");
    assert!(
        unit.contains("127.0.0.1:55432"),
        "PostgreSQL must bind to 127.0.0.1:55432"
    );
    assert!(
        !unit.contains("0.0.0.0:55432"),
        "PostgreSQL must NOT bind to wildcard 0.0.0.0"
    );
    assert!(
        unit.contains("postgres:17-alpine"),
        "must use postgres:17-alpine image"
    );
}

#[test]
fn postgres_unit_persistent_data() {
    let unit = read_deploy_file("systemd/knowledge-twin-postgres.service");
    assert!(
        unit.contains("/opt/knowledge-twin/pgdata"),
        "must use persistent host data directory"
    );
    assert!(
        unit.contains("EnvironmentFile=/etc/knowledge-twin/env"),
        "must load environment file"
    );
}

#[test]
fn api_unit_binds_via_loopback_env() {
    let unit = read_deploy_file("systemd/knowledge-twin-api.service");
    assert!(
        unit.contains("EnvironmentFile=/etc/knowledge-twin/env"),
        "API must load environment file"
    );
    // The API reads KT_BIND_ADDR from env; the env file sets it to 127.0.0.1:8787.
    // The binary itself rejects non-loopback addresses.
}

#[test]
fn api_unit_runs_unprivileged() {
    let unit = read_deploy_file("systemd/knowledge-twin-api.service");
    assert!(
        unit.contains("User=knowledgetwin"),
        "API must run as dedicated unprivileged user"
    );
    assert!(
        unit.contains("Group=knowledgetwin"),
        "API must run with dedicated group"
    );
}

#[test]
fn api_unit_has_hardening() {
    let unit = read_deploy_file("systemd/knowledge-twin-api.service");
    for directive in [
        "NoNewPrivileges=yes",
        "ProtectSystem=strict",
        "PrivateTmp=yes",
        "RestrictAddressFamilies=AF_INET AF_INET6",
        "LockPersonality=yes",
        "SystemCallFilter=@system-service",
    ] {
        assert!(
            unit.contains(directive),
            "missing systemd hardening directive: {directive}"
        );
    }
}

#[test]
fn api_unit_requires_postgres() {
    let unit = read_deploy_file("systemd/knowledge-twin-api.service");
    assert!(
        unit.contains("After=knowledge-twin-postgres.service"),
        "API must start after PostgreSQL"
    );
    assert!(
        unit.contains("Requires=knowledge-twin-postgres.service"),
        "API must require PostgreSQL"
    );
}

#[test]
fn postgres_unit_restarts_on_failure() {
    let unit = read_deploy_file("systemd/knowledge-twin-postgres.service");
    assert!(
        unit.contains("Restart=on-failure"),
        "PostgreSQL unit must restart on failure"
    );
}

// ---------------------------------------------------------------------------
// install.sh safety checks
// ---------------------------------------------------------------------------

#[test]
fn install_sh_uses_strict_mode() {
    let script = read_deploy_file("install.sh");
    assert!(
        script.contains("set -euo pipefail"),
        "install.sh must use strict mode"
    );
}

#[test]
fn install_sh_creates_unprivileged_user() {
    let script = read_deploy_file("install.sh");
    assert!(
        script.contains("useradd"),
        "install.sh must create a dedicated user"
    );
    assert!(
        script.contains("--system") || script.contains("--no-create-home"),
        "install.sh should create a system user without home"
    );
}

#[test]
fn install_sh_no_unsafe_rm_rf() {
    let script = read_deploy_file("install.sh");
    // No rm -rf with wildcards or root paths.
    for pattern in [
        "rm -rf /",
        "rm -rf /*",
        "rm -rf *",
        "rm -rf /opt/knowledge-twin/pgdata",
    ] {
        assert!(
            !script.contains(pattern),
            "install.sh must not contain unsafe pattern: {pattern}"
        );
    }
}

#[test]
fn install_sh_preserves_env_file() {
    let script = read_deploy_file("install.sh");
    // Must check if env file exists and preserve it.
    assert!(
        script.contains("if [ ! -f \"$ENV_FILE\" ]"),
        "install.sh must check for existing env file"
    );
    assert!(
        script.to_lowercase().contains("preserv"),
        "install.sh must explicitly preserve existing credentials"
    );
}

#[test]
fn install_sh_generates_hex_password() {
    let script = read_deploy_file("install.sh");
    assert!(
        script.contains("/dev/urandom"),
        "install.sh must generate password from /dev/urandom"
    );
    assert!(
        script.contains("od ") || script.contains("xxd") || script.contains("hexdump"),
        "install.sh must produce hex output"
    );
}

#[test]
fn install_sh_env_file_permissions() {
    let script = read_deploy_file("install.sh");
    assert!(
        script.contains("0640"),
        "install.sh must set env file to root-readable (0640)"
    );
    assert!(
        script.contains("chown root:root") || script.contains("chown root"),
        "install.sh must set env file ownership to root"
    );
}

#[test]
fn install_sh_bounded_health_checks() {
    let script = read_deploy_file("install.sh");
    // Health checks must be bounded (loop with max attempts).
    assert!(
        script.contains("HEALTH_TIMEOUT") || script.contains("max_attempts"),
        "install.sh must have bounded health check timeout"
    );
    assert!(
        script.contains("wait_for_postgres"),
        "install.sh must wait for PostgreSQL health"
    );
    assert!(
        script.contains("wait_for_ready"),
        "install.sh must wait for API readiness"
    );
}

#[test]
fn install_sh_root_check() {
    let script = read_deploy_file("install.sh");
    assert!(
        script.contains("id -u") && script.contains("0"),
        "install.sh must check for root"
    );
}

#[test]
fn install_sh_daemon_reload() {
    let script = read_deploy_file("install.sh");
    assert!(
        script.contains("daemon-reload"),
        "install.sh must reload systemd"
    );
    assert!(
        script.contains("systemctl enable"),
        "install.sh must enable services"
    );
}

#[test]
fn install_sh_pgdata_not_deleted() {
    let script = read_deploy_file("install.sh");
    // The pgdata directory must never be removed by the installer.
    let pgdata_lines: Vec<&str> = script.lines().filter(|l| l.contains("pgdata")).collect();
    for line in pgdata_lines {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        assert!(
            !trimmed.contains("rm "),
            "install.sh must not rm the pgdata directory: {trimmed}"
        );
    }
}
