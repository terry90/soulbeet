//! Library album card and album detail shared by the Home, Library and Search views.

use std::rc::Rc;

use client_core::models::{LocalAlbum, PinTarget};
use dioxus::prelude::*;
use ui::{
    format_duration, use_i18n, use_player, ArtFallbackKind, CoverImage, IconCloudCheck,
    IconDownload, IconListPlus, IconPlay, IconShare2, IconShuffle, PlayerContext, ShareModalTarget,
    TrackRow, TrackRowState,
};

use crate::desktop_state::{
    desktop_cover_art_url, load_album_detail, load_tracks_for_album, use_desktop_studio,
    DesktopStudio,
};

pub fn play_local_album(
    mut studio: DesktopStudio,
    player: PlayerContext,
    album_id: String,
    album_name: String,
) {
    if let Some(core) = studio.core.peek().clone() {
        spawn(async move {
            let tracks = load_tracks_for_album(&core, &album_id).await;
            studio.play_collection(player, tracks, 0, &album_name);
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
    #[props(default)] action: Option<Element>,
) -> Element {
    let t = use_i18n();
    let art = desktop_cover_art_url(album.cover_art_id.as_deref());
    let year_text = album.year.filter(|y| *y > 0).map(|y| y.to_string());
    let play_aria = t.player_play_track_aria(&album.name);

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
                button {
                    r#type: "button",
                    title: play_aria.clone(),
                    aria_label: play_aria,
                    // z-10 lifts the play action above the title button's card-wide ::after hit layer.
                    class: "absolute bottom-2 right-2 z-10 w-8 h-8 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center opacity-0 group-hover:opacity-100 [@media(hover:none)]:opacity-100 [@media(hover:none)]:w-11 [@media(hover:none)]:h-11 focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-beet-leaf transition-opacity shadow-lg cursor-pointer hover:brightness-105",
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        on_play.call(());
                    },
                    IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                }
            }
            div { class: "min-w-0 flex items-start justify-between gap-1",
                div { class: "min-w-0",
                    button {
                        r#type: "button",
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

/// Album header (play, shuffle, pin, share) and tracklist. Callers render their own back
/// navigation and decide where the artist link goes.
#[component]
pub fn LocalAlbumDetail(
    album_id: String,
    on_open_artist: EventHandler<(String, String)>,
) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    let current_id = player.current_track().map(|t| t.id);
    let is_playing = player.is_playing();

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

    let Some(detail) = album_detail_res.read().clone() else {
        return rsx! {
            div { role: "status", class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                "{t.search_desktop_loading_album()}"
            }
        };
    };
    if let Some((album, is_pinned, album_tracks)) = detail {
        let album_tracks = Rc::new(studio.without_leaving(album_tracks));
        let art = desktop_cover_art_url(album.cover_art_id.as_deref());
        let aid_pin = album.id.clone();
        let aname_pin = album.name.clone();
        let aid_share = album.id.clone();
        let aname_share = album.name.clone();
        let aartist_share = album.artist_name.clone();
        let owned_track_count = album_tracks.iter().filter(|t| !t.is_discovery).count();
        let has_owned_tracks = owned_track_count > 0;
        let share_disabled = !has_owned_tracks || offline_only || !has_server;
        let aname_play = album.name.clone();
        let aname_shuffle = album.name.clone();
        let play_tracks = album_tracks.clone();
        let shuffle_tracks = album_tracks.clone();
        let total_secs: u32 = album_tracks.iter().filter_map(|t| t.duration_secs).sum();
        let year_label = album.year.filter(|y| *y > 0).map(|y| y.to_string());
        let artist_id_opt = album.artist_id.clone().filter(|s| !s.trim().is_empty());
        let artist_name_open = album.artist_name.clone();

        rsx! {
            div { class: "space-y-5",
                // Album Header Card
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 flex flex-col sm:flex-row items-start sm:items-center gap-5",
                    div { class: "w-32 h-32 rounded-[10px] overflow-hidden bg-beet-surface-high border border-beet-border-subtle shrink-0 flex items-center justify-center",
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
                            h3 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary leading-tight truncate",
                                "{album.name}"
                            }
                            div { class: "flex items-center gap-2 flex-wrap text-[13px] text-beet-text-secondary",
                                if let Some(arid) = artist_id_opt {
                                    button {
                                        r#type: "button",
                                        class: "font-medium text-beet-text-primary hover:text-beet-leaf-text hover:underline cursor-pointer",
                                        onclick: move |_| on_open_artist.call((arid.clone(), artist_name_open.clone())),
                                        "{album.artist_name}"
                                    }
                                } else {
                                    span { class: "font-medium text-beet-text-primary", "{album.artist_name}" }
                                }
                                if let Some(yr) = year_label {
                                    span { "· {yr}" }
                                }
                                span { "· {t.player_track_count(album_tracks.len() as u64)}" }
                                if total_secs > 0 {
                                    span { "· {format_duration(total_secs)}" }
                                }
                            }
                        }

                        div { class: "flex flex-wrap items-center gap-2",
                            button {
                                r#type: "button",
                                disabled: album_tracks.is_empty(),
                                class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer",
                                onclick: move |_| studio.play_collection(player, play_tracks.as_ref().clone(), 0, &aname_play),
                                IconPlay { size: 13, filled: true }
                                span { "{t.library_play_album()}" }
                            }
                            button {
                                r#type: "button",
                                disabled: album_tracks.is_empty(),
                                class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer",
                                onclick: move |_| studio.shuffle_collection(player, shuffle_tracks.as_ref().clone(), &aname_shuffle),
                                IconShuffle { size: 13 }
                                span { "{t.player_shuffle()}" }
                            }
                            button {
                                r#type: "button",
                                class: if is_pinned {
                                    "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text text-[12px] font-semibold cursor-pointer"
                                } else {
                                    "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-leaf-text text-[12px] font-medium cursor-pointer"
                                },
                                onclick: move |_| {
                                    if is_pinned {
                                        studio.unpin_target_offline(PinTarget::Album(aid_pin.clone()), aname_pin.clone());
                                    } else {
                                        studio.pin_target_offline(PinTarget::Album(aid_pin.clone()), aname_pin.clone());
                                    }
                                },
                                if is_pinned {
                                    IconCloudCheck { size: 13 }
                                    span { "{t.library_desktop_pinned_offline()}" }
                                } else {
                                    IconDownload { size: 13 }
                                    span { "{t.library_desktop_pin_offline()}" }
                                }
                            }
                            button {
                                r#type: "button",
                                disabled: share_disabled,
                                title: if !has_server {
                                    t.library_desktop_connect_share_alb()
                                } else if offline_only {
                                    t.library_desktop_offline_share_alb()
                                } else if !has_owned_tracks {
                                    t.library_desktop_keep_before_share()
                                } else {
                                    t.library_desktop_share_alb_tip()
                                },
                                class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 hover:text-beet-leaf-text disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer transition-colors",
                                onclick: move |_| {
                                    studio.open_share_modal(ShareModalTarget::Album {
                                        album_id: aid_share.clone(),
                                        title: aname_share.clone(),
                                        artist: aartist_share.clone(),
                                        track_count: owned_track_count,
                                    });
                                },
                                IconShare2 { size: 13 }
                                span { "{t.share_title_album()}" }
                            }
                        }
                    }
                }

                // Album Tracklist
                if album_tracks.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-tertiary",
                        "{t.library_desktop_no_alb_tracks()}"
                    }
                } else {
                    div { class: "space-y-1", role: "list",
                        for (idx, track) in album_tracks.iter().enumerate() {
                            {
                                let queue = album_tracks.clone();
                                let queue_name = album.name.clone();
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
                                        key: "albt-{idx}-{track.id}",
                                        class: "flex items-center gap-1",
                                        div { class: "flex-1 min-w-0",
                                            TrackRow {
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                track_number: Some((idx + 1) as u32),
                                                is_playing: row_playing,
                                                state: row_state,
                                                on_play: move |_| studio.play_collection(player, queue.as_ref().clone(), idx, &queue_name),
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
                                            title: t.track_row_add_to_playlist(),
                                            aria_label: t.library_desktop_add_track_pl_aria(&track.title),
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

        // Outer wrapper + play button + open-album button.
        assert_eq!(click_targets.len(), 3, "expected 3 click listeners");
        let play_btn_id = click_targets[1];
        let open_btn_id = click_targets[2];

        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("<article"), "{html}");
        assert!(html.contains("isolate"), "{html}");
        assert!(html.contains("rounded-[12px]"), "{html}");
        assert!(!html.contains("<span"), "unexpected span in card: {html}");
        assert!(html.contains("aria-label=\"Play Geogaddi\""), "{html}");
        assert!(html.contains("title=\"Play Geogaddi\""), "{html}");
        assert!(html.contains("focus-visible:opacity-100"), "{html}");
        assert!(html.contains("[@media(hover:none)]:opacity-100"), "{html}");
        assert!(
            html.contains("focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-beet-leaf"),
            "{html}"
        );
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
