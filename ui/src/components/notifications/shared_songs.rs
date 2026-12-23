use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::notifications::{ShareBatchDetailDto, ShareBatchTrackDto, ShareBatchTrackStatus};
use soulbeet_i18n::{use_i18n, Translator};

use super::{share_age, ShareInbox};
use crate::{
    format_duration, sleep_ms, use_player, ArtFallbackKind, CoverArtMode, CoverImage,
    IconAlertTriangle, IconDisc3, IconListMusic, IconListPlus, IconLoader, IconMoreHorizontal,
    IconPlay, IconRefreshCw, Modal, PlayerTrack, TrackIndex,
};

/// Songs that are still being added are looked at again this often, for this long.
const LOOK_AGAIN_MS: u32 = 3_000;
const LOOKS: u32 = 10;

/// Music that someone shared at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedSongsRequest {
    pub batch_id: String,
    /// The message that told of it, where that is known.
    pub notification_id: Option<String>,
    /// Whose copy, for the one who shared it.
    pub recipient_user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedSongsFailure {
    Gone,
    Failed(String),
}

pub type SharedSongsAnswer =
    Pin<Box<dyn Future<Output = Result<ShareBatchDetailDto, SharedSongsFailure>>>>;

/// Songs to play.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedTracks {
    pub tracks: Vec<ShareBatchTrackDto>,
    /// For a song without a cover of its own.
    pub cover_art_id: Option<String>,
    /// Only to have them ready once they are played.
    pub ahead: bool,
}

impl SharedTracks {
    /// The songs as the share tells of them. A client puts what its library knows in their place.
    pub fn plain(&self, covers: CoverArtMode) -> Vec<PlayerTrack> {
        let id_of = |id: &Option<String>| {
            let id = id.as_deref().map(str::trim).unwrap_or_default();
            (!id.is_empty()).then(|| id.to_string())
        };
        self.tracks
            .iter()
            .filter_map(|track| {
                let id = id_of(&track.song_id)?;
                let cover = id_of(&track.cover_art_id)
                    .or_else(|| id_of(&self.cover_art_id))
                    .unwrap_or_else(|| id.clone());
                Some(PlayerTrack {
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    album: id_of(&Some(track.album.clone())),
                    duration_secs: track.duration_s,
                    cover_art_url: covers.url_for(Some(&cover), 256),
                    cover_art_id: Some(cover),
                    id,
                    ..Default::default()
                })
            })
            .collect()
    }
}

