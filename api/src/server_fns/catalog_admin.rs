use dioxus::prelude::*;
use shared::catalog_admin::{CatalogControl, CatalogStatus};

#[cfg(feature = "server")]
use crate::server_fns::failure_error;
#[cfg(feature = "server")]
use crate::AdminSession;

/// The music catalog on this server, and what an install or update would need.
#[get("/api/system/catalog", _: AdminSession)]
pub async fn get_catalog_status() -> Result<CatalogStatus, ServerFnError> {
    crate::core::music_catalog::status()
        .await
        .map_err(failure_error)
}

/// An installation goes on after the answer. `get_catalog_status` tells how far it is.
#[post("/api/system/catalog/control", _: AdminSession)]
pub async fn control_catalog(action: CatalogControl) -> Result<CatalogStatus, ServerFnError> {
    crate::core::music_catalog::control(action)
        .await
        .map_err(failure_error)
}
