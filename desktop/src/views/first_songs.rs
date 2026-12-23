//! What Home says about the songs of the library: the guide when there are none, and grey bars or
//! the reason while nobody knows.

use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;
use ui::{
    use_i18n, use_player, Arriving, FirstSongs, FirstSongsWaiting, GuideFolder, GuideHold,
    GuidePlace, GuideSettings, GuideSettling, IconMusic, ImportWindow, LibraryEmptyActions, ListMessage,
    NavidromeOnboardingState, PlaylistImportModal, StudioNavSection, Translator,
    Unread, GUIDE_PLACE,
};

use crate::desktop_state::{
    load_home_snapshot, use_desktop_studio, use_import_service, DesktopStudio, HomeSnapshot,
    SyncProblem, SyncUiStatus,
};
use crate::library_imports::DesktopImports;
use crate::views::ActivityTab;

/// Home as read from this computer.
#[derive(Clone, PartialEq, Default)]
pub(super) struct HomeRead {
    pub data: HomeSnapshot,
    /// The library had been brought over from the server before this was read.
    synced: bool,
}

/// `None` while the local library is not open yet.
pub(super) async fn read_home(studio: DesktopStudio, offline_only: bool) -> Option<HomeRead> {
    let core = studio.core.peek().clone()?;
    // Before the read: songs that arrive between the two must not look like none.
    let synced = studio.sync_status.peek().last_sync_unix.is_some();
    let data = load_home_snapshot(&core, offline_only).await;
    Some(HomeRead { data, synced })
}

/// What is known about the songs of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Songs {
    /// Asked in a moment, so nothing is drawn yet.
    Unasked,
    Reading,
    Unread(Unread),
    None,
    Some,
}

impl Songs {
    pub(super) fn of(
        read: Option<&HomeRead>,
        sync: &SyncUiStatus,
        offline_only: bool,
        navidrome: NavidromeOnboardingState,
    ) -> Self {
        let Some(HomeRead { data, synced }) = read else {
            return Self::Unasked;
        };
        match data.total_track_count {
            None => Self::Unread(Unread::Failed),
            Some(1..) => Self::Some,
            Some(0) if offline_only => Self::Unread(Unread::OfflineOnly),
            // Without Navidrome there is nothing to bring over.
            Some(0) if *synced || navidrome != NavidromeOnboardingState::Connected => Self::None,
            Some(0) if sync.problem.is_some() => Self::Unread(Unread::Failed),
            Some(0) => Self::Reading,
        }
    }

    /// `None` while nobody knows.
    fn has_songs(self) -> Option<bool> {
        match self {
            Self::None => Some(false),
            Self::Some => Some(true),
            Self::Unasked | Self::Reading | Self::Unread(_) => None,
        }
    }

    pub(super) fn is_known(self) -> bool {
        matches!(self, Self::None | Self::Some)
    }
}

/// Taken for connected until the server has said otherwise.
pub(super) fn navidrome_state(
    bootstrap: Option<&shared::client::ClientBootstrap>,
) -> NavidromeOnboardingState {
    match bootstrap {
        Some(boot) if boot.navidrome.is_some() => NavidromeOnboardingState::Connected,
        Some(boot) if boot.capabilities.navidrome_missing => NavidromeOnboardingState::Unconfigured,
        Some(_) => NavidromeOnboardingState::NotLinked,
        None => NavidromeOnboardingState::Connected,
    }
}

/// Where to look for what is arriving.
fn tab_of(arriving: Option<Arriving>) -> ActivityTab {
    match arriving {
        Some(Arriving { songs: 0, folder: true }) => ActivityTab::Imports,
        _ => ActivityTab::Transfers,
    }
}

/// Opens a page of Settings on the website, where folders and accounts are.
pub(super) fn open_website_settings(studio: DesktopStudio, t: Translator, page: GuideSettings) {
    let Some(base) = studio.server.peek().base_url.clone() else {
        return;
    };
    let tab = match page {
        GuideSettings::Account => "account",
        GuideSettings::Library => "library",
        GuideSettings::System => "system",
    };
    let address = format!("{}/settings?tab={tab}", base.trim_end_matches('/'));
    if let Err(error) = crate::auth_handoff::open_system_browser(&address) {
        tracing::warn!("Could not open the website: {error}");
        let notices = studio.notices;
        notices.show(t.home_onboarding_website_unopened(&address));
    }
}

