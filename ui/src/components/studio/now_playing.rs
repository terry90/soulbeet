//! The full player of a phone. The cover gives way first, the play buttons always stay in view and
//! what is between them scrolls.

use dioxus::prelude::*;
use shared::client::DevicePlatform;
use soulbeet_i18n::{use_i18n, Translator};

use crate::player_context::use_clip_ends_below;
use crate::{
    use_player, DecisionSong, FailureAction, IconChevronDown, IconDisc3, IconDiscover, IconInfo,
    IconLaptop, IconListMusic, IconListPlus, IconMic2, IconMusic, IconRepeat, IconRepeatOne,
    IconShare2, IconShuffle, IconSkipBack, IconSkipForward, IconUser, PlayerTrack, RepeatMode, SongDecision,
    StarStrip, StarStripSize, UndoNotices, UndoPlace,
};

use super::cover_image::{ArtFallbackKind, CoverImage};
use super::device_words::MusicPlace;
use super::music_strip::MusicStrip;
use super::playback_failure::{PlayButton, PlaybackNoticeLine};
use super::player_bar::{repeat_aria_label, DevicePlatformIcon, PlayerScrubber};
use super::{
    use_decision_off, DecisionSize, DiscoveryDecision, DrawerTab, StudioMenuButton, StudioMenuItem,
};

const SHEET_ID: &str = "now-playing";

/// The least room for the cover. A window lower than 460 px has none.
const COVER_ROOM: &str = "min-h-[88px] landscape:min-h-0 [@media(max-height:460px)]:portrait:min-h-[40px]";

/// The least room for the lyrics: a line of two rows, the days left and the gaps. What does not fit
/// below them any more scrolls.
const LYRICS_ROOM: &str = "min-h-[108px] landscape:min-h-0";

/// The box of the cover, and of the lyrics in its place. On its side it is no higher than the cover.
const COVER_BOX: &str = "flex-initial min-h-0 w-full h-[260px] landscape:h-auto landscape:aspect-square landscape:max-h-[260px]";

/// Lets Back of the phone close the sheet, see `back.js`. One that is `phone_only` also closes when
/// the window gets wider than a phone.
pub(super) fn close_on_back(sheet_id: &str, phone_only: bool) {
    let script = include_str!("back.js");
    document::eval(&format!("const id = \"{sheet_id}\";\nconst phone = {phone_only};\n{script}"));
}

/// "Discovery · 9d left", as far as the time is known.
fn discovery_line(t: Translator, days_remaining: Option<u32>) -> String {
    match days_remaining {
        None => t.player_discovery_badge().to_string(),
        Some(0) => t.player_discovery_badge_urgent(t.player_expires_today()),
        Some(days) => t.player_discovery_badge_urgent(t.player_days_left_short(days)),
    }
}

