//! Lets the Download options page reach the server, and keeps it while another section is shown.

use client_core::models::RemoteCatalogAlbum;
use client_core::sources::SourcesClient;
use dioxus::prelude::*;
use shared::download::DownloadQuery;
use shared::source_pick::SendRequest;
use ui::{
    use_pick_notice, use_source_pick, Pending, PickHandle, PickMessage, PickNotice, PickServer,
    Transfers,
};

use crate::desktop_state::{use_desktop_studio, DesktopStudio};

#[derive(Clone, Copy, PartialEq)]
pub struct SourcePicks {
    pub pick: PickHandle,
    pub notice: PickNotice,
    /// What the page was opened for.
    album: Signal<Option<RemoteCatalogAlbum>>,
    transfers_open: Signal<bool>,
}

impl SourcePicks {
    pub fn open_album(self, album: RemoteCatalogAlbum) {
        let query = DownloadQuery::new(Vec::new()).album((&album).into());
        let mut opened_for = self.album;
        opened_for.set(Some(album));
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
    let notice = use_pick_notice();
    let album = use_signal(|| None::<RemoteCatalogAlbum>);
    let server = pick_server(studio);
    let on_message = use_callback(move |message: PickMessage| {
        if message.all_queued {
            if let Some(album) = album.peek().as_ref() {
                studio.show_album_queued(album);
            }
        }
        notice.show(message);
    });
    let pick = use_source_pick(server, false, on_message);
    use_context_provider(|| SourcePicks {
        pick,
        notice,
        album,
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

fn pick_server(studio: DesktopStudio) -> PickServer {
    PickServer {
        services: use_callback(move |()| -> Pending<Vec<String>> {
            Box::pin(async move {
                let on = ask(studio, |sources| async move { sources.services().await });
                on.await.unwrap_or_default()
            })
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
        transfers: use_callback(move |()| {
            let snapshot = studio.transfers_snapshot.peek();
            Transfers {
                rows: (snapshot.cards.iter())
                    .flat_map(|card| card.rows.iter().cloned())
                    .collect(),
                loaded: snapshot.freshness.allows_changes(),
            }
        }),
    }
}
