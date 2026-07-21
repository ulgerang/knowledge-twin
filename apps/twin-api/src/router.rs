//! Testable router construction.

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};
use sqlx::PgPool;
use twin_storage_postgres::PostgresStore;

use crate::handlers;

/// Shared application state passed to all handlers.
///
/// Wraps the [`PostgresStore`] in [`Arc`] so that [`AppState`] is [`Clone`],
/// as required by axum's `State` extractor. The `PgPool` is already cheaply
/// cloneable (internally `Arc`-backed).
#[derive(Clone)]
pub struct AppState {
    /// Canonical PostgreSQL store for append and query.
    pub store: Arc<PostgresStore>,
    /// Connection pool used for readiness probes.
    pub pool: PgPool,
}

/// Build the HTTP router with all service routes.
///
/// The router is returned without a running server so that tests can exercise
/// it via `tower::ServiceExt::oneshot` or by binding a test listener.
pub fn build_router(store: PostgresStore, pool: PgPool) -> Router {
    let state = AppState {
        store: Arc::new(store),
        pool,
    };
    Router::new()
        .route("/livez", get(handlers::livez))
        .route("/readyz", get(handlers::readyz))
        .route("/v1/events", post(handlers::create_event))
        .route("/v1/events/batch", post(handlers::create_event_batch))
        .route("/v1/query", post(handlers::query))
        .with_state(state)
}
