//! Library exports for the Knowledge Twin HTTP API.
//!
//! The binary entry point lives in [`main.rs`]. This module re-exports router
//! construction and configuration so that integration tests can exercise the
//! HTTP layer without spawning a subprocess.

mod config;
mod error;
mod handlers;
mod router;

pub use config::Config;
pub use error::ApiError;
pub use router::{AppState, build_router};
