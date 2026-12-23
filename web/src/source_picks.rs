//! Lets the Download options pages reach the server, and keeps them while another view is shown.

use std::collections::HashSet;

use dioxus::prelude::*;
use shared::download::{DownloadQuery, SentFileState};
use shared::failure::Failure;
use shared::source_pick::{request_failure, SendRequest, Unanswered};
use ui::{
    use_pick_held, use_pick_notice, use_pick_session, use_player, use_source_pick, Pending,
    PickHandle, PickHeld, PickNotice, PickServer,
};

use api::models::user_settings::LossyFallback;

use crate::auth::use_auth;
use crate::views::SearchRouteQuery;
use crate::web_player::use_studio;

#[derive(Clone, Copy, PartialEq)]
pub struct SourcePicks {
    /// The page for an album or a song of the catalog.
    pub album: PickHandle,
    /// The results of Direct search, which stay after a download.
    pub direct: PickHandle,
    pub notice: PickNotice,
    pub held: Memo<Option<PickHeld>>,
    /// The services that are ticked for Direct search.
    pub direct_services: Signal<HashSet<String>>,
    /// What Search was last asked, so that a page that is still open has the same view around it.
    searched: Signal<SearchRouteQuery>,
}

impl SourcePicks {
    pub fn remember_search(self, asked: SearchRouteQuery) {
        let mut searched = self.searched;
        if *searched.peek() != asked {
            searched.set(asked);
        }
    }

    /// The search of the page that was left open, unless `asked` is another one.
    pub fn left_open(self, asked: &SearchRouteQuery) -> Option<SearchRouteQuery> {
        let searched = self.searched.peek().clone();
        let is_direct = searched.mode.as_deref() == Some("direct");
        let is_open = self.album.is_open_now() || (is_direct && self.direct.is_open_now());
        let is_same = *asked == SearchRouteQuery::default() || asked.q == searched.q;
        (is_open && is_same).then_some(searched)
    }
}

/// Belongs to the shell, so an answer counts after its view was left, and the page is as it was
/// when Search is shown again.
pub fn use_source_picks() -> SourcePicks {
    let studio = use_studio();
    let player = use_player();
    let notice = use_pick_notice();
    let session = use_pick_session(use_pick_server(), notice, use_callback(|_| {}));
    // What one listener sent means nothing to the next one.
    let auth = use_auth();
    let mut listener = use_hook(|| CopyValue::new(auth.peek_user_id()));
    use_effect(move || {
        let now = auth.user_id();
        if *listener.peek() != now {
            listener.set(now);
            session.forget();
        }
    });
    let album = use_source_pick(session, false);
    let direct = use_source_pick(session, true);
    let held = use_pick_held(
        move || player.offline_only(),
        move || (studio.ws_connected)(),
    );
    let direct_services = use_signal(HashSet::new);
    let searched = use_signal(SearchRouteQuery::default);
    use_context_provider(|| SourcePicks {
        album,
        direct,
        notice,
        held,
        direct_services,
        searched,
    })
}

fn use_pick_server() -> PickServer {
    let auth = use_auth();
    let studio = use_studio();
    let mut changes = use_hook(|| CopyValue::new(0));
    use_effect(move || {
        studio.downloads.read();
        *changes.write() += 1;
    });
    PickServer {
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
        has_folder: use_callback(move |()| -> Pending<Option<bool>> {
            Box::pin(async move {
                let folder = auth.call(api::get_user_folder()).await;
                folder.ok().map(|folder| folder.is_some())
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
        sent: use_callback(
            move |asked: Unanswered| -> Pending<Option<Vec<SentFileState>>> {
                Box::pin(async move {
                    let request = api::SentFilesRequest {
                        files: asked.files,
                        search_id: asked.search_id,
                    };
                    auth.call(api::sent_files(request)).await.ok()
                })
            },
        ),
        transfers: use_callback(move |()| studio.downloads.peek().values().cloned().collect()),
        transfers_change: use_callback(move |()| changes()),
    }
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
