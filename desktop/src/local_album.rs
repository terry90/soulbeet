//! Library album card and album detail shared by the Home, Library and Search views.

use std::rc::Rc;

use client_core::models::{LocalAlbum, PinTarget};
use dioxus::prelude::*;
use soulbeet_i18n::Translator;
use ui::{
    songs_for_playlist, try_use_player, use_album_facts, use_i18n, use_player, AlbumFactLine, AlbumFactLineLoading, AlbumRowsLoading,
    ArtFallbackKind, CollectionActions, CoverImage, DecisionSong, HoverPlay, IconDisc3, IconListMusic,
    IconListPlus, IconShare2, IconTrash2, MenuTone, PlayerContext, PlayerTrack,
    ShareModalTarget, SongDecision, StudioMenuDivider, StudioMenuItem, TrackRow, TrackRowState,
    WaitingSongs, LOADING_LINE, ON_COVER,
};

use crate::album_editions::AlbumEditions;
use crate::desktop_state::{
    desktop_cover_art_url, load_album_detail, load_tracks_for_album, use_desktop_studio,
    DesktopStudio, OfflineCopy,
};
use crate::offline_button::{OfflineButton, OfflineCircle, OfflineRemovalItem};

pub fn play_local_album(
    mut studio: DesktopStudio,
    player: PlayerContext,
    album_id: String,
    album_name: String,
) {
    if let Some(core) = studio.core.peek().clone() {
        spawn(async move {
            let tracks = load_tracks_for_album(&core, &album_id).await;
            studio.start_album(player, &album_id, |studio| {
                studio.play_collection(player, tracks, 0, &album_name);
            });
        });
    }
}

/// Album grid card: the title opens the album, the cover button plays it, and `action`
/// renders beside the title.
#[component]
pub fn LocalAlbumCard(
    album: LocalAlbum,
    on_open: EventHandler<()>,
    on_play: EventHandler<()>,
    /// The listener comes back from it, so it gets the focus.
    #[props(default)]
    returned: bool,
    #[props(default)] action: Option<Element>,
) -> Element {
    let art = desktop_cover_art_url(album.cover_art_id.as_deref());
    let year_text = album.year.filter(|y| *y > 0).map(|y| y.to_string());
    let now = try_use_player().map(|player| player.album_in_player(&album.id)).unwrap_or_default();

    rsx! {
        article {
            class: "group relative isolate min-w-0 rounded-[12px] bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default p-2.5 flex flex-col gap-2 transition-colors",
            div { class: "relative aspect-square w-full rounded-[8px] overflow-hidden bg-beet-surface-high flex items-center justify-center",
                CoverImage {
                    src: art,
                    alt: album.name.clone(),
                    kind: ArtFallbackKind::Album,
                    icon_size: 26,
                }
                HoverPlay { name: album.name.clone(), now, alone: true, class: ON_COVER, on_play }
            }
            div { class: "min-w-0 flex items-start justify-between gap-1",
                div { class: "min-w-0",
                    button {
                        r#type: "button",
                        onmounted: move |evt: MountedEvent| ui::focus_if(returned, evt),
                        class: "block w-full text-left text-[13px] font-semibold text-beet-text-primary truncate rounded-[4px] cursor-pointer after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                        onclick: move |_| on_open.call(()),
                        "{album.name}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary truncate",
                        if let Some(yr) = year_text {
                            "{album.artist_name} · {yr}"
                        } else {
                            "{album.artist_name}"
                        }
                    }
                }
                if let Some(action) = action {
                    // Lifted above the same ::after hit layer as the play button.
                    div { class: "relative z-10 shrink-0", {action} }
                }
            }
        }
    }
}

/// Which entries of an album's menu can act now.
#[derive(Debug, PartialEq)]
struct AlbumMenuState {
    queue: bool,
    playlist: bool,
    share: bool,
    editions: bool,
    delete: bool,
}

impl AlbumMenuState {
    fn new(tracks: &[PlayerTrack], has_server: bool, offline_only: bool) -> Self {
        let online = has_server && !offline_only;
        Self {
            queue: tracks.iter().any(|t| t.is_offline_cached || !offline_only),
            playlist: tracks.iter().any(|t| !t.is_discovery && !t.id.trim().is_empty()),
            share: online && tracks.iter().any(|t| !t.is_discovery),
            editions: online,
            delete: online && !tracks.is_empty(),
        }
    }
}