#[component]
pub(super) fn NowPlayingSheet(
    /// The kind of the device that plays for this one.
    remote: Option<DevicePlatform>,
    place: MusicPlace,
    devices_open: bool,
    other_devices: bool,
    preview_hint: String,
    on_decide: EventHandler<(PlayerTrack, SongDecision)>,
    on_rate: EventHandler<(PlayerTrack, u8)>,
    on_share: Option<EventHandler<PlayerTrack>>,
    on_add_to_playlist: Option<EventHandler<PlayerTrack>>,
    on_inspect: Callback<()>,
    on_artist_click: Option<EventHandler<String>>,
    on_album_click: Option<EventHandler<String>>,
    on_open_connect: EventHandler<()>,
    on_toggle_drawer: EventHandler<DrawerTab>,
    on_action: EventHandler<FailureAction>,
    /// The list the music comes from.
    source: Option<String>,
    on_open_source: Option<EventHandler<()>>,
    /// The lyrics, which take the place of the cover while `lyrics_open`.
    lyrics: Option<Element>,
    lyrics_open: Signal<bool>,
    /// The listener closes the player.
    on_close: EventHandler<()>,
    /// A page, a drawer or the details open in its place.
    on_leave: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let state = player.snapshot();
    let mut lyrics_open = lyrics_open;
    let mut menu_open = use_signal(|| false);
    let mut more_below = use_signal(|| false);
    // The songs that waited for a decision when they came: their line stays until the next one.
    let mut picked = use_hook(|| CopyValue::new(None::<DecisionSong>));

    let current = state.current_track.clone();
    let has_track = current.is_some();
    let song = current.as_ref().map(DecisionSong::from);
    let had_line = {
        let mut picked = picked.write();
        let same = song
            .as_ref()
            .zip(picked.as_ref())
            .is_some_and(|(now, before)| now.is(&before.ids));
        if !same {
            *picked = song.clone().filter(|song| song.discovery);
        }
        picked.is_some()
    };

    use_clip_ends_below();

    let song_ids = song.as_ref().map(|song| song.ids.clone());
    use_effect(use_reactive((&song_ids,), move |_| {
        if *menu_open.peek() {
            menu_open.set(false);
        }
    }));

    let notice = state.playback_notice().filter(|_| remote.is_none());
    let queue_count = state.queue.len();
    let queue_label = match queue_count {
        0 => t.player_queue_short().to_string(),
        count => format!("{} ({count})", t.player_queue_short()),
    };
    let has_lyrics = lyrics.is_some();
    let shows_lyrics = has_lyrics && lyrics_open() && has_track;
    let away = state.remote_away;
    let strip = place.alone.is_some();
    let off = use_decision_off(current.as_ref().map(|track| DecisionSong::from(track).ids).unwrap_or_default());
    let room = if shows_lyrics { LYRICS_ROOM } else { COVER_ROOM };
    let undo_top = if strip {
        "top-[52px] landscape:top-[4px] [@media(max-height:460px)]:portrait:top-[4px]"
    } else {
        "top-[4px]"
    };

    rsx! {
        div {
            id: SHEET_ID,
            role: "dialog",
            aria_modal: "true",
            aria_label: "{t.player_now_playing_section()}",
            tabindex: "-1",
            class: "fixed inset-0 h-dvh z-50 bg-beet-canvas flex flex-col overflow-hidden sm:hidden safe-top safe-bottom safe-x",
            onmounted: move |evt| {
                close_on_back(SHEET_ID, true);
                spawn(async move {
                    let _ = evt.set_focus(true).await;
                });
            },
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    evt.prevent_default();
                    evt.stop_propagation();
                    on_close.call(());
                }
            },

            div { class: "relative shrink-0 flex items-center justify-between pl-[4px] pr-[5px] pt-[6px]",
                button {
                    r#type: "button",
                    aria_label: "{t.player_close_now_playing()}",
                    title: "{t.player_collapse_now_playing()}",
                    class: "size-[44px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface transition-colors cursor-pointer",
                    onclick: move |_| on_close.call(()),
                    IconChevronDown { size: 22 }
                }
                // On its side and on a low screen the line about another device has no room. Its sign
                // has a place here, also while there is nothing to say.
                div { class: "min-w-0 flex justify-center landscape:mx-[48px] [@media(max-height:460px)]:portrait:mx-[48px]",
                    PlayingFrom { source, on_open_source, on_leave }
                }
                div { class: "hidden landscape:block [@media(max-height:460px)]:portrait:block absolute left-[52px] top-[6px]",
                    MusicStrip {
                        place: place.clone(),
                        open: devices_open,
                        sign: true,
                        class: "rounded-[12px] border",
                        on_open: on_open_connect,
                    }
                }
                if let Some(track) = current.clone() {
                    More {
                        track,
                        open: menu_open,
                        on_share,
                        on_add_to_playlist,
                        on_inspect,
                        on_album_click,
                        on_artist_click,
                        on_leave,
                    }
                } else {
                    div { class: "size-[44px] shrink-0" }
                }
            }

            // It lies in the free band over the cover.
            div { class: "relative z-10 shrink-0",
                div { class: "absolute inset-x-[20px] top-[4px] landscape:hidden [@media(max-height:460px)]:portrait:hidden",
                    MusicStrip {
                        place,
                        open: devices_open,
                        class: "min-h-[44px] px-[13px] rounded-[12px] border",
                        on_open: on_open_connect,
                    }
                }
                UndoNotices {
                    place: UndoPlace::NowPlaying,
                    class: "absolute inset-x-[20px] {undo_top} max-w-[448px] mx-auto landscape:right-auto landscape:mx-0 landscape:w-[calc((100%-40px)*0.38-20px)]",
                }
            }

            // On its side the phone shows the cover beside the rest.
            div { class: "flex-1 min-h-0 w-full px-[20px] pb-[8px] flex flex-col landscape:flex-row landscape:gap-[20px]",
                div {
                    class: "{room} flex-1 min-w-0 flex flex-col items-center justify-center gap-[12px] py-[8px]",
                    // The cover only gives way to the strip when the band is too low for it.
                    if strip {
                        div {
                            class: "min-h-[40px] landscape:hidden [@media(max-height:460px)]:portrait:hidden -mb-[12px]",
                            class: if shows_lyrics { "shrink-0" } else { "flex-1" },
                        }
                    }
                    if shows_lyrics {
                        // As wide as the page, as the lines have a mark before their text.
                        div { class: "{COVER_BOX} relative",
                            div { class: "absolute inset-y-0 -inset-x-[20px]", style: "container-type: size;", {lyrics.clone()} }
                        }
                    } else {
                        div { class: "{COVER_BOX} grid place-items-center [@media(max-height:460px)]:portrait:hidden", style: "container-type: size;",
                            div { class: "size-[min(100cqw,100cqh)] rounded-[16px] overflow-hidden bg-beet-surface border border-beet-border-default shadow-2xl grid place-items-center",
                                if let Some(track) = current.as_ref() {
                                    CoverImage {
                                        src: track.cover_art_url.clone(),
                                        alt: "",
                                        kind: ArtFallbackKind::Track,
                                        icon_size: 52,
                                    }
                                } else {
                                    IconMusic { size: 52, class: "text-beet-text-disabled" }
                                }
                            }
                        }
                    }
                    if had_line {
                        div { class: "h-[24px] shrink-0 flex items-center",
                            if let Some(track) = current.as_ref().filter(|track| track.waits_for_decision()) {
                                span {
                                    role: "img",
                                    title: "{preview_hint}",
                                    aria_label: "{discovery_line(t, track.days_remaining)}. {preview_hint}",
                                    class: "h-[24px] px-[10px] inline-flex items-center gap-[6px] rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold uppercase whitespace-nowrap",
                                    IconDiscover { size: 12 }
                                    "{discovery_line(t, track.days_remaining)}"
                                }
                            }
                        }
                    }
                    if strip && !shows_lyrics {
                        div { class: "flex-1 min-h-0 landscape:hidden [@media(max-height:460px)]:portrait:hidden -mt-[12px]" }
                    }
                }

                div { class: "min-h-0 min-w-0 flex flex-col landscape:justify-center landscape:w-[62%]",
                    // It cuts what stands out at its sides, so it leaves room for the ring of the focus.
                    div {
                        class: "min-h-0 overflow-y-auto overflow-x-clip studio-scrollbar -mx-[6px] px-[6px] flex flex-col gap-[12px] [@media(max-height:360px)]:landscape:gap-[4px] pb-[4px]",
                        class: if more_below() { "[mask-image:linear-gradient(to_top,transparent,black_24px)]" },
                        if let Some(track) = current.clone() {
                            Song { track, notice, on_artist_click, on_album_click, on_leave }
                        } else {
                            div { class: "shrink-0 text-center",
                                p { class: "text-[20px] leading-[28px] font-semibold text-beet-text-secondary", "{t.player_sheet_idle_title()}" }
                                p { class: "text-[14px] leading-[20px] text-beet-text-tertiary", "{t.player_sheet_idle_hint()}" }
                            }
                        }

                        PlayerScrubber {
                            track_id: current.as_ref().map(|track| track.id.clone()),
                            has_track,
                            codec_badge: current.as_ref().and_then(|track| track.codec_badge.clone()),
                            on_badge: move |()| on_inspect.call(()),
                        }

                        if let (Some(track), Some(song)) = (current.clone(), song) {
                            div { class: "shrink-0 px-px py-[4px]",
                                DiscoveryDecision {
                                    song,
                                    size: DecisionSize::Page,
                                    on_decide: {
                                        let track = track.clone();
                                        move |decision| on_decide.call((track.clone(), decision))
                                    },
                                }
                            }
                            div { class: "shrink-0 flex justify-center",
                                StarStrip {
                                    rating: track.rating,
                                    size: StarStripSize::Finger,
                                    off,
                                    aria_label: t.player_rate_track_generic().to_string(),
                                    on_rate: move |rating| on_rate.call((track.clone(), rating)),
                                }
                            }
                        }
                        div {
                            class: "shrink-0 h-px -mt-[13px]",
                            aria_hidden: "true",
                            onvisible: move |evt| {
                                let more = !evt.is_intersecting().unwrap_or(true);
                                if *more_below.peek() != more {
                                    more_below.set(more);
                                }
                            },
                        }
                    }

                    // Shuffle and repeat end on the margin with what is drawn, not with their target.
                    div { class: "shrink-0 -mx-[12px] pt-[8px] [@media(max-height:360px)]:landscape:pt-0 flex items-center justify-between",
                        button {
                            r#type: "button",
                            aria_pressed: if state.shuffle { "true" } else { "false" },
                            aria_label: "{t.player_toggle_shuffle()}",
                            class: side_button(state.shuffle),
                            onclick: move |_| player.toggle_shuffle(),
                            IconShuffle { size: 20 }
                        }
                        button {
                            r#type: "button",
                            aria_label: "{t.player_previous_track()}",
                            disabled: !has_track,
                            aria_disabled: away.then_some("true"),
                            class: STEP_BUTTON,
                            onclick: move |_| player.previous(),
                            IconSkipBack { size: 24 }
                        }
                        PlayButton {
                            status: state.status.clone(),
                            notice,
                            song: current.as_ref().map(|track| track.title.clone()).unwrap_or_default(),
                            icon: 26,
                            disabled: !has_track && state.queue.is_empty(),
                            away,
                            class: "size-[64px] shrink-0 rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink shadow-xl hover:brightness-105 active:scale-95 disabled:opacity-40 disabled:pointer-events-none cursor-pointer transition-[filter,transform]",
                            on_toggle: move |_| player.toggle_play_pause(),
                            on_action,
                        }
                        button {
                            r#type: "button",
                            aria_label: "{t.player_next_track()}",
                            disabled: !has_track,
                            aria_disabled: away.then_some("true"),
                            class: STEP_BUTTON,
                            onclick: move |_| player.next(),
                            IconSkipForward { size: 24 }
                        }
                        button {
                            r#type: "button",
                            aria_label: "{repeat_aria_label(state.repeat, t)}",
                            class: side_button(state.repeat != RepeatMode::Off),
                            onclick: move |_| player.cycle_repeat(),
                            if state.repeat == RepeatMode::One {
                                IconRepeatOne { size: 20 }
                            } else {
                                IconRepeat { size: 20 }
                            }
                        }
                    }

                    div { class: "shrink-0 pt-[8px] [@media(max-height:360px)]:landscape:pt-0 flex items-center justify-between gap-[8px]",
                        button {
                            r#type: "button",
                            "data-devices-button": "",
                            class: utility_button(remote.is_some()),
                            onclick: move |_| on_open_connect.call(()),
                            span { class: "relative inline-flex",
                                if let Some(platform) = remote {
                                    DevicePlatformIcon { platform, size: 18 }
                                } else {
                                    IconLaptop { size: 18 }
                                }
                                if other_devices {
                                    span { class: "absolute -top-[2px] -right-[2px] size-[6px] rounded-full bg-beet-leaf-glow" }
                                }
                            }
                            span { "{t.player_devices()}" }
                        }
                        button {
                            r#type: "button",
                            aria_pressed: has_lyrics.then_some(if shows_lyrics { "true" } else { "false" }),
                            aria_label: (!has_lyrics).then(|| t.player_open_lyrics()),
                            disabled: !has_track,
                            class: utility_button(shows_lyrics),
                            onclick: move |_| {
                                if has_lyrics {
                                    lyrics_open.toggle();
                                } else {
                                    on_leave.call(());
                                    on_toggle_drawer.call(DrawerTab::Lyrics);
                                }
                            },
                            IconMic2 { size: 18 }
                            span { "{t.player_lyrics()}" }
                        }
                        button {
                            r#type: "button",
                            aria_label: "{t.player_open_queue()}",
                            class: utility_button(false),
                            onclick: move |_| {
                                on_leave.call(());
                                on_toggle_drawer.call(DrawerTab::Queue);
                            },
                            IconListMusic { size: 18 }
                            span { "{queue_label}" }
                        }
                    }
                }
            }
        }
    }
}