/// The place under the header of Home. Empty when there is music and nobody is busy in the guide.
#[component]
pub(super) fn FirstSongsPlace(songs: Songs, navidrome: NavidromeOnboardingState) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let link = studio.first_songs_link;
    let hold = GuideHold::use_new(link, || false);
    let mut tried = use_signal(|| None::<(Unread, Option<SyncProblem>)>);
    let mut previewing = use_signal(|| None::<String>);
    let previewed = use_hook(|| Rc::new(RefCell::new(String::new())));
    let import_service = {
        let previewed = previewed.clone();
        use_import_service(move || hold.imported(&previewed.borrow()))
    };

    // Nothing in the guide works in Offline Only. It comes back with what was typed in it.
    let guide = hold.stands(songs.has_songs()) && !player.offline_only();
    let mut folder = use_resource(use_reactive(&guide, move |guide| {
        let core = studio.core.read().clone().filter(|_| guide);
        let _ = (studio.library_revision)();
        async move {
            match core?.playlist_import_client().has_folder().await {
                Ok(has_folder) => Some(has_folder),
                Err(error) => {
                    tracing::warn!("Could not ask for the music folder: {error}");
                    None
                }
            }
        }
    }));
    // The folder is chosen on the website, so ask again when the listener comes back from there.
    dioxus_desktop::use_wry_event_handler(move |event, _| {
        use dioxus_desktop::tao::event::{Event, WindowEvent};
        if matches!(event, Event::WindowEvent { event: WindowEvent::Focused(true), .. })
            && matches!(*folder.peek(), Some(Some(false)))
        {
            folder.restart();
        }
    });

    let imports = use_context::<DesktopImports>();
    let import_requests = imports.use_window(t);
    let mut is_importing = use_signal(|| false);
    let songs_arriving = studio.transfers_snapshot.read().active_count as usize;
    let folder_arriving = imports.view().read().is_running();
    let arriving = (songs_arriving > 0 || folder_arriving).then_some(Arriving {
        songs: songs_arriving,
        folder: folder_arriving,
    });
    let trying = studio.sync_status.read().syncing && tried().is_some();
    let problem = studio.sync_status.read().problem;

    let settling = guide && hold.settles(arriving.is_some());
    let waiting = match songs {
        _ if guide => None,
        Songs::Reading => Some((tried().filter(|_| trying), trying)),
        Songs::Unread(reason) => Some((Some((reason, problem)), trying)),
        _ => None,
    };

    rsx! {
        div { id: GUIDE_PLACE, hidden: !guide && waiting.is_none(),
            if settling {
                GuideSettling { hold, FirstSongsWaiting { on_retry: |()| {} } }
            } else if let Some((unread, trying)) = waiting {
                FirstSongsWaiting {
                    unread: unread.map(|(unread, _)| unread),
                    why: unread.and_then(|(_, problem)| problem).map(|problem| problem.text(t)),
                    trying,
                    on_retry: move |()| {
                        if matches!(unread, Some((Unread::OfflineOnly, _))) {
                            player.set_offline_only(false);
                        } else {
                            studio.sync_now(false);
                        }
                        tried.set(unread);
                    },
                }
            } else if guide && studio.server.read().base_url.is_none() {
                // Signed in to Navidrome alone, where nothing can be added.
                ListMessage {
                    icon: rsx! { IconMusic { size: 28 } },
                    title: t.library_desktop_no_tracks_mirrored(),
                    line: t.library_desktop_no_tracks_mirrored_hint(),
                }
            } else if guide {
                FirstSongs {
                    place: GuidePlace::DesktopApp,
                    link,
                    hold,
                    navidrome_state: navidrome,
                    is_admin: studio.bootstrap.read().as_ref().is_some_and(|boot| boot.is_admin),
                    folder: match folder() {
                        Some(Some(false)) => GuideFolder::Missing,
                        _ => GuideFolder::Unknown,
                    },
                    arriving,
                    on_preview: move |link: String| {
                        previewed.replace(link.clone());
                        previewing.set(Some(link));
                    },
                    on_find: move |()| studio.active_section.set(StudioNavSection::Search),
                    on_activity: move |()| studio.open_activity(tab_of(arriving)),
                    on_settings: move |page| open_website_settings(studio, t, page),
                    on_new_import: EventHandler::new(move |()| is_importing.set(true)),
                    on_assistant: EventHandler::new(move |()| open_website_settings(studio, t, GuideSettings::Account)),
                }
            }
        }
        ImportWindow { open: is_importing, requests: import_requests, on_started: move |_| {} }
        if let Some(url) = previewing() {
            PlaylistImportModal {
                service: import_service,
                initial_url: url,
                on_close: move |()| previewing.set(None),
                on_view_activity: move |()| {
                    previewing.set(None);
                    studio.open_activity(ActivityTab::Transfers);
                },
            }
        }
    }
}

