//! Home reads local library data while account bookmarks sync in the background.

use std::sync::Arc;

use client_core::models::PinTarget;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{
    use_i18n, use_player, IconCloudCheck, IconDiscover, IconDownload, IconLibrary, IconListPlus,
    IconPlay, IconRefreshCw, IconShuffle, StudioNavSection, TrackRow, TrackRowState,
};

use crate::desktop_state::{
    desktop_cover_art_url, filter_tracks_for_offline_play, load_home_snapshot,
    load_library_starred_tracks, load_tracks_for_album, load_tracks_for_playlist, use_desktop_studio,
    DesktopStudio, HomeSnapshot, StarredPlay,
};
use ui::resume::{use_late_starts, Card, ResumeCard};
use ui::{PlayerContext, PlayerTrack};
use crate::local_album::{play_local_album, LocalAlbumCard};

#[derive(Clone, Copy)]
struct ResumeRevision(Signal<u64>);

impl ResumeRevision {
    fn refresh(mut self) {
        let next = self.0.peek().wrapping_add(1);
        self.0.set(next);
    }
}

pub fn use_resume_recorder(studio: DesktopStudio, player: PlayerContext) {
    let revision = use_context_provider(|| ResumeRevision(Signal::new(0)));
    ui::resume::use_listens(player, move |p| {
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        spawn(async move {
            let listen = client_core::resume::FfiListen {
                song_id: p.song_id,
                playlist_id: p.playlist.then_some(p.collection_id),
                index: p.index,
                position_ms: p.position_ms,
                duration_ms: p.duration_ms,
                played_at_ms: p.played_at_ms,
            };
            if core.record_listen(listen).await.is_ok() {
                revision.refresh();
                let _ = core.sync_resume_points().await;
            }
        });
    });
}

fn use_resume_cards(studio: DesktopStudio, player: PlayerContext) -> Vec<Card> {
    let revision = use_context::<ResumeRevision>();
    use_resource(move || {
        let core = studio.core.read().clone();
        let offline = player.offline_only();
        let _ = (studio.library_revision)();
        async move {
            if let Some(core) = core {
                if !offline && core.sync_resume_points().await.is_ok() {
                    revision.refresh();
                }
            }
        }
    });
    let items = use_resource(move || {
        let core = studio.core.read().clone();
        let _ = ((revision.0)(), (studio.library_revision)());
        let offline = player.offline_only();
        async move {
            let Some(core) = core else { return Vec::new() };
            let tiles = core.resume_tiles().await.unwrap_or_default();
            let available = if offline {
                core.auto_browse()
                    .offline_track_set_for(tiles.iter().map(|t| t.song_id.as_str()))
                    .await
                    .unwrap_or_default()
            } else {
                Default::default()
            };
            tiles
                .into_iter()
                .filter(|t| !offline || available.contains(&t.song_id))
                .take(shared::resume::VISIBLE)
                .map(|t| Card {
                    point: shared::resume::ResumePoint {
                        collection_id: t.collection_id,
                        playlist: t.playlist,
                        song_id: t.song_id,
                        index: t.index,
                        position_ms: t.position_ms,
                        duration_ms: t.duration_ms,
                        ..Default::default()
                    },
                    title: t.title,
                    subtitle: t.subtitle,
                    slug: t.slug,
                    cover: desktop_cover_art_url(t.cover_art_id.as_deref()),
                })
                .collect()
        }
    });
    items().unwrap_or_default()
}

enum HomeStart {
    Card(Box<Card>),
    Starred(StarredPlay),
}

/// Reads the songs behind a button of Home and hands them to `play`, unless the listener chose
/// other music meanwhile.
fn use_home_starts(
    core: Signal<Option<Arc<SoulbeetCore>>>,
    player: PlayerContext,
    mut play: impl FnMut(HomeStart, Vec<PlayerTrack>) + 'static,
) -> Callback<HomeStart> {
    let late = use_late_starts(player);
    let play = use_callback(move |(what, tracks)| play(what, tracks));
    use_callback(move |what: HomeStart| {
        let wanted = late.press();
        if matches!(&what, HomeStart::Card(card) if card.toggle_current(player)) {
            return;
        }
        let Some(core) = core.peek().clone() else {
            return;
        };
        spawn(async move {
            let tracks = match &what {
                HomeStart::Starred(_) => load_library_starred_tracks(&core).await,
                HomeStart::Card(card) if card.point.playlist => {
                    load_tracks_for_playlist(&core, &card.point.collection_id).await
                }
                HomeStart::Card(card) => {
                    load_tracks_for_album(&core, &card.point.collection_id).await
                }
            };
            if wanted() {
                play.call((what, tracks));
            }
        });
    })
}

