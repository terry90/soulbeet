//! Lets the Download options page reach the server, and keeps it while another section is shown.

use client_core::error::CoreError;
use client_core::models::RemoteCatalogAlbum;
use client_core::sources::SourcesClient;
use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::metadata::CatalogAlbum;
use shared::source_pick::{SendRequest, Unanswered};
use shared::waiting::FoundSources;
use ui::{
    album_failure, use_album_asks_provider, use_direct_search, use_folder_answer_provider,
    use_pick_held, use_pick_notice, use_pick_session, use_player, use_source_pick, DirectSearch,
    FolderAnswer, LibraryAlbum, Pending, PickHandle, PickHeld, PickMessage, PickNotice, PickServer,
    StudioNavSection,
};

use crate::desktop_state::{discard_error, use_desktop_studio, DesktopStudio, NoSureSource};

#[derive(Clone, Copy, PartialEq)]
pub struct SourcePicks {
    /// The page for an album of the catalog.
    pub pick: PickHandle,
    pub direct: DirectSearch,
    pub notice: PickNotice,
    pub held: Memo<Option<PickHeld>>,
    /// Shows the sources that were found for a song or an album, or looks for some.
    pub pick_source: Callback<DownloadQuery>,
    transfers_open: Signal<bool>,
}

impl SourcePicks {
    /// Shows the transfers over the page that is open.
    pub fn view_transfers(self) {
        let mut transfers_open = self.transfers_open;
        transfers_open.set(true);
    }
}

/// Belongs to the shell, so the page is as it was left when Search is shown again.
pub fn use_source_picks(transfers_open: Signal<bool>) -> SourcePicks {
    let mut studio = use_desktop_studio();
    let player = use_player();
    let notice = use_pick_notice();
    let folder = use_folder_answer_provider(use_callback(move |()| -> Pending<Option<bool>> {
        Box::pin(ask(studio, |sources| async move { sources.has_folder().await }))
    }));
    let server = use_pick_server(studio, folder);
    let send = use_callback(move |album: CatalogAlbum| -> Pending<Result<String, String>> {
        let t = studio.settings_translator();
        Box::pin(async move {
            let Some(core) = studio.core.peek().clone() else {
                return Err(t.errors_server_unreachable().to_string());
            };
            let album = RemoteCatalogAlbum::from(album);
            let mut asked = studio.albums_asked;
            asked += 1;
            let batch = core.download_remote_album(&album).await;
            asked -= 1;
            batch.map_err(|error| match error {
                CoreError::DownloadRefused(failure) => album_failure(&failure, t).to_string(),
                error => discard_error(t, &error),
            })
        })
    });
    let look = use_callback(move |text: String| -> Pending<Option<Vec<LibraryAlbum>>> {
        let core = studio.core.peek().clone();
        Box::pin(async move {
            let found = core?.search_local(&text, 100).await.ok()?;
            let albums = found.local_albums.into_iter().map(|album| LibraryAlbum {
                id: album.id,
                artist: album.artist_name,
                title: album.name,
                songs: u32::try_from(album.song_count).unwrap_or(0),
            });
            Some(albums.collect())
        })
    });
    let albums = use_album_asks_provider(notice, send, look, studio.auto_downloads);
    let lists = use_memo(move || studio.transfers_snapshot.read().lists);
    use_effect(move || {
        if lists() > 0 {
            albums.listed();
        }
    });
    let on_queued = use_callback(move |query: DownloadQuery| {
        for track in &query.tracks {
            studio.song_was_sent(track);
        }
        if let Some(album) = query.album {
            albums.sent(&album.id);
        }
    });
    let session = use_pick_session(server, notice, on_queued);
    let pick = use_source_pick(session, false);
    let held = use_pick_held(
        move || player.offline_only(),
        move || studio.list_freshness(player).holds_requests(),
    );
    let direct = use_direct_search(use_source_pick(session, true), server.services, held.into());
    let show = use_callback(
        move |(query, found): (DownloadQuery, Option<FoundSources>)| {
            match found {
                Some(found) => pick.open_found(&found.search_id, found.groups, query),
                None => pick.open(query, Vec::new()),
            }
            let mut transfers_open = transfers_open;
            transfers_open.set(false);
            // The page is one of Search.
            if *studio.active_section.peek() != StudioNavSection::Search {
                studio.active_section.set(StudioNavSection::Search);
            }
        },
    );
    // Whose sources the server is asked for, so that a second press asks nothing.
    let mut asked = use_signal(|| None::<String>);
    let pick_source = use_callback(move |query: DownloadQuery| {
        let t = studio.settings_translator();
        if player.offline_only() {
            studio.notices.show(t.modal_offline_refused().into());
            return;
        }
        let known = match &query.album {
            Some(album) => (albums.found(&album.id))
                .map(|(search_id, groups)| FoundSources { search_id, groups }),
            None => studio.choice_for(&query),
        };
        let (Some(request), None) = (studio.waiting_for(&query), &known) else {
            show.call((query, known));
            return;
        };
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        if asked.peek().is_some() {
            return;
        }
        asked.set(Some(request.job_id.clone()));
        spawn(async move {
            let found = core.waiting_sources(&request.job_id).await;
            let is_wanted = asked.peek().as_ref() == Some(&request.job_id);
            asked.set(None);
            if !is_wanted || !studio.is_current_core(&core) {
                return;
            }
            match found {
                Ok(Some(found)) => show.call((query, Some(found))),
                // It was answered on another device.
                Ok(None) => (studio.notices).show(t.search_reason_on_its_way(request.title())),
                Err(error) => studio.notices.show(discard_error(t, &error)),
            }
        });
    });
    // It is told here, so that its notice leads to the choice from every page.
    use_effect(move || {
        let Some(NoSureSource { title, choice }) = studio.no_sure_source.read().clone() else {
            return;
        };
        studio.no_sure_source.set(None);
        notice.show(PickMessage {
            text: studio.settings_translator().search_toast_no_match(&title),
            all_queued: false,
            detail: None,
            transfers: false,
            choice: Some(choice.query),
            opened_for: None,
        });
    });
    // The pages of one server mean nothing to another.
    let address = use_memo(move || studio.config.read().soulbeet_base_url.clone());
    use_effect(move || {
        address.read();
        asked.set(None);
        session.forget();
        direct.forget();
        folder.forget();
        albums.forget();
    });
    // The window is there before the connection is, and nobody can be asked in Offline Only.
    let online = use_memo(move || studio.core.read().is_some() && !player.offline_only());
    use_effect(move || {
        if online() {
            folder.check();
        } else {
            albums.forget();
        }
    });
    use_context_provider(|| SourcePicks {
        pick,
        direct,
        notice,
        held,
        pick_source,
        transfers_open,
    })
}