/// Whether an empty list may offer the ways to get songs: the server can add some, and the library
/// is not just unread.
pub(super) fn can_start(studio: DesktopStudio, offline_only: bool) -> bool {
    !offline_only
        && studio.server.read().base_url.is_some()
        && studio.sync_status.read().last_sync_unix.is_some()
}

/// The ways to get songs, below a list that has none. A page with its own button for playlists
/// leaves that way out.
#[component]
pub(super) fn WaysToStart(
    #[props(default)] on_import_playlist: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let offline_only = use_player().offline_only();
    let requests = use_context::<DesktopImports>().use_window(t);
    let mut is_importing = use_signal(|| false);
    rsx! {
        ImportWindow { open: is_importing, requests, on_started: move |_| {} }
        if can_start(studio, offline_only) {
            LibraryEmptyActions {
                on_import_playlist,
                on_import_disk: move |()| is_importing.set(true),
                on_find: move |()| studio.active_section.set(StudioNavSection::Search),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NavidromeOnboardingState::{Connected, NotLinked, Unconfigured};

    fn read(count: Option<usize>, synced: bool) -> HomeRead {
        HomeRead {
            data: HomeSnapshot {
                total_track_count: count,
                ..Default::default()
            },
            synced,
        }
    }

    #[test]
    fn a_library_is_empty_only_when_it_was_brought_over_and_has_no_song() {
        let quiet = SyncUiStatus::default();
        let syncing = SyncUiStatus {
            syncing: true,
            ..Default::default()
        };
        let failed = SyncUiStatus {
            problem: Some(SyncProblem::Unreachable),
            ..Default::default()
        };
        let of = |count, synced, sync: &SyncUiStatus, offline| {
            Songs::of(Some(&read(count, synced)), sync, offline, Connected)
        };
        assert_eq!(Songs::of(None, &syncing, false, Connected), Songs::Unasked);
        assert_eq!(of(Some(0), false, &quiet, false), Songs::Reading);
        assert_eq!(of(Some(0), false, &syncing, false), Songs::Reading);
        assert_eq!(of(Some(0), false, &failed, false), Songs::Unread(Unread::Failed));
        assert_eq!(of(Some(0), true, &quiet, true), Songs::Unread(Unread::OfflineOnly));
        assert_eq!(of(None, true, &quiet, false), Songs::Unread(Unread::Failed));
        assert_eq!(of(Some(0), true, &quiet, false), Songs::None);
        // Later syncs, also failed ones, leave the guide where it is.
        assert_eq!(of(Some(0), true, &syncing, false), Songs::None);
        assert_eq!(of(Some(0), true, &failed, false), Songs::None);
        for sync in [&quiet, &syncing, &failed] {
            for offline in [false, true] {
                assert_eq!(of(Some(1), false, sync, offline), Songs::Some);
            }
        }
    }

    #[test]
    fn view_activity_opens_the_imports_while_only_a_folder_is_imported() {
        let arriving = |songs, folder| Some(Arriving { songs, folder });
        assert_eq!(tab_of(arriving(0, true)), ActivityTab::Imports);
        assert_eq!(tab_of(arriving(3, true)), ActivityTab::Transfers);
        assert_eq!(tab_of(arriving(3, false)), ActivityTab::Transfers);
        assert_eq!(tab_of(None), ActivityTab::Transfers);
    }

    #[test]
    fn without_navidrome_the_guide_says_so_instead_of_waiting_for_songs() {
        let failed = SyncUiStatus {
            problem: Some(SyncProblem::Unknown),
            ..Default::default()
        };
        for navidrome in [Unconfigured, NotLinked] {
            assert_eq!(
                Songs::of(Some(&read(Some(0), false)), &failed, false, navidrome),
                Songs::None
            );
        }
        assert_eq!(navidrome_state(None), Connected);
        let boot = |missing| -> shared::client::ClientBootstrap {
            serde_json::from_value(serde_json::json!({
                "user_id": "one", "username": "listener", "is_admin": false, "navidrome": null,
                "capabilities": {
                    "acquire_and_play": true, "connect_ws": true, "lyrics_fetch": false,
                    "discovery": false, "multi_listener_guard": true, "navidrome_missing": missing
                },
                "promote_threshold": 4, "auto_delete_enabled": false, "discovery_enabled": false
            }))
            .unwrap()
        };
        assert_eq!(navidrome_state(Some(&boot(true))), Unconfigured);
        assert_eq!(navidrome_state(Some(&boot(false))), NotLinked);
    }
}