#[component]
pub fn HomeView() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();

    // All reactive reads happen INSIDE `use_resource` so Dioxus tracks `core`,
    // `library_revision`, and `offline_only` automatically!
    let snapshot = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline = player.offline_only();
        async move {
            match core {
                Some(c) => load_home_snapshot(&c, offline).await,
                None => HomeSnapshot::default(),
            }
        }
    });

    let cards = use_resume_cards(studio, player);
    let start = use_home_starts(studio.core, player, move |what, tracks| match what {
        HomeStart::Starred(action) => studio.play_starred(player, tracks, action, t),
        HomeStart::Card(card) => {
            let tracks = filter_tracks_for_offline_play(tracks, player.offline_only());
            if tracks.is_empty() {
                studio.notices.show(if card.point.playlist {
                    t.home_no_playable_playlist_toast(&card.title)
                } else {
                    t.home_no_playable_album_toast(&card.title)
                });
                return;
            }
            player.resume_collection(tracks, &card.point);
            let id = card.point.collection_id;
            if card.point.playlist {
                player.set_playback_source(card.slug, Some(id));
            } else {
                player.set_album_source(Some(id));
            }
        }
    });
    let play_starred = move |action| start.call(HomeStart::Starred(action));

    let mut data = snapshot.read().clone().unwrap_or_default();
    data.starred_tracks = studio.without_leaving(data.starred_tracks);
    data.recent_tracks = studio.without_leaving(data.recent_tracks);
    let sync_st = studio.sync_status.read().clone();
    let current_id = player.current_track().map(|t| t.id);
    let is_playing = player.is_playing();

    rsx! {
        div { class: "p-6 space-y-8 max-w-6xl mx-auto",
            // Quick Stats + Discovery Triage Callout
            div { class: "flex flex-wrap items-center justify-between gap-4",
                div {
                    h2 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                        "{t.nav_home()}"
                    }
                    p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary mt-1",
                        "{t.home_desktop_library_stats(data.total_track_count, data.cached_track_count)}"
                    }
                }
                div { class: "flex items-center gap-2",
                    if data.pending_discovery_count > 0 {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-2 h-9 px-4 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text hover:brightness-110 text-[13px] font-semibold cursor-pointer transition-[filter]",
                            onclick: move |_| studio.active_section.set(StudioNavSection::Discover),
                            IconDiscover { size: 14 }
                            span { "{t.home_desktop_pending_triage_cta(data.pending_discovery_count)}" }
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: sync_st.syncing || offline_only,
                        class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer transition-colors",
                        onclick: move |_| studio.sync_now(false),
                        IconRefreshCw { size: 14 }
                        span { if sync_st.syncing { "{t.discover_syncing()}" } else { "{t.home_desktop_sync_now()}" } }
                    }
                }
            }

            // Empty Library Prompt
            if data.total_track_count == 0 {
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-3",
                    IconLibrary { size: 32, class: "mx-auto text-beet-accent-text".to_string() }
                    h3 { class: "text-[17px] font-semibold text-beet-text-primary",
                        "{t.home_desktop_empty_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary max-w-md mx-auto",
                        "{t.home_desktop_empty_body()}"
                    }
                    button {
                        r#type: "button",
                        disabled: sync_st.syncing || offline_only,
                        class: "inline-flex items-center gap-2 h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer",
                        onclick: move |_| studio.sync_now(true),
                        IconRefreshCw { size: 15 }
                        span { "{t.home_desktop_run_full_sync()}" }
                    }
                }
            }

            if !cards.is_empty() {
                section { class: "space-y-3",
                    h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.home_jump_back_in()}"
                    }
                    div { class: "grid grid-cols-[repeat(auto-fit,minmax(min(100%,17rem),1fr))] gap-3",
                        for item in cards {
                            {
                                let id = item.point.collection_id.clone();
                                let playlist = item.point.playlist;
                                let play = item.clone();
                                rsx! {
                                    ResumeCard {
                                        key: "{playlist}-{item.point.collection_id}",
                                        card: item.clone(),
                                        on_play: move |_| start.call(HomeStart::Card(Box::new(play.clone()))),
                                        button {
                                            r#type: "button", title: item.title.clone(),
                                            class: "block w-full text-left text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:rounded-[14px] cursor-pointer",
                                            onclick: move |_| {
                                                if playlist { studio.open_playlist_detail(id.clone()); }
                                                else { studio.open_album_detail(id.clone()); }
                                            },
                                            "{item.title}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Recent Albums Bento Grid
            if !data.recent_albums.is_empty() {
                section { class: "space-y-3",
                    h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.home_desktop_recent_albums()}"
                    }
                    div { class: "grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-6 gap-3",
                        for album in data.recent_albums.iter() {
                            {
                                let album_id_open = album.id.clone();
                                let album_id_play = album.id.clone();
                                let album_id_pin = album.id.clone();
                                let album_name = album.name.clone();
                                let album_name_play = album.name.clone();
                                rsx! {
                                    LocalAlbumCard {
                                        key: "{album.id}",
                                        album: album.clone(),
                                        on_open: move |_| studio.open_album_detail(album_id_open.clone()),
                                        on_play: move |_| {
                                            play_local_album(
                                                studio,
                                                player,
                                                album_id_play.clone(),
                                                album_name_play.clone(),
                                            );
                                        },
                                        action: Some(rsx! {
                                            button {
                                                r#type: "button",
                                                title: "{t.home_desktop_pin_album_offline()}",
                                                aria_label: t.home_desktop_pin_album_aria(&album.name),
                                                class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-leaf-surface shrink-0 cursor-pointer transition-colors",
                                                onclick: move |evt| {
                                                    evt.stop_propagation();
                                                    studio.pin_target_offline(
                                                        PinTarget::Album(album_id_pin.clone()),
                                                        album_name.clone(),
                                                    );
                                                },
                                                IconDownload { size: 13 }
                                            }
                                        }),
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Starred
            if !data.starred_tracks.is_empty() {
                section { class: "space-y-3",
                    div { class: "flex flex-wrap items-center justify-between gap-2",
                        h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                            button {
                                r#type: "button",
                                class: "hover:text-beet-leaf-text transition-colors cursor-pointer text-left",
                                onclick: move |_| studio.open_starred_library(),
                                "{t.home_starred_favorites()}"
                            }
                        }
                        div { class: "flex flex-wrap items-center gap-2",
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-leaf-text text-[12px] font-medium cursor-pointer",
                                onclick: move |_| studio.pin_target_offline(PinTarget::Starred, t.home_starred_favorites().into()),
                                IconCloudCheck { size: 13 }
                                span { "{t.home_desktop_pin_starred()}" }
                            }
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 h-8 px-3.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[12px] font-semibold cursor-pointer",
                                onclick: move |_| play_starred(StarredPlay::All),
                                IconPlay { size: 12, filled: true }
                                span { "{t.home_desktop_play_all()}" }
                            }
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 text-[12px] font-medium cursor-pointer",
                                onclick: move |_| play_starred(StarredPlay::Shuffle),
                                IconShuffle { size: 12 }
                                span { "{t.player_shuffle()}" }
                            }
                        }
                    }
                    div { class: "space-y-1", role: "list",
                        for track in data.starred_tracks.iter() {
                            {
                                let song_id = track.id.clone();
                                let t_star = track.clone();
                                let t_rate = track.clone();
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_share = track.clone();
                                let t_inspect = track.clone();
                                let t_pl = track.clone();
                                let row_playing = current_id.as_deref() == Some(track.id.as_str()) && is_playing;
                                let row_state = if offline_only && !track.is_offline_cached {
                                    TrackRowState::OfflineUnavailable
                                } else if track.is_discovery {
                                    TrackRowState::PendingDiscovery {
                                        days_remaining: track.days_remaining,
                                        reason_label: track.reason_label.clone(),
                                        rating: track.rating,
                                    }
                                } else {
                                    TrackRowState::Owned {
                                        is_offline_cached: track.is_offline_cached,
                                        starred: track.starred,
                                        rating: track.rating,
                                    }
                                };
                                rsx! {
                                    div {
                                        key: "star-{track.id}",
                                        class: "flex items-center gap-1",
                                        div { class: "flex-1 min-w-0",
                                            TrackRow {
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: row_playing,
                                                state: row_state,
                                                on_play: move |_| play_starred(StarredPlay::Track(song_id.clone())),
                                                on_keep: move |_| studio.keep_track(player, t_keep.clone()),
                                                on_drop: move |_| studio.drop_track(player, t_drop.clone()),
                                                on_star: move |next| studio.star_track(player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(t_inspect.clone()),
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            title: "{t.home_desktop_add_to_playlist()}",
                                            aria_label: t.home_desktop_add_to_playlist_aria(&track.title),
                                            class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                                            onclick: move |_| studio.open_add_to_playlist(t_pl.clone()),
                                            IconListPlus { size: 14 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Recently Played / Updated Tracks
            if !data.recent_tracks.is_empty() {
                section { class: "space-y-3",
                    h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.home_desktop_recently_played_added()}"
                    }
                    div { class: "space-y-1", role: "list",
                        for (idx, track) in data.recent_tracks.iter().take(12).enumerate() {
                            {
                                let all = data.recent_tracks.clone();
                                let t_star = track.clone();
                                let t_rate = track.clone();
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_share = track.clone();
                                let t_inspect = track.clone();
                                let t_pl = track.clone();
                                let can_add_playlist = !track.is_discovery;
                                let row_playing = current_id.as_deref() == Some(track.id.as_str()) && is_playing;
                                let row_state = if offline_only && !track.is_offline_cached {
                                    TrackRowState::OfflineUnavailable
                                } else if track.is_discovery {
                                    TrackRowState::PendingDiscovery {
                                        days_remaining: track.days_remaining,
                                        reason_label: track.reason_label.clone(),
                                        rating: track.rating,
                                    }
                                } else {
                                    TrackRowState::Owned {
                                        is_offline_cached: track.is_offline_cached,
                                        starred: track.starred,
                                        rating: track.rating,
                                    }
                                };
                                rsx! {
                                    div {
                                        key: "rec-{track.id}",
                                        class: "flex items-center gap-1",
                                        div { class: "flex-1 min-w-0",
                                            TrackRow {
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: row_playing,
                                                state: row_state,
                                                on_play: move |_| studio.play_collection(player, all.clone(), idx, t.home_desktop_recently_played_added()),
                                                on_keep: move |_| studio.keep_track(player, t_keep.clone()),
                                                on_drop: move |_| studio.drop_track(player, t_drop.clone()),
                                                on_star: move |next| studio.star_track(player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(t_inspect.clone()),
                                            }
                                        }
                                        if can_add_playlist {
                                            button {
                                                r#type: "button",
                                                title: "{t.home_desktop_add_to_playlist()}",
                                                aria_label: "{t.home_desktop_add_to_playlist_aria(&track.title)}",
                                                class: "w-7 h-7 rounded-md inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high shrink-0 cursor-pointer transition-colors",
                                                onclick: move |_| studio.open_add_to_playlist(t_pl.clone()),
                                                IconListPlus { size: 14 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::tests::test_client_config;
    use std::{cell::RefCell, time::Duration};
    use ui::{PlayerCommand, PlayerState};

    thread_local! {
        static HOME: RefCell<Option<(PlayerContext, Callback<HomeStart>)>> = const { RefCell::new(None) };
        static STARTED: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    fn page(core: Arc<SoulbeetCore>) -> Element {
        let mut state = use_signal(|| {
            let mut state = PlayerState::default();
            let songs = ["a", "b"].map(|id| PlayerTrack { id: id.into(), ..Default::default() });
            state.hydrate_restored_session(songs.into(), 0, ui::PlaybackStatus::Playing);
            state
        });
        let (position, duration) = (use_signal(|| 0.0), use_signal(|| 0.0));
        let offline = ui::use_offline_only_memo(state);
        let dispatch = use_callback(move |command: PlayerCommand| {
            state.write().apply_local_command(&command, &mut 0.0, &mut 0.0);
        });
        let player = PlayerContext::new(state, position, duration, offline, dispatch);
        let core = use_signal(|| Some(core));
        let start = use_home_starts(core, player, |what, _| {
            STARTED.with_borrow_mut(|started| {
                started.push(match what {
                    HomeStart::Card(_) => "card",
                    HomeStart::Starred(_) => "starred",
                });
            });
        });
        HOME.set(Some((player, start)));
        rsx! {}
    }

    #[tokio::test]
    async fn songs_that_come_late_never_replace_what_was_chosen_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(test_client_config(dir.path())).await.unwrap();
        let mut dom = VirtualDom::new_with_props(page, Arc::new(core));
        dom.rebuild_in_place();
        let (player, start) = HOME.take().unwrap();
        let card = |playlist| {
            HomeStart::Card(Box::new(Card {
                point: shared::resume::ResumePoint { playlist, ..Default::default() },
                title: "Evening".into(),
                subtitle: String::new(),
                cover: None,
                slug: None,
            }))
        };
        for (what, name) in [
            (card as fn(bool) -> HomeStart, "card"),
            (|_| HomeStart::Starred(StarredPlay::All), "starred"),
        ] {
            for playlist in [false, true] {
                for paused in [false, true] {
                    dom.in_scope(ScopeId::APP, || {
                        start.call(what(playlist));
                        if paused {
                            player.toggle_play_pause();
                        }
                    });
                    let patience = Duration::from_millis(if paused { 300 } else { 10_000 });
                    let _ = tokio::time::timeout(patience, async {
                        while STARTED.with_borrow(Vec::is_empty) {
                            dom.wait_for_work().await;
                            dom.render_immediate(&mut dioxus::core::NoOpMutations);
                        }
                    })
                    .await;
                    assert_eq!(STARTED.take(), if paused { vec![] } else { vec![name] });
                }
            }
        }
    }
}