/// Why nothing that needs the server can be done now.
pub fn no_server_reason(t: Translator, has_server: bool, offline_only: bool) -> Option<&'static str> {
    if !has_server {
        Some(t.discover_connect_server_first())
    } else {
        offline_only.then(|| t.discover_offline_only_active())
    }
}

/// The card above the songs of an album, a playlist or a mix.
pub const HEADER_CARD: &str = "rounded-[16px] bg-beet-surface border border-beet-border-subtle p-[24px]";
pub const HEADER_ROW: &str = "flex flex-col sm:flex-row items-start sm:items-center gap-5";
pub const HEADER_COVER: &str = "w-32 h-32 rounded-[10px] overflow-hidden bg-beet-surface-high border border-beet-border-subtle shrink-0 flex items-center justify-center";

/// The album header before its songs are read. Its buttons stand where they stay.
#[component]
fn AlbumLoading() -> Element {
    let t = use_i18n();
    rsx! {
        div { role: "status", aria_label: t.search_desktop_loading_album(), class: "space-y-[24px]",
            div { class: "{HEADER_CARD} {HEADER_ROW}",
                div { class: HEADER_COVER }
                div { class: "flex-1 min-w-0 space-y-2.5",
                    div { class: "space-y-1", aria_hidden: "true",
                        p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider {LOADING_LINE}",
                            "{t.library_album_upper()}"
                        }
                        p { class: "text-[22px] font-bold leading-tight {LOADING_LINE}", "{t.search_desktop_loading_album()}" }
                        AlbumFactLineLoading {}
                    }
                    div { class: "pt-[6px]",
                        CollectionActions {
                            disabled: true,
                            on_play: |()| {},
                            on_shuffle: |()| {},
                            extra: rsx! {
                                OfflineCircle { copy: OfflineCopy::None, disabled: true, on_click: |()| {} }
                            },
                            menu_label: t.library_album_actions().to_string(),
                            menu_disabled: true,
                        }
                    }
                }
            }
            AlbumRowsLoading {}
        }
    }
}