const STEP_BUTTON: &str = "aria-disabled:opacity-40 aria-disabled:cursor-default size-[48px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-primary hover:bg-beet-surface disabled:opacity-40 disabled:pointer-events-none cursor-pointer transition-colors";

fn side_button(on: bool) -> String {
    let look = if on {
        "text-beet-leaf-text bg-beet-leaf-surface"
    } else {
        "text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface"
    };
    format!("size-[44px] shrink-0 rounded-full inline-flex items-center justify-center cursor-pointer transition-colors {look}")
}

fn utility_button(on: bool) -> String {
    let color = if on {
        "text-beet-leaf-text"
    } else {
        "text-beet-text-secondary hover:text-beet-text-primary"
    };
    format!("min-h-[44px] inline-flex items-center gap-[8px] text-[14px] max-[359px]:text-[13px] max-[359px]:gap-[6px] font-medium whitespace-nowrap disabled:opacity-40 cursor-pointer transition-colors {color}")
}

/// Names the list that plays and opens it.
#[component]
fn PlayingFrom(
    source: Option<String>,
    on_open_source: Option<EventHandler<()>>,
    on_leave: EventHandler<()>,
) -> Element {
    const LINE: &str = "max-w-full truncate tabular-nums-mono text-[11px] leading-[14px] font-semibold uppercase";
    let t = use_i18n();
    let Some(source) = source.filter(|source| !source.trim().is_empty()) else {
        return rsx! {
            p { class: "min-w-0 px-[8px] {LINE} tracking-[0.16em] text-beet-text-tertiary",
                "{t.player_now_playing_upper()}"
            }
        };
    };
    let lines = rsx! {
        span { class: "{LINE} tracking-[0.12em] text-beet-text-tertiary", "{t.player_playing_from()}" }
        span { class: "{LINE} tracking-[0.04em] text-beet-text-secondary group-hover:text-beet-text-primary", "{source}" }
    };
    match on_open_source {
        Some(open) => rsx! {
            button {
                r#type: "button",
                class: "group min-w-0 h-[44px] px-[8px] flex flex-col items-center justify-center gap-[2px] rounded-[8px] cursor-pointer",
                onclick: move |_| {
                    on_leave.call(());
                    open.call(());
                },
                {lines}
            }
        },
        None => rsx! {
            div { class: "min-w-0 px-[8px] flex flex-col items-center gap-[2px]", {lines} }
        },
    }
}

