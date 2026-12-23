//! Lets the Download options page reach the server, and keeps it while another section is shown.

use client_core::models::RemoteCatalogAlbum;
use client_core::sources::SourcesClient;
use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::source_pick::{SendRequest, Unanswered};
use ui::{
    use_direct_search, use_pick_held, use_pick_notice, use_player, use_source_pick, DirectSearch,
    Pending, PickHandle, PickHeld, PickNotice, PickServer,
};

use crate::desktop_state::{album_download_key, use_desktop_studio, DesktopStudio};

#[derive(Clone, Copy, PartialEq)]
pub struct SourcePicks {
    /// The page for an album of the catalog.
    pub pick: PickHandle,
    pub direct: DirectSearch,
    pub notice: PickNotice,
    pub held: Memo<Option<PickHeld>>,
    transfers_open: Signal<bool>,
}

impl SourcePicks {
    pub fn open_album(self, album: RemoteCatalogAlbum) {
        let query = DownloadQuery::new(Vec::new()).album((&album).into());
        self.pick.open(query, Vec::new());
    }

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
    let server = use_pick_server(studio);
    let on_queued = use_callback(move |query: DownloadQuery| {
        if let Some(album) = query.album {
            let key = album_download_key(&album.id, &album.artist, &album.title);
            studio.show_album_queued(key);
        }
    });
    let pick = use_source_pick(server, false, notice, on_queued);
    let found = use_source_pick(server, true, notice, on_queued);
    use_hook(|| pick.stand_beside(found));
    let direct = use_direct_search(found, server.services);
    let held = use_pick_held(
        move || player.offline_only(),
        move || studio.transfers_snapshot.read().connected,
    );
    // The pages of one server mean nothing to another.
    let address = use_memo(move || studio.config.read().soulbeet_base_url.clone());
    use_effect(move || {
        address.read();
        pick.forget();
        direct.forget();
    });
    use_context_provider(|| SourcePicks {
        pick,
        direct,
        notice,
        held,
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

fn use_pick_server(studio: DesktopStudio) -> PickServer {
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
        has_folder: use_callback(move |()| -> Pending<bool> {
            Box::pin(async move {
                let has = ask(studio, |sources| async move { sources.has_folder().await });
                has.await.unwrap_or(true)
            })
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
