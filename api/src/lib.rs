pub mod auth;
#[cfg(feature = "server")]
pub mod base_url;
pub mod build_id;
#[cfg(feature = "server")]
pub(crate) mod capped_body;
pub mod config;
#[cfg(feature = "server")]
pub mod connection;
pub mod connections;
#[cfg(feature = "server")]
pub mod core;
#[cfg(feature = "server")]
pub mod cover_art;
pub mod crypto;
#[cfg(feature = "server")]
pub mod csrf;
pub mod db;
#[cfg(feature = "server")]
pub mod events;
pub mod folder_policy;
pub mod globals;
#[cfg(feature = "server")]
pub mod handoff;
#[cfg(feature = "server")]
pub mod hang_up;
#[cfg(feature = "server")]
pub mod healthz;
#[cfg(feature = "server")]
pub mod import_queue;
#[cfg(feature = "server")]
pub mod importer_health;
#[cfg(feature = "server")]
pub mod ledger;
#[cfg(feature = "server")]
pub mod login_limiter;
#[cfg(feature = "server")]
pub mod mcp;
pub mod models;
#[cfg(feature = "server")]
pub mod navidrome_proxy;
#[cfg(feature = "server")]
mod navidrome_proxy_transcode;
#[cfg(feature = "server")]
pub mod oauth;
#[cfg(feature = "server")]
pub mod oidc;
#[cfg(feature = "server")]
pub mod secret_key;
pub mod security;
pub mod services;
#[cfg(feature = "server")]
pub(crate) mod ssrf;
#[cfg(feature = "server")]
pub mod transfer_registry;
#[cfg(feature = "server")]
pub mod ws_diagnostics;

pub mod server_fns;
#[cfg(all(test, feature = "server"))]
mod test_log;
#[cfg(all(test, feature = "server"))]
mod test_navidrome;

pub use server_fns::*;