#[component]
fn Song(
    track: PlayerTrack,
    notice: Option<crate::PlaybackNotice>,
    on_artist_click: Option<EventHandler<String>>,
    on_album_click: Option<EventHandler<String>>,
    on_leave: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let artist = track.artist.clone();
    let album = track.album.clone().filter(|album| !album.trim().is_empty());
    rsx! {
        div { class: "shrink-0 min-w-0",
            div { class: "flex items-center gap-[8px] min-w-0 -mb-0.5",
                h2 { class: "text-[22px] leading-[28px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                    "{track.title}"
                }
                if on_this_device(&track) {
                    span {
                        class: "size-[6px] rounded-full bg-beet-leaf-glow shrink-0",
                        role: "img",
                        title: t.player_available_offline(),
                        aria_label: t.player_available_offline(),
                    }
                }
            }
            PlaybackNoticeLine { notice, class: "text-[14px] leading-[20px]",
                div { class: "flex items-center gap-[6px] min-w-0 text-[14px] leading-[20px] text-beet-text-secondary",
                    if let Some(on_artist) = on_artist_click {
                        button {
                            r#type: "button",
                            class: "truncate text-left hover:text-beet-text-primary hover:underline cursor-pointer",
                            onclick: move |_| {
                                on_leave.call(());
                                on_artist.call(artist.clone());
                            },
                            "{track.artist}"
                        }
                    } else {
                        span { class: "truncate", "{track.artist}" }
                    }
                    if let Some(album) = album {
                        span { class: "shrink-0", aria_hidden: "true", "·" }
                        if let Some(on_album) = on_album_click {
                            button {
                                r#type: "button",
                                class: "truncate text-left hover:text-beet-text-primary hover:underline cursor-pointer",
                                onclick: {
                                    let album = album.clone();
                                    move |_| {
                                        on_leave.call(());
                                        on_album.call(album.clone());
                                    }
                                },
                                "{album}"
                            }
                        } else {
                            span { class: "truncate", "{album}" }
                        }
                    }
                }
            }
        }
    }
}

