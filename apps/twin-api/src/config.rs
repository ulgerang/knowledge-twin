//! Configuration loaded from environment variables.

use std::net::SocketAddr;

/// Default loopback bind address.
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8787";

/// Default maximum database pool connections.
const DEFAULT_MAX_CONNECTIONS: u32 = 10;

/// Runtime configuration for the API server.
#[derive(Debug, Clone)]
pub struct Config {
    /// Loopback address to bind the HTTP listener.
    pub bind_addr: SocketAddr,
    /// PostgreSQL connection string.
    pub database_url: String,
    /// Maximum connections in the database pool.
    pub max_connections: u32,
}

impl Config {
    /// Load configuration from environment variables.
    ///
    /// Thin wrapper around [`Config::from_inputs`] that reads
    /// `KT_DATABASE_URL`, `KT_BIND_ADDR`, and `KT_MAX_CONNECTIONS`.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error string when a required variable is
    /// missing or a value is invalid. The error never contains the connection
    /// string itself.
    pub fn from_env() -> Result<Self, String> {
        Self::from_inputs(
            std::env::var("KT_DATABASE_URL").ok(),
            std::env::var("KT_BIND_ADDR").ok(),
            std::env::var("KT_MAX_CONNECTIONS").ok(),
        )
    }

    /// Pure, testable configuration parser.
    ///
    /// Accepts optional string values (as if read from environment variables)
    /// and produces a validated [`Config`]. This function has no side-effects
    /// and is safe to call from tests without `unsafe` env-mutation.
    ///
    /// # Errors
    ///
    /// - `KT_DATABASE_URL` must be present and non-empty.
    /// - `KT_BIND_ADDR` must parse as a `SocketAddr` **and** resolve to a
    ///   loopback IP. Non-loopback addresses — including env overrides — are
    ///   rejected.
    /// - `KT_MAX_CONNECTIONS` must parse as a positive integer if present.
    pub fn from_inputs(
        database_url: Option<String>,
        bind_addr: Option<String>,
        max_connections: Option<String>,
    ) -> Result<Self, String> {
        let database_url = database_url
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "KT_DATABASE_URL environment variable is required".to_string())?;

        let bind_str = bind_addr.unwrap_or_else(|| DEFAULT_BIND_ADDR.to_string());
        let bind_addr: SocketAddr = bind_str
            .parse()
            .map_err(|_| format!("KT_BIND_ADDR '{bind_str}' is not a valid socket address"))?;

        if !bind_addr.ip().is_loopback() {
            return Err(format!(
                "KT_BIND_ADDR must be a loopback address (127.0.0.x or ::1); got {bind_addr}"
            ));
        }

        let max_connections = max_connections
            .as_deref()
            .map(str::parse::<u32>)
            .transpose()
            .map_err(|_| {
                format!(
                    "KT_MAX_CONNECTIONS '{}' is not a valid positive integer",
                    max_connections.as_deref().unwrap_or("")
                )
            })?
            .unwrap_or(DEFAULT_MAX_CONNECTIONS)
            .clamp(1, 100);

        Ok(Self {
            bind_addr,
            database_url,
            max_connections,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bind_addr_is_loopback() {
        let addr: SocketAddr = DEFAULT_BIND_ADDR.parse().unwrap();
        assert!(addr.ip().is_loopback());
        assert_eq!(addr.port(), 8787);
    }

    // -- from_inputs: pure function tests (no env mutation) --

    #[test]
    fn missing_database_url_errors() {
        let result = Config::from_inputs(None, None, None);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("KT_DATABASE_URL"));
    }

    #[test]
    fn empty_database_url_errors() {
        let result = Config::from_inputs(Some("  ".into()), None, None);
        assert!(result.is_err());
    }

    #[test]
    fn default_addr_accepted() {
        let cfg =
            Config::from_inputs(Some("postgres://localhost/db".into()), None, None).expect("ok");
        assert!(cfg.bind_addr.ip().is_loopback());
        assert_eq!(cfg.bind_addr.port(), 8787);
        assert_eq!(cfg.max_connections, 10);
    }

    #[test]
    fn explicit_loopback_addr_accepted() {
        let cfg = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            Some("127.0.0.1:9999".into()),
            Some("5".into()),
        )
        .expect("ok");
        assert_eq!(cfg.bind_addr.port(), 9999);
        assert_eq!(cfg.max_connections, 5);
    }

    #[test]
    fn ipv6_loopback_accepted() {
        let cfg = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            Some("[::1]:8787".into()),
            None,
        )
        .expect("ok");
        assert!(cfg.bind_addr.ip().is_loopback());
    }

    #[test]
    fn non_loopback_ipv4_rejected() {
        let result = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            Some("0.0.0.0:8787".into()),
            None,
        );
        assert!(result.is_err());
        let msg = result.unwrap_err();
        assert!(msg.contains("loopback"), "msg: {msg}");
    }

    #[test]
    fn non_loopback_private_rejected() {
        let result = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            Some("10.0.0.1:8787".into()),
            None,
        );
        assert!(result.is_err());
    }

    #[test]
    fn invalid_addr_rejected() {
        let result = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            Some("not-an-address".into()),
            None,
        );
        assert!(result.is_err());
    }

    #[test]
    fn invalid_max_connections_rejected() {
        let result = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            None,
            Some("abc".into()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn max_connections_clamped_low() {
        let cfg = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            None,
            Some("0".into()),
        )
        .expect("ok");
        assert_eq!(cfg.max_connections, 1);
    }

    #[test]
    fn max_connections_clamped_high() {
        let cfg = Config::from_inputs(
            Some("postgres://localhost/db".into()),
            None,
            Some("999".into()),
        )
        .expect("ok");
        assert_eq!(cfg.max_connections, 100);
    }
}