/// Album header and tracklist. Callers render their own back navigation and decide where the
/// artist link goes and what follows when the album is gone.
#[component]
pub fn LocalAlbumDetail(
    album_id: String,
    on_open_artist: EventHandler<(String, String)>,
    on_gone: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    let album_facts = use_album_facts();

    let album_detail_res = use_resource(use_reactive(&album_id, move |album_id| {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        async move {
            match core {
                Some(c) => load_album_detail(&c, &album_id).await,
                None => None,
            }
        }
    }));

    // The album whose editions are looked at.
    let mut editions_of = use_signal(|| None::<String>);
    let mut shown = use_signal(|| None::<String>);
    use_effect(move || {
        if let Some(detail) = &*album_detail_res.read() {
            let id = detail.as_ref().map(|(album, ..)| album.id.clone());
            if id.is_none() && shown.peek().is_some() {
                on_gone.call(());
            }
            shown.set(id);
        }
    });

    let Some(detail) = album_detail_res.read().clone() else {
        return rsx! { AlbumLoading {} };
    };
    if let Some((album, is_pinned, album_tracks, numbers)) = detail {
        let album_tracks = Rc::new(studio.without_leaving(album_tracks));
        let art = desktop_cover_art_url(album.cover_art_id.as_deref());
        let owned_track_count = album_tracks.iter().filter(|t| !t.is_discovery).count();
        let can = AlbumMenuState::new(&album_tracks, has_server, offline_only);
        let no_server = no_server_reason(t, has_server, offline_only);
        let pins: Vec<_> = is_pinned.then(|| PinTarget::Album(album.id.clone())).into_iter().collect();
        let no_songs = album_tracks.is_empty().then(|| t.library_desktop_no_alb_tracks());
        let hint = |can: bool, reason: Option<&'static str>| reason.filter(|_| !can).map(str::to_string);
        let saved = album_tracks.iter().filter(|t| t.is_offline_cached).count();
        let (song_ids, playlist_hint) = songs_for_playlist(t, &album_tracks);
        let aname_play = album.name.clone();
        let aname_shuffle = album.name.clone();
        let (id_play, id_shuffle) = (album.id.clone(), album.id.clone());
        let play_tracks = album_tracks.clone();
        let shuffle_tracks = album_tracks.clone();
        let queue_tracks = album_tracks.clone();
        let to_playlist = album.clone();
        let to_share = album.clone();
        let to_editions = album.id.clone();
        let to_delete = album.clone();
        // The songs come with the word whether they wait.
        let facts = album_facts.of(
            &album.id,
            &album.artist_name,
            &album_tracks,
            WaitingSongs::Known,
        );
        let year_label = album.year.filter(|y| *y > 0).map(|y| y.to_string());
        let artist_id_opt = album.artist_id.clone().filter(|s| !s.trim().is_empty());
        let artist_name_open = album.artist_name.clone();

        rsx! {
            div { class: "space-y-[24px]",
                // Album Header Card
                div { class: "{HEADER_CARD} {HEADER_ROW}",
                    div { class: HEADER_COVER,
                        CoverImage {
                            src: art,
                            alt: album.name.clone(),
                            kind: ArtFallbackKind::Album,
                            icon_size: 36,
                        }
                    }
                    div { class: "flex-1 min-w-0 space-y-2.5",
                        div { class: "space-y-1",
                            p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                "{t.library_album_upper()}"
                            }
                            h3 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary leading-tight break-words",
                                "{album.name}"
                            }
                            AlbumFactLine {
                                year: year_label,
                                songs: album_tracks.len(),
                                facts: facts.clone(),
                                on_open_artist: artist_id_opt.map(|id| {
                                    EventHandler::new(move |()| {
                                        on_open_artist.call((id.clone(), artist_name_open.clone()));
                                    })
                                }),
                            }
                        }

                        div { class: "pt-[6px]",
                            CollectionActions {
                                disabled: !can.queue,
                                on_play: move |()| studio.start_album(player, &id_play, |studio| {
                                    studio.play_collection(player, play_tracks.as_ref().clone(), 0, &aname_play);
                                }),
                                on_shuffle: move |()| studio.start_album(player, &id_shuffle, |studio| {
                                    studio.shuffle_collection(player, shuffle_tracks.as_ref().clone(), &aname_shuffle);
                                }),
                                extra: rsx! {
                                    OfflineButton {
                                        target: PinTarget::Album(album.id.clone()),
                                        name: album.name.clone(),
                                        pins: pins.clone(),
                                        saved,
                                        total: album_tracks.len(),
                                    }
                                },
                                menu_label: t.library_album_actions().to_string(),
                                title: album.name.clone(),
                                subtitle: album.artist_name.clone(),
                                StudioMenuItem {
                                    icon: rsx! { IconListMusic { size: 16 } },
                                    label: t.player_add_to_queue(),
                                    hint: hint(can.queue, no_songs.or(no_server)),
                                    disabled: !can.queue,
                                    on_pick: move |()| studio.queue_collection(player, queue_tracks.as_ref().clone()),
                                }
                                StudioMenuItem {
                                    icon: rsx! { IconListPlus { size: 16 } },
                                    label: t.track_row_add_to_playlist(),
                                    hint: no_songs.or(playlist_hint).map(str::to_string),
                                    disabled: !can.playlist,
                                    on_pick: move |()| {
                                        studio.add_songs_to_playlist(
                                            to_playlist.name.clone(),
                                            to_playlist.artist_name.clone(),
                                            song_ids.clone(),
                                        );
                                    },
                                }
                                StudioMenuItem {
                                    icon: rsx! { IconShare2 { size: 16 } },
                                    label: t.share_title_album(),
                                    hint: hint(can.share, no_server.or(no_songs).or(Some(t.library_desktop_keep_before_share()))),
                                    disabled: !can.share,
                                    on_pick: move |()| {
                                        studio.open_share_modal(ShareModalTarget::Album {
                                            album_id: to_share.id.clone(),
                                            title: to_share.name.clone(),
                                            artist: to_share.artist_name.clone(),
                                            track_count: owned_track_count,
                                        });
                                    },
                                }
                                StudioMenuItem {
                                    icon: rsx! { IconDisc3 { size: 16 } },
                                    label: t.search_editions_btn(),
                                    hint: hint(can.editions, no_server),
                                    tone: MenuTone::Accent,
                                    disabled: !can.editions,
                                    on_pick: move |()| editions_of.set(Some(to_editions.clone())),
                                }
                                OfflineRemovalItem {
                                    name: album.name.clone(),
                                    pins: pins.clone(),
                                    saved,
                                    total: album_tracks.len(),
                                }
                                StudioMenuDivider {}
                                StudioMenuItem {
                                    icon: rsx! { IconTrash2 { size: 16 } },
                                    label: t.guard_delete_album_btn(),
                                    hint: hint(can.delete, no_server.or(no_songs)),
                                    tone: MenuTone::Danger,
                                    disabled: !can.delete,
                                    on_pick: move |()| studio.ask_album_deletion(&to_delete),
                                }
                            }
                        }
                    }
                }

                // Another album starts without the editions of this one.
                for album in [album.clone()] {
                    AlbumEditions {
                        key: "{album.id}",
                        artist: album.artist_name.clone(),
                        title: album.name.clone(),
                        open: editions_of.read().as_ref() == Some(&album.id),
                        on_close: move |()| editions_of.set(None),
                        on_open_artist: {
                            let artist = album.artist_id.clone().map(|id| (id, album.artist_name.clone()));
                            move |()| {
                                if let Some(artist) = artist.clone() {
                                    on_open_artist.call(artist);
                                }
                            }
                        },
                    }
                }

                // Album Tracklist
                if album_tracks.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                        "{t.library_desktop_no_alb_tracks()}"
                    }
                } else {
                    div { class: "space-y-[4px]", role: "list", aria_label: t.library_album_tracks_aria(),
                        for (idx, track) in album_tracks.iter().enumerate() {
                            {
                                let queue = album_tracks.clone();
                                let queue_name = album.name.clone();
                                let queue_id = album.id.clone();
                                let t_star = track.clone();
                                let t_rate = track.clone();
                                let t_decide = track.clone();
                                let t_drop = track.clone();
                                let t_share = track.clone();
                                let t_inspect = track.clone();
                                let t_pl = track.clone();
                                let t_next = track.clone();
                                let t_queue = track.clone();
                                let can_play = !offline_only || track.is_offline_cached;
                                let row_state = TrackRowState::of(track, offline_only);
                                rsx! {
                                    TrackRow {
                                        key: "albt-{idx}-{track.id}",
                                        title: track.title.clone(),
                                        artist: track.artist.clone(),
                                        in_album: facts.clone(),
                                        duration_secs: track.duration_secs,
                                        codec_badge: track.codec_badge.clone(),
                                        track_number: numbers.get(&track.id).copied().unwrap_or(idx as u32 + 1),
                                        now: player.song_in_player(&track.id),
                                        state: row_state,
                                        on_play: move |_| studio.start_album(player, &queue_id, |studio| {
                                            studio.play_collection(player, queue.as_ref().clone(), idx, &queue_name);
                                        }),
                                        on_play_next: can_play.then(|| EventHandler::new(move |()| player.enqueue_next(t_next.clone()))),
                                        on_add_to_queue: can_play.then(|| EventHandler::new(move |()| player.enqueue_last(t_queue.clone()))),
                                        on_add_to_playlist: move |_| studio.open_add_to_playlist(t_pl.clone()),
                                        on_artist_click: move |name: String| studio.open_artist_by_name(name),
                                        song: DecisionSong::from(track),
                                        on_decide: move |decision| studio.decide(player, t_decide.clone(), decision),
                                        on_drop: (!offline_only).then(|| {
                                            EventHandler::new(move |()| studio.decide(player, t_drop.clone(), SongDecision::Remove))
                                        }),
                                        on_star: move |next| studio.decide(player, t_star.clone(), SongDecision::Favorite(next)),
                                        on_rate: move |r| studio.rate_track(player, t_rate.clone(), r),
                                        on_share: move |_| studio.open_share_track(&t_share),
                                        on_inspect: move |_| studio.inspect_track(t_inspect.clone()),
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        rsx! {
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                "{t.library_album_not_found()}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn sample_local_album(year: Option<i64>, cover_art_id: Option<&str>) -> LocalAlbum {
        LocalAlbum {
            id: "alb-1".into(),
            name: "Geogaddi".into(),
            artist_id: Some("ar-1".into()),
            artist_name: "Boards of Canada".into(),
            year,
            genre: Some("Electronic".into()),
            song_count: 23,
            duration_secs: 3965,
            cover_art_id: cover_art_id.map(str::to_string),
            starred: false,
            created_at: None,
            updated_at: 0,
        }
    }

    fn fire_click(dom: &mut VirtualDom, target: dioxus::core::ElementId) {
        use std::any::Any;
        use std::rc::Rc;

        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        let data = dioxus::html::PlatformEventData::new(
            Box::<dioxus::html::SerializedMouseData>::default(),
        );
        let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
        dom.runtime().handle_event("click", event, target);
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
    }

    #[test]
    fn the_album_menu_offers_only_what_can_be_done_now() {
        let song = |id: &str, is_discovery, is_offline_cached| PlayerTrack {
            id: id.into(),
            is_discovery,
            is_offline_cached,
            ..Default::default()
        };
        let state = |queue, playlist, share, editions, delete| AlbumMenuState {
            queue,
            playlist,
            share,
            editions,
            delete,
        };
        let album = [song("a", false, true), song("b", true, false)];
        let all = state(true, true, true, true, true);
        assert_eq!(AlbumMenuState::new(&album, true, false), all);
        let offline = state(true, true, false, false, false);
        assert_eq!(AlbumMenuState::new(&album, true, true), offline);
        assert_eq!(AlbumMenuState::new(&album, false, false), offline);
        let nothing_saved = state(false, false, false, false, false);
        assert_eq!(AlbumMenuState::new(&album[1..], true, true), nothing_saved);
        let found_for_you = state(true, false, false, true, true);
        assert_eq!(AlbumMenuState::new(&album[1..], true, false), found_for_you);
        let empty = state(false, false, false, true, false);
        assert_eq!(AlbumMenuState::new(&[], true, false), empty);
        let no_id = state(true, false, true, true, true);
        assert_eq!(AlbumMenuState::new(&[song(" ", false, false)], true, false), no_id);
    }

    #[test]
    fn the_album_header_stands_with_its_buttons_before_the_songs_are_read() {
        let mut dom = VirtualDom::new(AlbumLoading);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Play"), "{html}");
        assert!(html.contains("Shuffle"), "{html}");
        assert_eq!(html.matches(" disabled=true").count(), html.matches("<button").count(), "{html}");
        for circle in ["Keep offline", "Album actions"] {
            assert!(html.contains(&format!(r#"aria-label="{circle}""#)), "{html}");
        }
    }

    #[test]
    fn local_album_card_uses_accessible_sibling_buttons_and_routes_clicks_separately() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let open_count = Arc::new(AtomicUsize::new(0));
        let play_count = Arc::new(AtomicUsize::new(0));
        let outer_count = Arc::new(AtomicUsize::new(0));

        #[derive(Props, Clone)]
        struct HarnessProps {
            album: LocalAlbum,
            open_count: Arc<AtomicUsize>,
            play_count: Arc<AtomicUsize>,
            outer_count: Arc<AtomicUsize>,
        }
        impl PartialEq for HarnessProps {
            fn eq(&self, other: &Self) -> bool {
                self.album == other.album
            }
        }

        let mut dom = VirtualDom::new_with_props(
            |props: HarnessProps| {
                let open = props.open_count.clone();
                let play = props.play_count.clone();
                let outer = props.outer_count.clone();
                rsx! {
                    div {
                        onclick: move |_| {
                            outer.fetch_add(1, Ordering::SeqCst);
                        },
                        LocalAlbumCard {
                            album: props.album,
                            on_open: move |_| {
                                open.fetch_add(1, Ordering::SeqCst);
                            },
                            on_play: move |_| {
                                play.fetch_add(1, Ordering::SeqCst);
                            },
                        }
                    }
                }
            },
            HarnessProps {
                album: sample_local_album(Some(2002), Some("cov-42")),
                open_count: open_count.clone(),
                play_count: play_count.clone(),
                outer_count: outer_count.clone(),
            },
        );

        let click_targets: Vec<dioxus::core::ElementId> = dom
            .rebuild_to_vec()
            .edits
            .into_iter()
            .filter_map(|edit| match edit {
                dioxus::core::Mutation::NewEventListener { name, id } if name == "click" => {
                    Some(id)
                }
                _ => None,
            })
            .collect();

        // Outer wrapper + open-album button + play button, which is a component of its own.
        assert_eq!(click_targets.len(), 3, "expected 3 click listeners");
        let open_btn_id = click_targets[1];
        let play_btn_id = click_targets[2];

        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("<article"), "{html}");
        assert!(html.contains("isolate"), "{html}");
        assert!(html.contains("rounded-[12px]"), "{html}");
        assert!(html.contains("aria-label=\"Play Geogaddi\""), "{html}");
        assert!(html.contains("title=\"Play Geogaddi\""), "{html}");
        assert!(html.contains("focus-visible:opacity-100"), "{html}");
        assert!(html.contains("[@media(hover:none)]:opacity-100"), "{html}");
        assert!(html.contains("after:absolute after:inset-0"), "{html}");
        assert!(html.contains("after:rounded-[12px]"), "{html}");
        assert!(html.contains("z-10"), "{html}");
        assert!(html.contains("/cover-art/cov-42"), "{html}");
        assert!(html.contains("Geogaddi"), "{html}");
        assert!(html.contains("Boards of Canada · 2002"), "{html}");

        // Verify exactly two non-nested <button> elements (first closes before second opens).
        let first_open = html.find("<button").expect("first button open");
        let first_close = html[first_open..]
            .find("</button>")
            .map(|i| first_open + i)
            .expect("first button close");
        let second_open = html[first_close..]
            .find("<button")
            .map(|i| first_close + i)
            .expect("second button open");
        assert!(
            !html[first_open + 7..first_close].contains("<button"),
            "buttons must not be nested: {html}"
        );
        assert!(
            !html[second_open + 7..].contains("<button"),
            "expected exactly two buttons: {html}"
        );

        // Clicking open-album button triggers open only.
        fire_click(&mut dom, open_btn_id);
        assert_eq!(open_count.load(Ordering::SeqCst), 1);
        assert_eq!(play_count.load(Ordering::SeqCst), 0);

        // Clicking play button triggers play only and stops propagation to outer div.
        let outer_before_play = outer_count.load(Ordering::SeqCst);
        fire_click(&mut dom, play_btn_id);
        assert_eq!(open_count.load(Ordering::SeqCst), 1);
        assert_eq!(play_count.load(Ordering::SeqCst), 1);
        assert_eq!(outer_count.load(Ordering::SeqCst), outer_before_play);
    }

    #[test]
    fn local_album_card_omits_non_positive_year_and_falls_back_without_cover() {
        let mut dom = VirtualDom::new_with_props(
            |album: LocalAlbum| {
                rsx! {
                    LocalAlbumCard {
                        album,
                        on_open: |_| {},
                        on_play: |_| {},
                    }
                }
            },
            sample_local_album(Some(0), None),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        assert!(html.contains("Boards of Canada"), "{html}");
        assert!(!html.contains("Boards of Canada ·"), "{html}");
        assert!(!html.contains("<img"), "{html}");
    }

    #[test]
    fn the_card_of_the_album_that_plays_pauses_it() {
        let mut dom = VirtualDom::new(|| {
            let album = sample_local_album(Some(2002), None);
            let state = use_signal(|| {
                let mut state = ui::PlayerState::default();
                state.current_track = Some(PlayerTrack { id: "song".into(), ..Default::default() });
                state.status = ui::PlaybackStatus::Playing;
                state.source_album_id = Some(album.id.clone());
                state
            });
            let (position, duration) = (use_signal(|| 0.0), use_signal(|| 180.0));
            let offline = use_memo(|| false);
            let commands = use_callback(|_| {});
            use_context_provider(|| {
                PlayerContext::new(state, position, duration, offline, commands)
            });
            rsx! {
                LocalAlbumCard { album, on_open: |_| {}, on_play: |_| {} }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("aria-label=\"Pause Geogaddi\""), "{html}");
        assert!(!html.contains("Play Geogaddi"), "{html}");
    }

    #[test]
    fn local_album_card_lifts_action_above_the_open_target() {
        let mut dom = VirtualDom::new_with_props(
            |album: LocalAlbum| {
                rsx! {
                    LocalAlbumCard {
                        album,
                        on_open: |_| {},
                        on_play: |_| {},
                        action: Some(rsx! {
                            button { r#type: "button", "Pin" }
                        }),
                    }
                }
            },
            sample_local_album(Some(2002), None),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        let wrapper = html
            .find("relative z-10 shrink-0")
            .unwrap_or_else(|| panic!("missing action wrapper: {html}"));
        assert!(html[wrapper..].contains(">Pin</button>"), "{html}");
    }
}
