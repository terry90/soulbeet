//! The favorites of the listener as a section of the desktop Library, read from the local copy.

use std::rc::Rc;
use std::sync::Arc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;
use ui::{
    use_favorite_rows, use_player, FavoriteSongs, FavoritesLine, NoFavorites, NoFavoritesMessage,
    PlayerTrack, StudioNavSection, FAVORITE_SONGS,
};

use super::library_songs::LibrarySong;
use super::settings::SettingsTarget;
use crate::desktop_state::{load_library_starred_tracks, use_desktop_studio, StarredPlay};

const PAGE: usize = 100;

/// What the last read of the local copy gave.
#[derive(Clone, Default, PartialEq)]
struct Favorites {
    /// The sign-in they belong to.
    session: usize,
    /// By the count of the pressed hearts.
    began: u64,
    songs: Rc<[PlayerTrack]>,
    /// The server was asked at least once, so that no songs means none.
    known: bool,
    failed: bool,
}

#[component]
pub(super) fn FavoritesPanel(settings: Signal<Option<SettingsTarget>>) -> Element {
    let t = use_i18n();
    let player = use_player();
    let mut studio = use_desktop_studio();
    let mut read = use_signal(Favorites::default);
    let mut again = use_signal(|| 0u32);
    let limit = use_signal(|| PAGE);

    let session = move || {
        studio
            .core
            .read()
            .as_ref()
            .map_or(0, |core| Arc::as_ptr(core) as usize)
    };
    let revision = use_memo(move || studio.favorites_revision());
    let _reading = use_resource(move || {
        let core = studio.core.read().clone();
        let _ = (revision(), again());
        let began = studio.pressed_hearts.peek().now();
        async move {
            let Some(core) = core else { return };
            let session = Arc::as_ptr(&core) as usize;
            let songs = load_library_starred_tracks(&core).await;
            let known = core.has_synced().await.unwrap_or_default();
            // Another account may have signed in meanwhile.
            if studio
                .core
                .peek()
                .as_ref()
                .map(|now| Arc::as_ptr(now) as usize)
                != Some(session)
            {
                return;
            }
            let mut read = read.write();
            match songs {
                Ok(songs) => {
                    *read = Favorites {
                        session,
                        began,
                        songs: songs.into(),
                        known,
                        failed: false,
                    }
                }
                Err(err) => {
                    tracing::warn!("Could not read the favorites from the local library: {err}");
                    if read.session != session {
                        *read = Favorites {
                            session,
                            ..Favorites::default()
                        };
                    }
                    read.failed = true;
                }
            }
        }
    });

    let current = use_memo(move || {
        let read = read.read();
        if read.session != session() {
            return Favorites::default();
        }
        Favorites {
            songs: studio.favorites_now(&read.songs, read.began).into(),
            ..read.clone()
        }
    });
    let current = current();
    let offline = player.offline_only();
    let sync = studio.sync_status.read();
    // The local copy is as old as the last sync.
    let outdated = current.failed || (!offline && !sync.syncing && sync.last_error.is_some());
    let failed = outdated || (studio.local_files_failed)();
    let linked = is_linked(
        studio.config.read().navidrome.is_some(),
        studio
            .bootstrap
            .read()
            .as_ref()
            .map(|server| server.navidrome.is_some()),
    );
    let why = NoFavorites::why(
        linked,
        offline,
        current.known,
        failed,
        sync.syncing || (studio.refreshing_favorites)(),
    );
    let songs = current.songs;
    let rows = use_favorite_rows(FAVORITE_SONGS, &songs[..songs.len().min(limit())]);
    let known = current.known || !songs.is_empty();
    let playable = songs.clone();
    let retry = move |()| {
        again += 1;
        studio.refresh_favorites();
    };

    rsx! {
        div { class: "space-y-[8px]",
            FavoritesLine {
                count: known.then_some(songs.len() as u64),
                held: !songs.iter().any(|track| !offline || track.is_offline_cached),
                refresh_failed: outdated && !songs.is_empty(),
                busy: (studio.refreshing_favorites)(),
                on_retry: retry,
                on_play: move |shuffled| {
                    let how = if shuffled { StarredPlay::Shuffle } else { StarredPlay::All };
                    studio.play_starred(player, playable.to_vec(), how, t);
                },
            }
            if songs.is_empty() {
                NoFavoritesMessage {
                    why,
                    on_connect: move |()| {
                        settings.set(Some(SettingsTarget::Account));
                        studio.active_section.set(StudioNavSection::Settings);
                    },
                    on_retry: retry,
                    on_find: move |()| studio.active_section.set(StudioNavSection::Search),
                    on_go_online: move |()| player.set_offline_only(false),
                }
            } else {
                FavoriteSongs {
                    for (nth, track) in songs.iter().take(limit()).enumerate() {
                        LibrarySong {
                            key: "{track.id}",
                            track: track.clone(),
                            among_favorites: rows.clone(),
                            on_play: {
                                let all = songs.clone();
                                move |()| {
                                    studio.play_collection(player, all.to_vec(), nth, t.library_favorites());
                                }
                            },
                        }
                    }
                    ui::TrackPageEnd { limit, total: songs.len(), page_size: PAGE }
                }
            }
        }
    }
}

/// Whether a music server is linked. The sign-in saved it only if it was linked by then, `server`
/// is what Soulbeet said since. None until that is known.
fn is_linked(saved: bool, server: Option<bool>) -> Option<bool> {
    saved.then_some(true).or(server)
}

#[cfg(test)]
mod tests {
    use super::is_linked;

    #[test]
    fn a_music_server_linked_after_the_sign_in_counts() {
        assert_eq!(is_linked(false, None), None);
        assert_eq!(is_linked(false, Some(false)), Some(false));
        assert_eq!(is_linked(false, Some(true)), Some(true));
        assert_eq!(is_linked(true, None), Some(true));
    }
}