/// How a client asks for the songs.
#[derive(Clone, Copy, PartialEq)]
pub struct SharedSongsRequests {
    pub load: Callback<SharedSongsRequest, SharedSongsAnswer>,
    pub tracks: Callback<SharedTracks, Pin<Box<dyn Future<Output = Vec<PlayerTrack>>>>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Loading,
    Songs(ShareBatchDetailDto),
    Gone,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Put {
    Now,
    Next,
    Last,
}

fn is_ready(track: &ShareBatchTrackDto) -> bool {
    track.status == ShareBatchTrackStatus::Ready && track.song_id.is_some()
}

fn is_indexing(detail: &ShareBatchDetailDto) -> bool {
    detail.indexing_count > 0
        || (detail.tracks.iter()).any(|track| track.status == ShareBatchTrackStatus::Indexing)
}

fn recipients(names: &[String], t: Translator) -> String {
    let names: Vec<&str> = (names.iter().map(|name| name.trim()))
        .filter(|name| !name.is_empty())
        .collect();
    match names.as_slice() {
        [] => t.share_your_household().to_string(),
        [one] => one.to_string(),
        [a, b] => t.share_list_pair(a, b),
        [a, b, rest @ ..] => t.share_list_more(rest.len() as u64, a, b),
    }
}

fn joined(parts: &[&str]) -> String {
    (parts.iter().map(|part| part.trim()))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The songs someone shared. Opening it never touches what plays, only its buttons do.
#[component]
pub fn SharedSongs(
    inbox: ShareInbox,
    request: SharedSongsRequest,
    requests: SharedSongsRequests,
    #[props(default)] covers: CoverArtMode,
    on_open_album: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let mut shown = use_signal(|| Shown::Loading);
    let mut refreshing = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut asked = use_signal(|| 0u64);
    let close = use_callback(move |()| {
        let mut songs = inbox.songs;
        songs.set(None);
    });

    let wanted = request.clone();
    let load = use_callback(move |()| {
        let number = *asked.peek() + 1;
        asked.set(number);
        let wanted = wanted.clone();
        spawn(async move {
            for look in 0..=LOOKS {
                if look > 0 {
                    sleep_ms(LOOK_AGAIN_MS).await;
                }
                if *asked.peek() != number {
                    return;
                }
                let known = matches!(*shown.peek(), Shown::Songs(_));
                if known {
                    refreshing.set(true);
                } else {
                    shown.set(Shown::Loading);
                }
                let answer = requests.load.call(wanted.clone()).await;
                if *asked.peek() != number {
                    return;
                }
                refreshing.set(false);
                let detail = match answer {
                    Ok(detail) => detail,
                    Err(SharedSongsFailure::Gone) => return shown.set(Shown::Gone),
                    Err(SharedSongsFailure::Failed(_)) if known => return,
                    Err(SharedSongsFailure::Failed(why)) => return shown.set(Shown::Failed(why)),
                };
                let is_indexing = is_indexing(&detail);
                let ready = ready(&detail, true);
                shown.set(Shown::Songs(detail));
                if !ready.tracks.is_empty() {
                    spawn(async move {
                        requests.tracks.call(ready).await;
                    });
                }
                if !is_indexing {
                    return;
                }
            }
        });
    });
    use_hook(|| load.call(()));

    // Once, also when the server refuses: the list says so and offers it again.
    let mut told = use_hook(|| CopyValue::new(false));
    use_effect(move || {
        if *told.peek() {
            return;
        }
        if let Shown::Songs(detail) = &*shown.read() {
            told.set(!detail.is_recipient || inbox.opened(&request, &detail.batch_id));
        }
    });

    let put = use_callback(move |(tracks, how): (SharedTracks, Put)| {
        busy.set(true);
        spawn(async move {
            let mut tracks = requests.tracks.call(tracks).await;
            busy.set(false);
            match (how, tracks.len()) {
                (_, 0) => return,
                (Put::Now, 1) => player.play_track(tracks.remove(0)),
                (Put::Now, _) => player.play_queue(tracks, 0),
                (Put::Next, 1) => player.enqueue_next(tracks.remove(0)),
                (Put::Next, _) => player.enqueue_next_batch(tracks),
                (Put::Last, 1) => player.enqueue_last(tracks.remove(0)),
                (Put::Last, _) => player.enqueue_last_batch(tracks),
            }
            if how == Put::Now {
                close.call(());
            }
        });
    });

    let shown = shown.read();
    let (heading, body, footer) = match &*shown {
        Shown::Loading => (
            rsx! {
                Heading { title: t.share_shared_music(),
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5", "{t.share_loading_details()}" }
                }
            },
            rsx! {
                div { class: "py-10 flex flex-col items-center justify-center gap-3 text-beet-text-secondary",
                    IconLoader { size: 22, class: "text-beet-accent-text animate-spin".to_string() }
                    p { class: "text-[13px]", "{t.share_preparing_preview()}" }
                }
            },
            None,
        ),
        Shown::Gone => (
            rsx! { Heading { title: t.share_shared_music() } },
            rsx! {
                Trouble { title: t.share_unavailable_title(), line: t.share_unavailable_body() }
            },
            Some(rsx! {
                div { class: "flex justify-end", CloseButton { on_close: close } }
            }),
        ),
        Shown::Failed(why) => (
            rsx! { Heading { title: t.share_shared_music() } },
            rsx! {
                Trouble { title: t.share_load_error_title(), line: why.clone(), failed: true }
            },
            Some(rsx! {
                div { class: "flex items-center justify-end gap-2",
                    CloseButton { on_close: close }
                    button {
                        r#type: "button",
                        class: "h-11 sm:h-10 px-4 rounded-[10px] bg-beet-accent-solid hover:brightness-110 text-[13px] font-semibold text-beet-text-primary transition-[filter] cursor-pointer inline-flex items-center gap-1.5",
                        onclick: move |_| load.call(()),
                        IconRefreshCw { size: 14 }
                        span { "{t.modal_try_again()}" }
                    }
                }
            }),
        ),
        Shown::Songs(detail) => {
            let all = ready(detail, false);
            let is_indexing = is_indexing(detail);
            let footer = if all.tracks.is_empty() && !is_indexing {
                rsx! {
                    div { class: "flex justify-end", CloseButton { on_close: close } }
                }
            } else {
                rsx! {
                    PlayAll {
                        all,
                        many: detail.is_album || detail.tracks.len() > 1,
                        some_owned: detail.already_owned_count > 0,
                        album_id: detail.album_id.clone(),
                        busy: busy(),
                        on_put: put,
                        on_open_album: move |id| {
                            close.call(());
                            on_open_album.call(id);
                        },
                    }
                }
            };
            (
                rsx! { SharedBy { detail: detail.clone() } },
                rsx! {
                    Songs {
                        detail: detail.clone(),
                        covers,
                        is_indexing,
                        refreshing: refreshing(),
                        busy: busy(),
                        on_refresh: load,
                        on_put: put,
                    }
                },
                Some(footer),
            )
        }
    };

    rsx! {
        Modal {
            grows: true,
            on_close: close,
            header: heading,
            footer,
            max_width_class: "max-w-lg",
            {body}
        }
    }
}

/// The songs that can be played.
fn ready(detail: &ShareBatchDetailDto, ahead: bool) -> SharedTracks {
    let tracks = detail.tracks.iter().filter(|track| is_ready(track));
    SharedTracks {
        tracks: tracks.cloned().collect(),
        cover_art_id: cover_of(detail),
        ahead,
    }
}

fn cover_of(detail: &ShareBatchDetailDto) -> Option<String> {
    let of_a_song = || {
        detail
            .tracks
            .iter()
            .find_map(|track| track.cover_art_id.clone())
    };
    detail.cover_art_id.clone().or_else(of_a_song)
}

#[component]
fn Heading(#[props(into)] title: String, #[props(default)] children: Element) -> Element {
    rsx! {
        div { class: "min-w-0",
            h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight truncate", "{title}" }
            {children}
        }
    }
}

#[component]
fn SharedBy(detail: ShareBatchDetailDto) -> Element {
    let t = use_i18n();
    let title = if detail.is_album {
        t.share_shared_album()
    } else if detail.tracks.len() > 1 {
        t.share_shared_tracks_heading()
    } else {
        t.share_shared_track_singular()
    };
    let who = if !detail.is_recipient {
        t.share_shared_with_list(recipients(&detail.recipient_usernames, t))
    } else if detail.sender_username.trim().is_empty() {
        t.share_shared_by(t.share_someone())
    } else {
        t.share_shared_by(&detail.sender_username)
    };
    let age = share_age(&detail.created_at, t.locale());
    rsx! {
        Heading { title,
            div { class: "flex items-center gap-1.5 text-[12px] font-medium text-beet-accent-text mt-0.5 min-w-0",
                span { class: "truncate", "{who}" }
                if !age.is_empty() {
                    span { class: "text-beet-text-tertiary shrink-0", "· {age}" }
                }
            }
        }
    }
}

#[component]
fn Trouble(
    #[props(into)] title: String,
    #[props(into)] line: String,
    #[props(default)] failed: bool,
) -> Element {
    let tone = if failed {
        "bg-beet-crimson-surface border-beet-crimson-solid/35 text-beet-crimson-text"
    } else {
        "bg-beet-surface border-beet-border-subtle text-beet-text-tertiary"
    };
    rsx! {
        div { class: "py-8 flex flex-col items-center justify-center text-center space-y-3",
            div { class: "w-11 h-11 rounded-2xl border flex items-center justify-center {tone}",
                IconAlertTriangle { size: 20 }
            }
            p { class: "text-[14.5px] font-medium text-beet-text-primary", "{title}" }
            p { class: "text-[12.5px] text-beet-text-secondary max-w-[36ch]", "{line}" }
        }
    }
}

#[component]
fn CloseButton(on_close: EventHandler<()>) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            r#type: "button",
            class: "h-11 sm:h-10 px-4 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
            onclick: move |_| on_close.call(()),
            "{t.modal_close()}"
        }
    }
}

