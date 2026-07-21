//! Knowledge Twin loopback HTTP API binary.
//!
//! Provides health, event-ingest, and hybrid-query endpoints backed by the
//! PostgreSQL canonical store. Designed for loopback-only deployment behind
//! an authenticated proxy.
//!
//! # Configuration (environment variables)
//!
//! | Variable | Default | Description |
//! |----------|---------|-------------|
//! | `KT_DATABASE_URL` | _required_ | PostgreSQL connection string |
//! | `KT_BIND_ADDR` | `127.0.0.1:8787` | Loopback bind address |
//! | `KT_MAX_CONNECTIONS` | `10` | Maximum database pool connections |

use sqlx::postgres::PgPoolOptions;
use twin_api::Config;
use twin_api::build_router;
use twin_storage_postgres::{PostgresStore, migrate};

#[tokio::main]
async fn main() {
    let config = match Config::from_env() {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {msg}");
            std::process::exit(2);
        }
    };

    let pool = match PgPoolOptions::new()
        .max_connections(config.max_connections)
        .connect(&config.database_url)
        .await
    {
        Ok(pool) => pool,
        Err(_) => {
            eprintln!("error: failed to connect to the database — check KT_DATABASE_URL");
            std::process::exit(1);
        }
    };

    if migrate(&pool).await.is_err() {
        eprintln!("error: failed to apply database migrations");
        std::process::exit(1);
    }

    let store = PostgresStore::new(pool.clone());
    let app = build_router(store, pool);

    let listener = match tokio::net::TcpListener::bind(config.bind_addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: failed to bind to {}: {e}", config.bind_addr);
            std::process::exit(1);
        }
    };

    eprintln!("knowledge-twin API listening on {}", config.bind_addr);

    if let Err(e) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        eprintln!("error: server error: {e}");
        std::process::exit(1);
    }
}

/// Wait for SIGINT or SIGTERM to initiate graceful shutdown.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    eprintln!("shutdown signal received, draining connections…");
}
