//! Lets the Download options page reach the server.

use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::failure::Failure;
use shared::source_pick::{request_failure, SendRequest};
use ui::{use_source_pick, Pending, PickHandle, PickMessage, PickServer, Transfers};

use api::models::user_settings::LossyFallback;

use crate::auth::use_auth;
use crate::web_player::use_studio;

/// A page of the calling view, which says `on_message`. One that `stays` is not closed by a
/// download.
pub fn use_download_options(stays: bool, on_message: EventHandler<PickMessage>) -> PickHandle {
    let auth = use_auth();
    let studio = use_studio();
    let server = PickServer {
        services: use_callback(move |()| -> Pending<Vec<String>> {
            Box::pin(async move {
                let on = auth.call(api::get_enabled_download_backends()).await;
                let ids = on.into_iter().flatten().map(|meta| meta.id.to_string());
                ids.collect()
            })
        }),
        takes_lossy: use_callback(move |()| -> Pending<bool> {
            Box::pin(async move {
                let settings = auth.call(api::get_user_settings()).await;
                let never = |choice: LossyFallback| choice == LossyFallback::Never;
                !settings.is_ok_and(|settings| never(settings.lossy_fallback))
            })
        }),
        has_folder: use_callback(move |()| -> Pending<bool> {
            Box::pin(async move {
                let folder = auth.call(api::get_user_folder()).await;
                !matches!(folder, Ok(None))
            })
        }),
        start: use_callback(move |query: DownloadQuery| -> Pending<Option<String>> {
            Box::pin(async move { auth.call(api::start_download_search(query)).await.ok() })
        }),
        poll: use_callback(move |search_id: String| -> Pending<_> {
            Box::pin(async move {
                let query = api::PollQuery { search_id };
                auth.call(api::poll_download_search(query)).await.ok()
            })
        }),
        send: use_callback(move |request: SendRequest| -> Pending<_> {
            Box::pin(async move {
                let request = api::DownloadRequest {
                    items: request.items,
                    search_id: request.search_id,
                };
                (auth.call(api::download(request)).await).map_err(|error| request_refusal(&error))
            })
        }),
        transfers: use_callback(move |()| Transfers {
            rows: studio.downloads.peek().values().cloned().collect(),
            loaded: studio.list_freshness.peek().allows_changes(),
        }),
    };
    use_source_pick(server, stays, on_message)
}

/// Why the server refused a whole request. None when it may have been carried out.
pub fn request_refusal(error: &ServerFnError) -> Option<Failure> {
    match error {
        ServerFnError::ServerError { code, details, .. } => {
            request_failure(*code, details.as_ref())
        }
        _ => None,
    }
}

/// False while the connection to the server is gone. A page older than the server gets no list
/// any more, which says nothing about its connection.
pub fn use_is_connected() -> bool {
    let studio = use_studio();
    (studio.outdated)() || !studio.list_freshness.get().holds_requests()
}