#[component]
fn Songs(
    detail: ShareBatchDetailDto,
    covers: CoverArtMode,
    is_indexing: bool,
    refreshing: bool,
    busy: bool,
    on_refresh: EventHandler<()>,
    on_put: EventHandler<(SharedTracks, Put)>,
) -> Element {
    let t = use_i18n();
    let open_row = use_signal(|| None::<String>);
    let cover_art_id = cover_of(&detail);
    let cover = covers.url_for(cover_art_id.as_deref(), 256);
    let songs = detail.tracks.len();
    let many = detail.is_album || songs > 1;
    let ready = detail.tracks.iter().filter(|track| is_ready(track)).count();
    let all_removed = songs > 0
        && (detail.tracks.iter()).all(|track| track.status == ShareBatchTrackStatus::Removed);
    let lead = detail.tracks.first();
    let text = |part: fn(&ShareBatchTrackDto) -> &str| lead.map(part).unwrap_or_default();
    let artist = text(|track| &track.artist);
    let (title, line) = if many {
        let name = detail
            .album_name
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        let title = match name {
            "" => t.share_n_shared_tracks(songs as u64),
            name => name.to_string(),
        };
        (
            title,
            joined(&[artist, &t.player_track_count(songs as u64)]),
        )
    } else {
        let length = lead.and_then(|track| track.duration_s).map(format_duration);
        let line = joined(&[
            artist,
            text(|track| &track.album),
            &length.unwrap_or_default(),
        ]);
        let title = match text(|track| &track.title) {
            "" => t.share_shared_track_singular().to_string(),
            title => title.to_string(),
        };
        (title, line)
    };
    let kind = match detail.is_album {
        true => ArtFallbackKind::Album,
        false => ArtFallbackKind::Track,
    };
    rsx! {
        div { class: "space-y-4",
            div { class: "flex items-center gap-3.5",
                div { class: "w-[72px] h-[72px] sm:w-[80px] sm:h-[80px] rounded-[12px] overflow-hidden shrink-0 bg-beet-sunken border border-beet-border-subtle shadow-md",
                    CoverImage { src: cover, alt: title.clone(), kind, icon_size: 28 }
                }
                div { class: "min-w-0 flex-1 space-y-1",
                    p { class: "text-[16px] font-semibold text-beet-text-primary leading-snug line-clamp-2", "{title}" }
                    if !line.is_empty() {
                        p { class: "text-[13px] text-beet-text-secondary leading-snug line-clamp-2", "{line}" }
                    }
                    if detail.already_owned_count > 0 {
                        p { class: "text-[12px] text-beet-leaf-text font-medium pt-0.5",
                            "{t.share_already_in_your_lib(detail.already_owned_count as u64)}"
                        }
                    }
                }
            }
            if is_indexing {
                div { class: "rounded-[10px] bg-beet-accent-surface/60 border border-beet-accent/35 px-3.5 py-2.5 flex items-center justify-between gap-3",
                    div { class: "flex items-center gap-2 min-w-0 text-[12.5px] text-beet-accent-text",
                        IconLoader { size: 14, class: "animate-spin shrink-0".to_string() }
                        span { class: "leading-snug", "{t.share_capture_finishing_library()}" }
                    }
                    button {
                        r#type: "button",
                        disabled: refreshing,
                        class: "h-11 sm:h-9 px-3 sm:px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high transition-colors inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 shrink-0",
                        onclick: move |_| on_refresh.call(()),
                        IconRefreshCw { size: 12 }
                        span { "{t.modal_refresh()}" }
                    }
                }
            } else if all_removed {
                div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle px-3.5 py-3 flex items-center gap-2.5 text-[13px] text-beet-text-secondary",
                    IconAlertTriangle { size: 16, class: "text-beet-text-tertiary shrink-0".to_string() }
                    span { "{t.share_no_longer_in_lib()}" }
                }
            }
            if many && songs > 0 {
                div { class: "space-y-1.5",
                    div { class: "flex items-center justify-between px-1",
                        span { class: "tabular-nums-mono text-[10.5px] font-semibold uppercase tracking-[0.08em] text-beet-text-tertiary",
                            "{t.share_shared_tracks_heading()}"
                        }
                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary", "{t.share_n_ready(ready)}" }
                    }
                    div { class: "rounded-[12px] border border-beet-border-subtle bg-beet-sunken/35 divide-y divide-beet-border-subtle overflow-hidden",
                        for (index, track) in detail.tracks.iter().cloned().enumerate() {
                            Song {
                                key: "{track.share_id}",
                                number: index as u32 + 1,
                                track,
                                cover_art_id: cover_art_id.clone(),
                                busy,
                                open_row,
                                on_put,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Song(
    number: u32,
    track: ShareBatchTrackDto,
    cover_art_id: Option<String>,
    busy: bool,
    /// The song whose Play Next and Add to Queue are open on a phone.
    open_row: Signal<Option<String>>,
    on_put: EventHandler<(SharedTracks, Put)>,
) -> Element {
    let t = use_i18n();
    let mut open_row = open_row;
    let can_play = is_ready(&track);
    let is_open = open_row().as_deref() == Some(track.share_id.as_str());
    let row = track.share_id.clone();
    let put = {
        let track = track.clone();
        use_callback(move |how| {
            open_row.set(None);
            let tracks = vec![track.clone()];
            let cover_art_id = cover_art_id.clone();
            on_put.call((
                SharedTracks {
                    tracks,
                    cover_art_id,
                    ahead: false,
                },
                how,
            ));
        })
    };
    let title = &track.title;
    let ways = [
        (
            Put::Next,
            t.player_play_next(),
            t.share_play_track_next_aria(title),
        ),
        (
            Put::Last,
            t.player_add_to_queue(),
            t.share_add_track_queue_aria(title),
        ),
    ];
    let icon = |how: Put, size: u32| match how {
        Put::Next => rsx! { IconListMusic { size } },
        _ => rsx! { IconListPlus { size } },
    };
    let line = joined(&[&track.artist]);
    rsx! {
        div { class: "pl-2.5 pr-3 py-2.5 space-y-2",
            div { class: "flex items-center gap-2.5 min-w-0",
                TrackIndex { number }
                div { class: "min-w-0 flex-1",
                    p {
                        class: "text-[13.5px] font-medium leading-snug truncate",
                        class: if can_play { "text-beet-text-primary" } else { "text-beet-text-tertiary" },
                        "{title}"
                    }
                    div { class: "flex items-center gap-1.5 min-w-0 text-[12px] text-beet-text-secondary",
                        if !line.is_empty() {
                            span { class: "truncate", "{line}" }
                        }
                        if let Some(length) = track.duration_s.map(format_duration) {
                            span { class: "tabular-nums-mono text-beet-text-tertiary shrink-0", "· {length}" }
                        }
                    }
                }
                if track.status == ShareBatchTrackStatus::Indexing {
                    span { class: "px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[11px] font-medium shrink-0",
                        "{t.share_finishing_up()}"
                    }
                } else if track.status == ShareBatchTrackStatus::Removed {
                    span { class: "px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary text-[11px] font-medium shrink-0",
                        "{t.share_unavailable()}"
                    }
                }
                if can_play {
                    div { class: "flex items-center gap-1 shrink-0",
                        button {
                            r#type: "button",
                            disabled: busy,
                            aria_label: t.player_play_track_aria(title),
                            title: t.player_play_now(),
                            class: "w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-primary hover:bg-beet-accent-solid hover:border-beet-accent-solid transition-colors inline-flex items-center justify-center cursor-pointer disabled:opacity-50",
                            onclick: move |_| put.call(Put::Now),
                            IconPlay { size: 13, filled: true }
                        }
                        for (how, words, name) in ways.clone() {
                            button {
                                r#type: "button",
                                disabled: busy,
                                aria_label: name,
                                title: words,
                                class: "hidden sm:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer disabled:opacity-50",
                                onclick: move |_| put.call(how),
                                {icon(how, 15)}
                            }
                        }
                        button {
                            r#type: "button",
                            aria_label: t.track_row_more_actions_for(title),
                            aria_expanded: is_open,
                            class: "sm:hidden w-11 h-11 rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                            onclick: move |_| open_row.set((!is_open).then(|| row.clone())),
                            IconMoreHorizontal { size: 16 }
                        }
                    }
                }
            }
            if can_play && is_open {
                div { class: "sm:hidden grid grid-cols-1 gap-2 pt-0.5",
                    for (how, words, _) in ways {
                        button {
                            r#type: "button",
                            disabled: busy,
                            class: "min-w-0 h-11 px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-50",
                            onclick: move |_| put.call(how),
                            {icon(how, 13)}
                            span { class: "min-w-0 truncate", "{words}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PlayAll(
    all: SharedTracks,
    many: bool,
    some_owned: bool,
    album_id: Option<String>,
    busy: bool,
    on_put: EventHandler<(SharedTracks, Put)>,
    on_open_album: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let songs = all.tracks.len();
    let none = songs == 0 || busy;
    let play = if !many || songs <= 1 {
        t.player_play_now().to_string()
    } else if some_owned {
        t.share_play_n_new_tracks(songs as u64)
    } else {
        t.share_play_all().to_string()
    };
    let put = use_callback(move |how| on_put.call((all.clone(), how)));
    rsx! {
        div { class: "space-y-2",
            button {
                r#type: "button",
                disabled: none,
                class: "w-full h-11 px-4 rounded-[10px] bg-beet-leaf-solid enabled:hover:brightness-110 text-beet-leaf-ink text-[14px] font-semibold transition-[filter,color,background-color,border-color] inline-flex items-center justify-center gap-2 cursor-pointer disabled:bg-beet-surface-high disabled:text-beet-text-disabled disabled:border disabled:border-beet-border-subtle disabled:opacity-100 disabled:cursor-not-allowed",
                onclick: move |_| put.call(Put::Now),
                if busy {
                    IconLoader { size: 15, class: "animate-spin".to_string() }
                } else {
                    IconPlay { size: 15, filled: true }
                }
                span { "{play}" }
            }
            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2",
                for (how, words) in [(Put::Next, t.player_play_next()), (Put::Last, t.player_add_to_queue())] {
                    button {
                        r#type: "button",
                        disabled: none,
                        class: "min-w-0 h-11 sm:h-10 px-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-medium text-beet-text-primary transition-colors inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                        onclick: move |_| put.call(how),
                        if how == Put::Next {
                            IconListMusic { size: 15 }
                        } else {
                            IconListPlus { size: 15 }
                        }
                        span { class: "min-w-0 truncate", "{words}" }
                    }
                }
            }
            if let Some(album_id) = album_id {
                button {
                    r#type: "button",
                    class: "w-full h-11 sm:h-9 px-3 rounded-[10px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors inline-flex items-center justify-center gap-1.5 cursor-pointer",
                    onclick: move |_| on_open_album.call(album_id.clone()),
                    IconDisc3 { size: 15 }
                    span { "{t.share_open_album()}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{page, songs, Shown};
    use super::super::InboxFailure::Refused;
    use super::*;
    use shared::inbox::InboxAct;

    fn from_the_list(title: &str, notification_id: Option<&str>) -> SharedSongsRequest {
        SharedSongsRequest {
            batch_id: format!("batch of {title}"),
            notification_id: notification_id.map(str::to_string),
            recipient_user_id: None,
        }
    }

    #[tokio::test]
    async fn a_message_is_read_once_its_songs_are_there_and_a_refusal_leaves_play_alone() {
        let mut shown = Shown::with(&["Night Garden"]);
        shown.act(|inbox| inbox.open_songs(from_the_list("Night Garden", Some("Night Garden"))));
        assert_eq!(
            (shown.waiting(), shown.inbox.unread()),
            ((0, 0), 1),
            "nothing seen yet"
        );
        let pressed = shown.songs(songs(&["Salt Radio"]));
        assert_eq!(shown.inbox.unread(), 1, "until the server has it");
        let read = InboxAct::Read(vec!["Night Garden".into()]);
        assert_eq!(shown.write(Err(Refused)), read);
        assert_eq!(
            (shown.inbox.unread(), shown.waiting()),
            (1, (0, 0)),
            "told once"
        );
        assert!(
            shown.player.current_track().is_none(),
            "what plays is left alone"
        );

        let [.., play, _next, _last] = pressed[..] else {
            panic!("three ways to play in {}", shown.html())
        };
        crate::click(&mut shown.dom, play);
        assert_eq!(shown.player.current_track().unwrap().title, "Salt Radio");
        assert_eq!(*shown.inbox.songs.peek(), None);
    }

    #[tokio::test]
    async fn a_link_marks_its_message_read_when_the_list_comes_after_the_songs() {
        let mut shown = Shown::loading();
        shown.act(|inbox| inbox.open_songs(from_the_list("Night Garden", None)));
        let mut detail = songs(&["Salt Radio"]);
        detail.batch_id = "batch of Night Garden".into();
        shown.songs(detail);
        assert_eq!(shown.waiting(), (1, 0));
        shown.list(Ok(page(&["Paper Lanterns", "Night Garden"])));
        assert_eq!(shown.waiting(), (0, 1));
        assert_eq!(
            shown.write(Ok(1)),
            InboxAct::Read(vec!["Night Garden".into()])
        );
        assert_eq!((shown.inbox.unread(), shown.waiting()), (1, (0, 0)));
    }

    #[tokio::test]
    async fn the_one_who_shared_marks_nothing_read() {
        let mut shown = Shown::with(&["Night Garden"]);
        shown.act(|inbox| inbox.open_songs(from_the_list("Night Garden", None)));
        let mut detail = songs(&["Salt Radio"]);
        detail.batch_id = "batch of Night Garden".into();
        detail.is_recipient = false;
        shown.songs(detail);
        assert_eq!(shown.waiting(), (0, 0));
    }

    #[test]
    fn a_share_names_its_people_and_only_counts_the_rest() {
        let names = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
            recipients(&names, Translator(soulbeet_i18n::Locale::En))
        };
        assert_eq!(names(&[]), "your household");
        assert_eq!(names(&["Alice", " "]), "Alice");
        assert_eq!(names(&["Alice", "Bob"]), "Alice and Bob");
        assert_eq!(names(&["Alice", "Bob", "Carol"]), "Alice, Bob, and 1 other");
        assert_eq!(
            names(&["Alice", "Bob", "Carol", "Dave"]),
            "Alice, Bob, and 2 others"
        );
    }

    #[test]
    fn a_song_the_library_does_not_know_yet_plays_as_the_share_tells_of_it() {
        let detail = songs(&["Salt Radio", "Fen Lights"]);
        let mut all = ready(&detail, false);
        all.tracks[1].song_id = Some("  ".into());
        let tracks = all.plain(CoverArtMode::Desktop);
        let [track] = &tracks[..] else {
            panic!("one song has no file: {tracks:?}")
        };
        assert_eq!(
            (track.id.as_str(), track.title.as_str()),
            ("song of Salt Radio", "Salt Radio")
        );
        assert_eq!(track.cover_art_id.as_deref(), Some("cover"));
        assert_eq!(track.duration_secs, Some(181));
    }
}
