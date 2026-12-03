//! The server crate's one module tree.
//!
//! Integration tests in `tests/` drive the real runtime (`AppState` +
//! `gql::execute_full`) through this facade without going through the HTTP
//! layer, and `main.rs` builds its router from the same modules rather than
//! declaring a second copy of them. Compiling the tree twice used to make
//! every item that only the library facade reaches look dead from the
//! binary's side, which buried real dead code in a dozen false positives.

pub mod action;
pub mod approvals_cli;
pub mod auth;
pub mod codegen;
pub mod commands;
pub mod config_store;
pub mod connect;
pub mod connector_webhook;
pub mod connectors;
pub mod credentials;
pub mod cron;
pub mod endpoint_auth;
pub mod events;
pub mod file_disk;
pub mod files;
pub mod gql;
pub mod help;
pub mod introspect;
pub mod invoke;
pub mod journal;
pub mod jwt;
pub mod local;
pub mod mcp;
pub mod memory_cli;
pub mod metadata_env;
pub mod migrate;
pub mod notifications;
pub mod notifications_cli;
pub mod otlp;
pub mod panel;
pub mod pgtls;
pub mod pool_ceiling;
pub mod processes;
pub mod ratelimit;
pub mod remote;
pub mod rest;
pub mod scim;
pub mod secrets;
pub mod session_resolution;
pub mod shutdown;
pub mod state;
pub mod telemetry;
pub mod tenancy_cli;
pub mod transform;
pub mod upstream;
pub mod validate;
pub mod ws;

/// What `donat mcp pin` reads: an upstream's `initialize` answer and its
/// tools, listed once with the deployment's credential.
///
/// `authorization` is the `Authorization` value an OAuth2 upstream is listed
/// with, read from the credential store; `None` for any other credential.
pub async fn mcp_gateway_list_tools(
    upstream: &donat_metadata::upstreams::McpUpstream,
    authorization: Option<&str>,
) -> Result<(serde_json::Value, Vec<serde_json::Value>), String> {
    mcp::gateway::list_tools(upstream, authorization).await
}

/// The release this binary is: the tag the release workflow built it for
/// (`DONAT_RELEASE_VERSION` at build time, without its `v`), else the crate's
/// own version for a build from a working tree.
pub fn version() -> &'static str {
    match option_env!("DONAT_RELEASE_VERSION") {
        Some(release) if !release.trim().is_empty() => release.trim().trim_start_matches('v'),
        _ => env!("CARGO_PKG_VERSION"),
    }
}