fn on_this_device(track: &PlayerTrack) -> bool {
    !track.waits_for_decision() && track.is_offline_cached
}

/// What the row of buttons has no place for. It closes when the song changes.
#[component]
fn More(
    track: PlayerTrack,
    open: Signal<bool>,
    on_share: Option<EventHandler<PlayerTrack>>,
    on_add_to_playlist: Option<EventHandler<PlayerTrack>>,
    on_inspect: Callback<()>,
    on_album_click: Option<EventHandler<String>>,
    on_artist_click: Option<EventHandler<String>>,
    on_leave: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let owned = !track.is_discovery && !track.id.is_empty();
    let album = track.album.clone().filter(|album| !album.trim().is_empty());
    let artist = Some(track.artist.clone()).filter(|artist| !artist.trim().is_empty());
    let place = if on_this_device(&track) {
        t.player_on_this_device()
    } else {
        t.player_not_on_this_device()
    };
    let subtitle = match &artist {
        Some(artist) => format!("{artist} · {place}"),
        None => place.to_string(),
    };
    rsx! {
        StudioMenuButton {
            label: t.track_row_more_actions_for(&track.title),
            title: track.title.clone(),
            subtitle: subtitle.clone(),
            // The sheet has its own head with the same words.
            header: rsx! {
                div { class: "group-data-[form=sheet]/menu:hidden w-0 min-w-full px-[10px] pt-[6px] pb-[8px] mb-[6px] border-b border-beet-border-default",
                    p { class: "text-[14px] leading-[20px] font-semibold text-beet-text-primary truncate", "{track.title}" }
                    p { class: "text-[12px] leading-[17px] text-beet-text-secondary line-clamp-2", "{subtitle}" }
                }
            },
            class: "size-[44px] rounded-full text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface",
            size: 20,
            open,
            if let Some(on_add) = on_add_to_playlist.filter(|_| owned) {
                StudioMenuItem {
                    icon: rsx! { IconListPlus { size: 16 } },
                    label: t.track_row_add_to_playlist(),
                    on_pick: {
                        let track = track.clone();
                        move |_| on_add.call(track.clone())
                    },
                }
            }
            if let Some(on_share) = on_share.filter(|_| owned) {
                StudioMenuItem {
                    icon: rsx! { IconShare2 { size: 16 } },
                    label: t.player_share_track(),
                    on_pick: {
                        let track = track.clone();
                        move |_| on_share.call(track.clone())
                    },
                }
            }
            StudioMenuItem {
                icon: rsx! { IconInfo { size: 16 } },
                label: t.player_track_inspector(),
                on_pick: move |_| on_inspect.call(()),
            }
            if let (Some(on_album), Some(album)) = (on_album_click, album) {
                StudioMenuItem {
                    icon: rsx! { IconDisc3 { size: 16 } },
                    label: t.track_row_go_to_album(),
                    on_pick: move |_| {
                        on_leave.call(());
                        on_album.call(album.clone());
                    },
                }
            }
            if let (Some(on_artist), Some(artist)) = (on_artist_click, artist) {
                StudioMenuItem {
                    icon: rsx! { IconUser { size: 16 } },
                    label: t.track_row_go_to_artist(),
                    on_pick: move |_| {
                        on_leave.call(());
                        on_artist.call(artist.clone());
                    },
                }
            }
        }
    }
}
