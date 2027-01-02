//! Lets the Download options pages reach the server, and keeps them while another view is shown.

use dioxus::prelude::*;
use shared::download::{DownloadQuery, SentFileState};
use shared::failure::Failure;
use shared::metadata::CatalogAlbum;
use shared::source_pick::{request_failure, SendRequest, Unanswered};
use ui::{
    album_failure, friendly_error, use_album_asks_provider, use_direct_search,
    use_folder_answer_provider, use_offline_only_memo, use_pick_held, use_pick_notice,
    use_pick_session, use_player, use_source_pick, AlbumAsks, AutoDownloadSignal, DirectSearch,
    FolderAnswer, LibraryAlbum, Pending, PickHandle, PickHeld, PickNotice, PickServer,
};

use api::models::user_settings::LossyFallback;

use crate::auth::use_auth;
use crate::navidrome_web::find_albums;
use crate::views::{active_translator, SearchRouteQuery};
use crate::web_player::use_studio;

#[derive(Clone, Copy, PartialEq)]
pub struct SourcePicks {
    /// The page for an album or a song of the catalog.
    pub album: PickHandle,
    pub direct: DirectSearch,
    pub notice: PickNotice,
    pub held: Memo<Option<PickHeld>>,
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
        let is_open = self.album.is_open_now() || (is_direct && self.direct.pick().is_open_now());
        let is_same = *asked == SearchRouteQuery::default() || asked.q == searched.q;
        (is_open && is_same).then_some(searched)
    }
}

/// Belongs to the shell, so an answer counts after its view was left, and the page is as it was
/// when Search is shown again.
pub fn use_source_picks() -> SourcePicks {
    let auth = use_auth();
    let studio = use_studio();
    let player = use_player();
    let notice = use_pick_notice();
    let folder = use_folder_answer_provider(use_callback(move |()| -> Pending<Option<bool>> {
        Box::pin(async move {
            let folder = auth.call(api::get_user_folder()).await;
            folder.ok().map(|folder| folder.is_some())
        })
    }));
    let albums = use_albums(notice);
    let on_queued = use_callback(move |query: DownloadQuery| {
        let mut studio = studio;
        query.tracks.iter().for_each(|track| studio.song_was_sent(track));
        if let Some(album) = query.album {
            albums.sent(&album.id);
        }
    });
    let server = use_pick_server(folder);
    let session = use_pick_session(server, notice, on_queued);
    // What one listener sent, and where it goes, means nothing to the next one.
    let mut listener = use_hook(|| CopyValue::new(auth.peek_user_id()));
    use_effect(move || {
        let now = auth.user_id();
        if *listener.peek() != now {
            listener.set(now);
            session.forget();
            folder.forget();
        }
    });
    let album = use_source_pick(session, false);
    let held = use_pick_held(
        move || player.offline_only(),
        // A page older than the server gets no list any more, which says nothing of its connection.
        move || !(studio.outdated)() && studio.list_freshness.get().holds_requests(),
    );
    let direct = use_direct_search(use_source_pick(session, true), server.services, held.into());
    let searched = use_signal(SearchRouteQuery::default);
    use_context_provider(|| SourcePicks {
        album,
        direct,
        notice,
        held,
        searched,
    })
}

/// The ids of the services that are on.
fn use_services() -> Callback<(), Pending<Option<Vec<String>>>> {
    let auth = use_auth();
    use_callback(move |()| -> Pending<_> {
        Box::pin(async move {
            let on = auth.call(api::get_enabled_download_backends()).await.ok()?;
            Some(on.into_iter().map(|meta| meta.id.to_string()).collect())
        })
    })
}

/// The albums that were asked for with one press, and what the server says about them.
fn use_albums(notice: PickNotice) -> AlbumAsks {
    let auth = use_auth();
    let send = use_callback(move |album: CatalogAlbum| -> Pending<Result<String, String>> {
        Box::pin(async move {
            let query = DownloadQuery::new(vec![]).album(album.to_album());
            let request = api::AutoDownloadRequest { query };
            match auth.call(api::auto_download(request)).await {
                Ok(api::AutoDownloadResult::Accepted { batch_id }) => Ok(batch_id),
                Ok(api::AutoDownloadResult::Error(failure)) => {
                    Err(album_failure(&failure, active_translator()).to_string())
                }
                Err(error) => Err(friendly_error(&error)),
            }
        })
    });
    let mut studio = use_studio();
    let look = use_callback(move |text: String| -> Pending<Option<Vec<LibraryAlbum>>> {
        let info = studio.navidrome_info();
        Box::pin(async move {
            let found = find_albums(&info?, &text).await.ok()?;
            let albums = found.into_iter().map(|album| LibraryAlbum {
                id: album.id,
                artist: album.artist,
                title: album.name,
                songs: album.song_count,
            });
            Some(albums.collect())
        })
    });
    let AutoDownloadSignal(said) = use_context();
    let albums = use_album_asks_provider(notice, send, look, said);
    use_effect(move || {
        if studio.list_freshness.lists() > 0 {
            albums.listed();
        }
    });
    let account = use_memo(move || auth.user_id());
    let offline = use_offline_only_memo(use_player().state_signal());
    use_effect(move || {
        account.read();
        if offline() {
            studio.forget_acquires();
        }
        albums.forget();
    });
    albums
}

fn use_pick_server(folder: FolderAnswer) -> PickServer {
    let auth = use_auth();
    let studio = use_studio();
    let mut changes = use_hook(|| CopyValue::new(0));
    use_effect(move || {
        studio.downloads.read();
        *changes.write() += 1;
    });
    PickServer {
        services: use_services(),
        takes_lossy: use_callback(move |()| -> Pending<bool> {
            Box::pin(async move {
                let settings = auth.call(api::get_user_settings()).await;
                let never = |choice: LossyFallback| choice == LossyFallback::Never;
                !settings.is_ok_and(|settings| never(settings.lossy_fallback))
            })
        }),
        has_folder: use_callback(move |()| -> Pending<Option<bool>> {
            Box::pin(async move { folder.ask().await.known() })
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