/// The answer of one call, or none while there is no server to ask.
async fn ask<T, F>(studio: DesktopStudio, call: impl FnOnce(SourcesClient) -> F) -> Option<T>
where
    F: std::future::Future<Output = client_core::error::CoreResult<T>>,
{
    let core = studio.core.peek().clone()?;
    let sources = core.sources().ok()?.clone();
    let answer = call(sources).await;
    if let Err(error) = &answer {
        tracing::warn!("asking for sources failed: {error}");
    }
    answer.ok()
}

fn use_pick_server(studio: DesktopStudio, folder: FolderAnswer) -> PickServer {
    let mut changes = use_hook(|| CopyValue::new(0));
    use_effect(move || {
        studio.transfers_snapshot.read();
        *changes.write() += 1;
    });
    PickServer {
        services: use_callback(move |()| -> Pending<Option<Vec<String>>> {
            Box::pin(ask(
                studio,
                |sources| async move { sources.services().await },
            ))
        }),
        takes_lossy: use_callback(move |()| -> Pending<bool> {
            Box::pin(async move {
                let takes = ask(studio, |sources| async move { sources.takes_lossy().await });
                takes.await.unwrap_or(true)
            })
        }),
        has_folder: use_callback(move |()| -> Pending<Option<bool>> {
            Box::pin(async move { folder.ask().await.known() })
        }),
        start: use_callback(move |query: DownloadQuery| -> Pending<Option<String>> {
            Box::pin(ask(studio, |sources| async move {
                sources.start_search(&query).await
            }))
        }),
        poll: use_callback(move |search_id: String| -> Pending<_> {
            Box::pin(ask(studio, |sources| async move {
                sources.poll_search(&search_id).await
            }))
        }),
        send: use_callback(move |request: SendRequest| -> Pending<_> {
            Box::pin(async move {
                let core = studio.core.peek().clone().ok_or(None)?;
                let sources = core.sources().map_err(|_| None)?.clone();
                sources.queue(&request.search_id, &request.items).await
            })
        }),
        sent: use_callback(move |asked: Unanswered| -> Pending<_> {
            Box::pin(ask(studio, |sources| async move {
                sources.sent(&asked.search_id, &asked.files).await
            }))
        }),
        transfers: use_callback(move |()| {
            let snapshot = studio.transfers_snapshot.peek();
            let rows = snapshot.cards.iter().flat_map(|card| card.rows.iter());
            rows.cloned().collect()
        }),
        transfers_change: use_callback(move |()| changes()),
    }
}
