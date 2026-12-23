use dioxus::prelude::*;
use shared::waiting::{FoundSources, WaitingRequest};

#[cfg(feature = "server")]
use crate::{core::waiting, db::DB, ledger::LEDGER, server_fns::failure_error, AuthSession};

/// Lists the songs and albums the signed-in user has to pick a source for. A song of an imported
/// playlist says so.
#[get("/api/downloads/waiting", auth: AuthSession)]
pub async fn waiting_requests() -> Result<Vec<WaitingRequest>, ServerFnError> {
    (waiting::list(&DB, &LEDGER, &auth.0).await).map_err(failure_error)
}

/// The sources that were found for one of them. Null when it waits no more.
#[post("/api/downloads/waiting/sources", auth: AuthSession)]
pub async fn waiting_sources(job_id: String) -> Result<Option<FoundSources>, ServerFnError> {
    (waiting::sources(&DB, &LEDGER, &auth.0, &job_id).await).map_err(failure_error)
}

/// Takes one of them off the list without a download.
#[post("/api/downloads/waiting/dismiss", auth: AuthSession)]
pub async fn dismiss_waiting(job_id: String) -> Result<(), ServerFnError> {
    (waiting::dismiss(&DB, &LEDGER, &auth.0, &job_id).await).map_err(failure_error)
}
