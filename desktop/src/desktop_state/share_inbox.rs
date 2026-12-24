//! How this app asks its server for the messages about shared music and for their songs.

use std::collections::HashMap;
use std::sync::Arc;

use client_core::error::CoreError;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::inbox::{InboxAct, INBOX_PAGE};
use ui::{
    CoverArtMode, InboxAnswer, InboxFailure, InboxRequests, PlayerTrack, ShareInbox,
    SharedSongsAnswer, SharedSongsFailure, SharedSongsRequest, SharedSongsRequests, SharedTracks,
};

use super::{discard_error, load_pending_discovery_map, local_track_to_player_track};
use super::{use_desktop_studio, DesktopStudio};

type Core = Signal<Option<Arc<SoulbeetCore>>>;

fn failure(error: CoreError) -> InboxFailure {
    match error {
        CoreError::ServerHttp { status, .. } => InboxFailure::from_status(status),
        CoreError::Offline(_) | CoreError::NotConfigured(_) | CoreError::Url(_) => {
            InboxFailure::Refused
        }
        _ => InboxFailure::Unclear,
    }
}

async fn write(core: &SoulbeetCore, act: InboxAct) -> Result<u64, CoreError> {
    match act {
        InboxAct::ReadAll { up_to } => core.mark_all_notifications_read(up_to.as_deref()).await,
        InboxAct::Read(ids) => core.mark_notifications_read(&ids, false).await,
        InboxAct::Dismiss(ids) => core.dismiss_notifications(&ids, false).await,
    }
}

pub(super) fn use_desktop_share_inbox(core: Core) -> ShareInbox {
    let list = use_callback(move |()| -> InboxAnswer<_> {
        let core = core.peek().clone();
        Box::pin(async move {
            let core = core.ok_or(InboxFailure::Refused)?;
            let page = core.list_notifications(Some(INBOX_PAGE as u32), Some(0), Some(false));
            page.await.map_err(failure)
        })
    });
    let write = use_callback(move |act| -> InboxAnswer<u64> {
        let core = core.peek().clone();
        Box::pin(async move {
            let core = core.ok_or(InboxFailure::Refused)?;
            write(&core, act).await.map_err(failure)
        })
    });
    ui::use_share_inbox(InboxRequests { list, write })
}

pub fn use_shared_songs_requests() -> SharedSongsRequests {
    let studio = use_desktop_studio();
    SharedSongsRequests {
        load: use_callback(move |request: SharedSongsRequest| -> SharedSongsAnswer {
            Box::pin(load(studio, request))
        }),
        tracks: use_callback(move |wanted: SharedTracks| {
            let core = studio.core.peek().clone();
            Box::pin(async move { tracks(core.as_deref(), &wanted).await }) as _
        }),
    }
}

async fn load(
    studio: DesktopStudio,
    request: SharedSongsRequest,
) -> Result<shared::notifications::ShareBatchDetailDto, SharedSongsFailure> {
    let t = studio.settings_translator();
    let Some(core) = studio.core.peek().clone() else {
        return Err(SharedSongsFailure::Failed(
            t.errors_server_unreachable().into(),
        ));
    };
    let batch = core.get_share_batch(&request.batch_id, request.recipient_user_id.as_deref());
    batch.await.map_err(|error| match error {
        CoreError::ServerHttp { status: 404, .. } => SharedSongsFailure::Gone,
        error => SharedSongsFailure::Failed(discard_error(t, &error)),
    })
}

/// A song that was shared a moment ago may not be in the library on this device yet.
async fn tracks(core: Option<&SoulbeetCore>, wanted: &SharedTracks) -> Vec<PlayerTrack> {
    let songs = wanted.plain(CoverArtMode::Desktop);
    let Some(core) = core else {
        return songs;
    };
    let ids: Vec<String> = songs.iter().map(|song| song.id.clone()).collect();
    let known = core.get_tracks_by_ids(&ids).await.unwrap_or_default();
    let cached = core.auto_browse();
    let cached = cached
        .offline_track_set_for(ids.iter().map(String::as_str))
        .await;
    let cached = cached.unwrap_or_default();
    let waiting = load_pending_discovery_map(core).await;
    let mut known: HashMap<String, PlayerTrack> = (known.iter())
        .map(|track| {
            let track = local_track_to_player_track(track, &cached, &waiting);
            (track.id.clone(), track)
        })
        .collect();
    songs
        .into_iter()
        .map(|song| known.remove(&song.id).unwrap_or(song))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_server_that_answered_has_refused() {
        let http = |status| CoreError::ServerHttp {
            status,
            body: String::new(),
        };
        assert_eq!(failure(http(503)), InboxFailure::Refused);
        assert_eq!(failure(http(504)), InboxFailure::Unclear);
        assert_eq!(
            failure(CoreError::Offline("offline".into())),
            InboxFailure::Refused
        );
        assert_eq!(
            failure(CoreError::WebSocket("cut off".into())),
            InboxFailure::Unclear
        );
    }
}
