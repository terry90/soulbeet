//! How the website asks its server for the messages about shared music and for their songs.

use std::collections::HashMap;

use dioxus::prelude::*;
use shared::inbox::{InboxAct, INBOX_PAGE};
use ui::{
    friendly_error, Auth, CoverArtMode, InboxRequests, PlayerTrack, ShareInbox, SharedSongsFailure,
    SharedSongsRequest, SharedSongsRequests, SharedTracks,
};

use super::{use_studio, WebStudioContext};
use crate::auth::use_auth;

pub(super) fn use_web_share_inbox(auth: Auth) -> ShareInbox {
    let list = use_callback(move |()| -> ui::InboxAnswer<_> {
        Box::pin(async move {
            let page = api::list_notifications(Some(INBOX_PAGE), Some(0), Some(false));
            auth.call(page).await.map_err(|error| (&error).into())
        })
    });
    let write = use_callback(move |act: InboxAct| -> ui::InboxAnswer<u64> {
        Box::pin(async move {
            let answer = match act {
                InboxAct::ReadAll { up_to } => {
                    let read = api::mark_notifications_read(Vec::new(), true, up_to);
                    auth.call(read).await
                }
                InboxAct::Read(ids) => {
                    auth.call(api::mark_notifications_read(ids, false, None))
                        .await
                }
                InboxAct::Dismiss(ids) => auth.call(api::dismiss_notifications(ids, false)).await,
            };
            answer
                .map(|answer| answer.unread_count)
                .map_err(|error| (&error).into())
        })
    });
    ui::use_share_inbox(InboxRequests { list, write })
}

fn failure(error: ServerFnError) -> SharedSongsFailure {
    let words = error.to_string().to_ascii_lowercase();
    match ["404", "not found", "no longer available"]
        .iter()
        .any(|gone| words.contains(gone))
    {
        true => SharedSongsFailure::Gone,
        false => SharedSongsFailure::Failed(friendly_error(&error)),
    }
}

pub fn use_shared_songs_requests() -> SharedSongsRequests {
    let auth = use_auth();
    let studio = use_studio();
    // The songs of the last share, as Navidrome knows them.
    let known = use_signal(HashMap::<String, PlayerTrack>::new);
    SharedSongsRequests {
        load: use_callback(
            move |request: SharedSongsRequest| -> ui::SharedSongsAnswer {
                Box::pin(async move {
                    let batch = api::get_share_batch(request.batch_id, request.recipient_user_id);
                    auth.call(batch).await.map_err(failure)
                })
            },
        ),
        tracks: use_callback(move |wanted| Box::pin(tracks(studio, known, wanted)) as _),
    }
}

async fn tracks(
    studio: WebStudioContext,
    mut known: Signal<HashMap<String, PlayerTrack>>,
    wanted: SharedTracks,
) -> Vec<PlayerTrack> {
    use futures::stream::{self, StreamExt};

    if wanted.ahead {
        known.write().clear();
    }
    let songs = wanted
        .plain(CoverArtMode::Web)
        .into_iter()
        .map(|song| async move {
            let ready = known.peek().get(&song.id).cloned();
            match ready {
                Some(ready) => ready,
                None => fetched(studio, &song.id).await.unwrap_or(song),
            }
        });
    let songs: Vec<PlayerTrack> = stream::iter(songs).buffered(6).collect().await;
    known
        .write()
        .extend(songs.iter().map(|song| (song.id.clone(), song.clone())));
    songs
        .into_iter()
        .map(|mut song| {
            studio.normalize_pending_discovery_track(&mut song);
            studio.apply_curation_overrides(&mut song);
            song
        })
        .collect()
}

#[cfg(feature = "web")]
async fn fetched(studio: WebStudioContext, song_id: &str) -> Option<PlayerTrack> {
    let server = studio.navidrome_info()?;
    crate::navidrome_web::fetch_song(&server, song_id)
        .await
        .ok()?
}

#[cfg(not(feature = "web"))]
async fn fetched(_studio: WebStudioContext, _song_id: &str) -> Option<PlayerTrack> {
    None
}
