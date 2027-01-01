//! What Search shows of the catalog: its headings and one row for songs and albums. Everything on it
//! but the action slot only opens something. The slot alone downloads.

use dioxus::prelude::*;
use shared::freshness::Freshness;
use soulbeet_i18n::{use_i18n, Translator};

use super::artwork::CatalogArt;
use super::{FolderCheck, CATALOG_PAGE_TITLE_ID};
use crate::components::play::{PlayWord, PLAY_PILL, SOLID};
use crate::components::song_rows::SONG_ROW;
use crate::components::track_row::{TrackIndex, ROW_BUTTON};
use crate::{
    try_use_player, use_freshness, use_press_place, DiscSize, IconActivity,
    IconChevronLeft, IconChevronRight, IconCloudPlay, IconDownload, IconLoader, IconRefreshCw,
    IconSlidersHorizontal, InPlayer, PlayDisc, StudioMenuButton,
};

/// The name of a part of the results, with what belongs to it in small letters.
#[component]
pub fn SearchHeading(
    #[props(into)] title: String,
    /// With it the heading can take the focus.
    #[props(default, into)]
    id: Option<String>,
    #[props(default, into)] note: Option<String>,
) -> Element {
    rsx! {
        div { class: "flex flex-wrap items-baseline gap-x-[8px]",
            h2 {
                tabindex: id.is_some().then_some("-1"),
                id,
                class: "outline-none text-[16px] leading-[24px] font-semibold text-beet-text-primary",
                "{title}"
            }
            span { class: "text-[13px] leading-[18px] text-beet-text-tertiary", {note} }
        }
    }
}

/// `Tracks` or `Albums` over rows of the catalog.
#[component]
pub fn CatalogSubheading(
    #[props(into)] title: String,
    /// For what is described by it. With it the heading can take the focus.
    #[props(default, into)]
    id: Option<String>,
    children: Element,
) -> Element {
    rsx! {
        div { class: "flex items-center justify-between gap-[12px] h-[44px]",
            h3 {
                id: id.clone(),
                tabindex: id.is_some().then_some("-1"),
                class: "shrink-0 outline-none text-[14px] leading-[20px] font-semibold text-beet-text-primary",
                "{title}"
            }
            {children}
        }
    }
}

/// Says what the cloud of the songs does, or why nothing can be downloaded.
#[component]
pub fn CatalogLegend(
    folder: FolderCheck,
    /// Over songs. The arrow of the albums needs no words.
    #[props(default = true)]
    songs: bool,
    on_check: EventHandler<()>,
    on_open_settings: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let link = |why: &'static str, help: &'static str, pick: EventHandler<()>| {
        rsx! {
            button {
                r#type: "button",
                class: "group min-w-0 min-h-[44px] flex flex-col items-end justify-center text-[13px] leading-[18px] text-right cursor-pointer",
                onclick: move |_| pick.call(()),
                span { class: "text-beet-text-secondary", "{why}" }
                span { class: "font-semibold text-beet-leaf-text group-hover:underline", "{help}" }
            }
        }
    };
    rsx! {
        match folder {
            FolderCheck::Ready if !songs => rsx! {},
            FolderCheck::Ready => rsx! {
                span { class: "min-w-0 inline-flex items-center gap-[6px] text-[13px] leading-[18px] text-right text-beet-text-secondary",
                    IconCloudPlay { size: 16, class: "text-beet-leaf-text".to_string() }
                    span { class: "min-w-0", "{t.search_download_play()}" }
                }
            },
            FolderCheck::Checking => rsx! {
                span { class: "text-[13px] leading-[18px] text-right text-beet-text-tertiary",
                    "{t.search_checking_folder()}"
                }
            },
            FolderCheck::Unknown => link(t.search_folder_unknown_short(), t.modal_try_again(), on_check),
            FolderCheck::Missing => {
                link(t.search_folder_missing_short(), t.search_open_settings(), on_open_settings)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogKind {
    Song,
    Album,
}

/// What stands in the action slot of a row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CatalogSlot {
    #[default]
    Get,
    Getting {
        percent: Option<u8>,
    },
    /// Several sources were found and none is clearly the right one.
    Choose,
    Failed,
    /// Downloaded, and Transfers says what is left to do. Another download would bring it twice.
    InTransfers {
        needs_attention: bool,
    },
    /// It is in the library now.
    Ready,
}

impl CatalogSlot {
    /// `is_old` while the list of transfers is not up to date: nobody knows how far it is by now.
    fn label(&self, kind: CatalogKind, title: &str, is_old: bool, t: Translator) -> String {
        match (self, kind) {
            (Self::Get, CatalogKind::Song) => t.search_download_play_song(title),
            (Self::Get, CatalogKind::Album) => t.search_download_named(title),
            (Self::Getting { percent }, _) => match percent.filter(|_| !is_old) {
                Some(percent) => t.search_downloading_named_percent(title, percent),
                None => t.search_downloading_named(title),
            },
            (Self::Choose, _) => t.search_choose_source_named(title),
            (Self::Failed, _) => t.search_retry_named(title),
            (Self::InTransfers { .. }, _) => format!("{}: {title}", t.search_view_transfer()),
            (Self::Ready, _) => t.player_play_track_aria(title),
        }
    }

    /// Takes the place of the artist.
    fn note(&self, is_old: bool, t: Translator) -> Option<(String, Option<&'static str>)> {
        match self {
            Self::Get | Self::Ready => None,
            Self::Getting { percent } if is_old => {
                percent.map(|percent| (t.downloads_last_update(percent), None))
            }
            Self::Getting { .. } => Some((t.search_desktop_downloading().to_string(), None)),
            Self::Choose => Some((t.search_pick_a_source().to_string(), None)),
            Self::Failed => Some((t.search_download_failed().to_string(), Some(t.modal_retry()))),
            Self::InTransfers { needs_attention: true } => {
                Some((t.activity_badge_attention().to_string(), None))
            }
            Self::InTransfers { needs_attention: false } => {
                Some((t.downloads_state_imported().to_string(), None))
            }
        }
    }
}

fn use_is_list_old() -> bool {
    use_freshness() == Freshness::Stale
}

/// The only place that downloads. It stays where it is while what it does changes.
#[component]
fn CatalogSlotButton(
    kind: CatalogKind,
    #[props(into)] title: String,
    slot: CatalogSlot,
    now: InPlayer,
    /// The main button of a page, not one of many in a list.
    #[props(default)]
    main: bool,
    /// There is a folder to download to.
    can_download: bool,
    on_press: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let player = try_use_player();
    let mut place = use_press_place();
    let ready = slot == CatalogSlot::Ready;
    let now = if ready && !main { now } else { InPlayer::No };
    let getting = matches!(slot, CatalogSlot::Getting { .. });
    // Nothing starts without a folder, but what is here plays or leads to Transfers.
    let is_here = matches!(slot, CatalogSlot::Ready | CatalogSlot::InTransfers { .. });
    let waits = getting || (!can_download && !is_here);
    let is_old = use_is_list_old();
    let tone = match slot {
        CatalogSlot::Failed | CatalogSlot::Choose | CatalogSlot::InTransfers { .. } => {
            "text-beet-gold"
        }
        CatalogSlot::Getting { .. } if is_old => "text-beet-text-secondary",
        _ => "text-beet-leaf-text",
    };
    let label = if now.pauses() { t.mix_card_pause_aria(&title) } else { slot.label(kind, &title, is_old, t) };

    rsx! {
        button {
            r#type: "button",
            aria_label: "{label}",
            title: "{label}",
            aria_disabled: waits,
            aria_busy: getting,
            class: "shrink-0 h-[44px] inline-flex items-center justify-center transition-colors cursor-pointer aria-disabled:cursor-default {tone}",
            class: if ready { "group/play min-w-[44px] rounded-full" } else { "w-[44px] rounded-[8px] hover:bg-beet-surface-high aria-disabled:hover:bg-transparent" },
            class: if waits && !getting { "opacity-40" },
            onclick: move |_| {
                // Play may come under the finger that pressed the cloud a second time.
                if place.press() && !waits {
                    now.press(player, || on_press.call(()));
                }
            },
            match &slot {
                CatalogSlot::Get if kind == CatalogKind::Song => rsx! { IconCloudPlay { size: 22 } },
                CatalogSlot::Get => rsx! { IconDownload { size: 22 } },
                CatalogSlot::Getting { percent: Some(percent) } => rsx! {
                    span { class: "tabular-nums-mono text-[12px]", "{percent}%" }
                },
                CatalogSlot::Getting { percent: None } => rsx! { IconLoader { size: 18, still: is_old } },
                CatalogSlot::Choose => rsx! { IconSlidersHorizontal { size: 22 } },
                CatalogSlot::Failed => rsx! { IconRefreshCw { size: 22 } },
                CatalogSlot::InTransfers { .. } => rsx! { IconActivity { size: 22 } },
                // On a phone the words would take the room of the title.
                CatalogSlot::Ready if main => rsx! {
                    PlayDisc { size: DiscSize::Bar, class: "sm:hidden" }
                    span { class: "max-sm:hidden {PLAY_PILL} {SOLID} group-hover/play:brightness-105",
                        PlayWord { word: t.player_play() }
                    }
                },
                CatalogSlot::Ready => rsx! {
                    PlayDisc { state: now.into() }
                },
            }
        }
    }
}

/// What the slot is doing, in the place of the artist.
#[component]
fn SlotNote(slot: CatalogSlot, can_download: bool) -> Element {
    let t = use_i18n();
    let is_old = use_is_list_old();
    let Some((note, more)) = slot.note(is_old, t) else {
        return rsx! {};
    };
    let tone = match slot {
        CatalogSlot::Getting { .. } if is_old => "text-beet-text-secondary",
        CatalogSlot::Getting { .. } => "text-beet-leaf-text",
        _ => "text-beet-gold",
    };
    rsx! {
        // What does not fit beside the words goes away whole.
        p {
            class: "flex flex-wrap h-[18px] overflow-hidden text-[13px] leading-[18px] {tone}",
            span { class: "whitespace-nowrap", "{note}" }
            // Without a folder nothing can be tried again.
            if let Some(more) = more.filter(|_| can_download) {
                span { class: "whitespace-nowrap", aria_hidden: "true", "\u{a0}· {more}" }
            }
        }
    }
}

/// The dots of a song or an album. The menu says what it acts on, and why it did not come.
#[component]
fn CatalogMenu(
    title: String,
    artist: String,
    reason: Option<String>,
    children: Element,
) -> Element {
    let t = use_i18n();
    rsx! {
        StudioMenuButton {
            label: t.search_more_options_for(&title),
            class: "{ROW_BUTTON} pointer-coarse:w-[44px] pointer-coarse:h-[44px] -mr-[10px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high",
            size: 16,
            title: title.clone(),
            subtitle: artist.clone(),
            header: rsx! {
                // The sheet has its own head with the same words.
                div { class: "group-data-[form=sheet]/menu:hidden w-0 min-w-full px-[10px] pt-[6px] pb-[8px] mb-[6px] border-b border-beet-border-default",
                    p { class: "text-[14px] leading-[20px] font-semibold text-beet-text-primary truncate", "{title}" }
                    p { class: "text-[12px] leading-[17px] text-beet-text-secondary line-clamp-2", "{artist}" }
                }
                if let Some(reason) = reason {
                    p { class: "w-0 min-w-full px-[10px] pt-[2px] pb-[8px] text-[13px] leading-[18px] text-beet-gold [overflow-wrap:anywhere]",
                        "{reason}"
                    }
                }
            },
            {children}
        }
    }
}

const TITLE: &str = "block max-w-full text-left text-[15px] leading-[20px] font-semibold text-beet-text-primary [overflow-wrap:anywhere] sm:truncate";

/// A song or an album that is not in the library.
#[component]
pub fn CatalogRow(
    kind: CatalogKind,
    #[props(into)] title: String,
    #[props(into)] artist: String,
    #[props(default)] cover_url: Option<String>,
    /// Stands in the place of the cover, on the page of an album.
    #[props(default)]
    number: Option<u32>,
    /// What tells two recordings with one name apart, or the year of an album.
    #[props(default)]
    detail: Option<String>,
    /// Shown where the page is wide.
    #[props(default)]
    album: Option<String>,
    #[props(default)] length: Option<String>,
    /// Stands in the place of the artist, on the page of the artist.
    #[props(default)]
    facts: Option<String>,
    #[props(default)] slot: CatalogSlot,
    /// What the library has of it, in the player.
    #[props(default)]
    now: InPlayer,
    /// Why it went wrong. The menu says it.
    #[props(default)]
    reason: Option<String>,
    /// There is a folder to download to.
    can_download: bool,
    /// Plays a piece of it, beside the slot.
    #[props(default)]
    clip: Option<Element>,
    /// Stands in the place of the artist for as long as it is given.
    #[props(default)]
    notice: Option<String>,
    /// The listener comes back from what this row had opened, so the page is where it was.
    #[props(default)]
    returned: bool,
    /// Cover and title. Never downloads.
    #[props(default)]
    on_open: Option<EventHandler<()>>,
    /// The slot, for whatever stands in it.
    on_slot: EventHandler<()>,
    #[props(default)] on_artist: Option<EventHandler<()>>,
    #[props(default)] on_album: Option<EventHandler<()>>,
    /// The entries behind the dots.
    children: Element,
) -> Element {
    let t = use_i18n();
    let is_old = use_is_list_old();

    rsx! {
        div {
            role: "listitem",
            class: "group relative {SONG_ROW} border-transparent hover:bg-beet-surface-low transition-colors duration-150",
            if let Some(number) = number {
                TrackIndex { number, on_margin: true }
            } else {
                button {
                    r#type: "button",
                    tabindex: "-1",
                    aria_hidden: "true",
                    class: "relative w-[44px] h-[44px] shrink-0 rounded-[6px] overflow-hidden cursor-pointer",
                    onclick: move |_| {
                        if let Some(open) = on_open {
                            open.call(());
                        }
                    },
                    CatalogArt { url: cover_url }
                }
            }
            div { class: "flex-1 min-w-0",
                // A long title is whole on a phone and has a tooltip where it is one line.
                if let Some(open) = on_open {
                    button {
                        r#type: "button",
                        title: "{title}",
                        onmounted: move |evt: MountedEvent| focus_if(returned, evt),
                        class: "{TITLE} cursor-pointer hover:text-beet-leaf-text transition-colors",
                        onclick: move |_| open.call(()),
                        "{title}"
                    }
                } else {
                    p { title: "{title}", class: TITLE, "{title}" }
                }
                div { class: "relative",
                    // What stands there keeps its height, and what it leads to is out of reach.
                    div { class: if notice.is_some() { "invisible" },
                        if slot.note(is_old, t).is_some() {
                            SlotNote { slot: slot.clone(), can_download }
                        } else if let Some(facts) = facts {
                            p { class: "text-[13px] leading-[18px] text-beet-text-secondary truncate", "{facts}" }
                        } else {
                            div { class: "flex items-center min-w-0 text-[13px] leading-[18px] text-beet-text-secondary",
                                if let Some(open) = on_artist {
                                    button {
                                        r#type: "button",
                                        onmounted: move |evt: MountedEvent| focus_if(returned && on_open.is_none(), evt),
                                        class: "min-w-0 truncate text-left hover:text-beet-text-primary hover:underline cursor-pointer",
                                        onclick: move |_| open.call(()),
                                        "{artist}"
                                    }
                                } else {
                                    span { class: "min-w-0 truncate", "{artist}" }
                                }
                                if let Some(detail) = detail {
                                    span { class: "shrink-0 max-w-[50%] truncate whitespace-pre", " · {detail}" }
                                }
                                if let Some(album) = album {
                                    span { class: "hidden sm:inline shrink-0 whitespace-pre text-beet-text-tertiary", " · " }
                                    if let Some(open) = on_album {
                                        button {
                                            r#type: "button",
                                            class: "hidden sm:block min-w-0 truncate text-left text-beet-text-tertiary hover:text-beet-text-primary hover:underline cursor-pointer",
                                            onclick: move |_| open.call(()),
                                            "{album}"
                                        }
                                    } else {
                                        span { class: "hidden sm:block min-w-0 truncate text-beet-text-tertiary", "{album}" }
                                    }
                                }
                            }
                        }
                    }
                    // The button says it to a screen reader.
                    if let Some(notice) = &notice {
                        p {
                            aria_hidden: "true",
                            class: "absolute inset-x-0 top-0 text-[13px] leading-[18px] text-beet-text-secondary truncate",
                            "{notice}"
                        }
                    }
                }
            }
            if let Some(length) = length {
                span { class: "hidden sm:block shrink-0 text-right tabular-nums-mono text-[12px] text-beet-text-tertiary",
                    "{length}"
                }
            }
            div { class: "shrink-0 flex items-center -ml-[4px] sm:ml-0",
                {clip}
                CatalogSlotButton { kind, title: title.clone(), slot: slot.clone(), now, can_download, on_press: on_slot }
                CatalogMenu { title: title.clone(), artist: artist.clone(), reason, {children} }
            }
            if let CatalogSlot::Getting { percent } = slot {
                div {
                    aria_hidden: "true",
                    class: "absolute bottom-0 inset-x-[9px] md:inset-x-[12px] h-[2px] rounded-full overflow-hidden",
                    if let Some(percent) = percent {
                        div {
                            class: "h-full transition-[width] duration-300 motion-reduce:transition-none",
                            class: if is_old { "bg-beet-text-tertiary" } else { "bg-gradient-to-r from-beet-accent-solid to-beet-leaf-solid" },
                            style: "width: {percent.min(100)}%",
                        }
                    } else if !is_old {
                        div { class: "beet-seam-light" }
                    }
                }
            }
        }
    }
}

/// Head of the page of an album or a song. Looking at it downloads nothing either.
#[component]
pub fn CatalogDetailHead(
    kind: CatalogKind,
    #[props(into)] title: String,
    #[props(into)] artist: String,
    #[props(default)] cover_url: Option<String>,
    /// Year, kind of release and number of songs.
    #[props(default)]
    facts: Option<String>,
    /// What tells this edition of the album from the others.
    #[props(default)]
    edition: Option<String>,
    #[props(default)] slot: CatalogSlot,
    /// Why it went wrong.
    #[props(default)]
    reason: Option<String>,
    can_download: bool,
    /// The listener comes back from the page of the artist.
    #[props(default)]
    returned: bool,
    on_slot: EventHandler<()>,
    #[props(default)] on_artist: Option<EventHandler<()>>,
    /// The entries behind the dots.
    children: Element,
) -> Element {
    let t = use_i18n();
    let is_old = use_is_list_old();
    let artist_line = "block max-w-full text-left text-[14px] leading-[20px] text-beet-text-secondary [overflow-wrap:anywhere]";

    rsx! {
        header { class: "flex items-center gap-[12px] sm:gap-[16px]",
            div { class: "relative w-[64px] h-[64px] sm:w-[96px] sm:h-[96px] shrink-0 rounded-[8px] overflow-hidden",
                CatalogArt { url: cover_url }
            }
            div { class: "flex-1 min-w-0",
                h2 {
                    id: CATALOG_PAGE_TITLE_ID,
                    tabindex: "-1",
                    class: "outline-none text-[18px] leading-[24px] sm:text-[20px] sm:leading-[28px] font-semibold text-beet-text-primary [overflow-wrap:anywhere]",
                    "{title}"
                }
                if let Some(open) = on_artist {
                    button {
                        r#type: "button",
                        onmounted: move |evt: MountedEvent| focus_if(returned, evt),
                        class: "{artist_line} hover:text-beet-text-primary hover:underline cursor-pointer",
                        onclick: move |_| open.call(()),
                        "{artist}"
                    }
                } else {
                    p { class: "{artist_line}", "{artist}" }
                }
                if slot.note(is_old, t).is_some() {
                    SlotNote { slot: slot.clone(), can_download }
                    if let Some(reason) = reason.clone() {
                        p { class: "text-[13px] leading-[18px] text-beet-text-secondary [overflow-wrap:anywhere]",
                            "{reason}"
                        }
                    }
                } else if let Some(facts) = facts {
                    p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{facts}" }
                }
                if let Some(edition) = edition {
                    p { class: "text-[13px] leading-[18px] text-beet-text-tertiary [overflow-wrap:anywhere]",
                        "{edition}"
                    }
                }
            }
            div { class: "shrink-0 flex items-center -ml-[4px] sm:ml-0",
                CatalogSlotButton { kind, title: title.clone(), slot, now: InPlayer::No, main: true, can_download, on_press: on_slot }
                CatalogMenu { title, artist, reason, {children} }
            }
        }
    }
}

/// Gives the focus back to what opened a page, once that page was left.
pub async fn focus_if(returned: bool, evt: MountedEvent) {
    if returned {
        let _ = evt.set_focus(true).await;
    }
}

/// Leads back from what was opened on Search. It gets the focus, which also brings the head of a
/// page into view that was opened from far down a list.
#[component]
pub fn SearchBack(
    #[props(into)] label: String,
    /// The listener comes back to this page, and what they had opened gets the focus.
    #[props(default)]
    returning: bool,
    on_back: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center gap-[4px] max-w-full h-[44px] -ml-[5px] pr-[8px] rounded-[8px] text-[14px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
            onmounted: move |evt: MountedEvent| focus_if(!returning, evt),
            onclick: move |_| on_back.call(()),
            IconChevronLeft { size: 20 }
            span { class: "min-w-0 truncate", "{label}" }
        }
    }
}

/// Leads to the larger catalog, under the results of the first.
#[component]
pub fn SearchMusicBrainz(on_search: EventHandler<()>) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center gap-[4px] h-[44px] text-[14px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
            onclick: move |_| on_search.call(()),
            "{t.search_musicbrainz()}"
            IconChevronRight { size: 16 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::downloads::list_that_is::{becomes, use_list_that_is};
    use crate::components::simple::{click, Buttons};
    use crate::components::track_row::TrackRow;
    use std::cell::RefCell;

    thread_local! {
        static DONE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    fn done(what: &'static str) {
        DONE.with_borrow_mut(|done| done.push(what));
    }

    fn row(kind: CatalogKind, slot: CatalogSlot, can_download: bool) -> Element {
        rsx! {
            CatalogRow {
                kind,
                title: "Tidal Memory",
                artist: "Static Harbor",
                album: "Driftwood Codes".to_string(),
                slot,
                can_download,
                on_open: move |()| done("open"),
                on_slot: move |()| done("slot"),
                on_artist: move |()| done("artist"),
                on_album: move |()| done("album"),
                "entries"
            }
        }
    }

    fn html(kind: CatalogKind, slot: CatalogSlot) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(kind, slot): (CatalogKind, CatalogSlot)| row(kind, slot, true),
            (kind, slot),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    const GET: &str = "Download and play Tidal Memory";
    const DOTS: &str = "More options for Tidal Memory";

    #[test]
    fn only_the_slot_of_a_row_downloads_and_a_double_tap_is_one_press() {
        let mut dom = VirtualDom::new(|| row(CatalogKind::Song, CatalogSlot::Get, true));
        let buttons = Buttons::of(&mut dom);
        for look in buttons.unnamed() {
            click(&mut dom, look);
        }
        click(&mut dom, buttons.named(DOTS));
        let mut looked = DONE.take();
        looked.sort_unstable();
        assert_eq!(looked, ["album", "artist", "open", "open"]);
        click(&mut dom, buttons.named(GET));
        click(&mut dom, buttons.named(GET));
        assert_eq!(DONE.take(), ["slot"]);
    }

    #[test]
    fn a_row_on_its_way_and_a_row_without_a_folder_take_no_press() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                {row(CatalogKind::Song, CatalogSlot::Getting { percent: Some(42) }, true)}
                {row(CatalogKind::Song, CatalogSlot::Get, false)}
                {row(CatalogKind::Song, CatalogSlot::Ready, false)}
                {row(CatalogKind::Song, CatalogSlot::InTransfers { needs_attention: true }, false)}
            }
        });
        let buttons = Buttons::of(&mut dom);
        click(&mut dom, buttons.named("Downloading Tidal Memory, 42%"));
        click(&mut dom, buttons.named(GET));
        assert_eq!(DONE.take(), [""; 0]);
        click(&mut dom, buttons.named("Play Tidal Memory"));
        assert_eq!(DONE.take(), ["slot"], "what is in the library plays without a folder");
        click(&mut dom, buttons.named("View transfer: Tidal Memory"));
        assert_eq!(DONE.take(), ["slot"], "what waits in Transfers is not downloaded again");
        assert!(dioxus_ssr::render(&dom).contains("Needs attention"));
    }

    #[test]
    fn what_is_known_of_an_old_list_is_told_as_that() {
        let mut dom = VirtualDom::new(|| {
            use_list_that_is(Freshness::Live);
            rsx! {
                {row(CatalogKind::Song, CatalogSlot::Getting { percent: Some(42) }, true)}
                {row(CatalogKind::Album, CatalogSlot::Getting { percent: None }, true)}
            }
        });
        dom.rebuild_in_place();
        let old = "Last update · 42%";
        let live = dioxus_ssr::render(&dom);
        assert!(live.contains("Tidal Memory, 42%") && live.contains("beet-seam-light"), "{live}");
        assert!(!live.contains(old));
        becomes(&mut dom, Freshness::Stale);
        let gone = dioxus_ssr::render(&dom);
        assert!(gone.contains(old) && gone.contains("42%</span>"), "{gone}");
        assert!(!gone.contains("Tidal Memory, 42%") && !gone.contains("beet-seam-light"), "{gone}");
        assert_eq!(gone.matches("aria-disabled=true").count(), 2, "{gone}");
        becomes(&mut dom, Freshness::Live);
        assert_eq!(dioxus_ssr::render(&dom), live);
    }

    #[test]
    fn the_symbols_keep_their_meaning() {
        let cloud = "M17.5 19H9a7";
        let arrow = "7 10 12 15 17 10";
        let song = html(CatalogKind::Song, CatalogSlot::Get);
        assert!(song.contains(cloud) && !song.contains(arrow), "{song}");
        assert!(song.contains("aria-label=\"Download and play Tidal Memory\""), "{song}");
        let album = html(CatalogKind::Album, CatalogSlot::Get);
        assert!(album.contains(arrow) && !album.contains(cloud), "{album}");
        assert!(album.contains("aria-label=\"Download Tidal Memory\""), "{album}");
        let ready = html(CatalogKind::Song, CatalogSlot::Ready);
        assert!(!ready.contains(cloud) && ready.contains("aria-label=\"Play Tidal Memory\""));
        assert!(ready.contains("Static Harbor"), "the artist is back: {ready}");
    }

    #[test]
    fn what_the_library_has_plays_from_one_look_all_over_search() {
        let drawn = |app: fn() -> Element| {
            let mut dom = VirtualDom::new(app);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let disc = drawn(|| rsx! { PlayDisc {} });
        let own = drawn(|| {
            rsx! {
                TrackRow { title: "Tidal Memory", artist: "Static Harbor", play_slot: true, on_play: |_| {} }
            }
        });
        let song = html(CatalogKind::Song, CatalogSlot::Ready);
        let album = html(CatalogKind::Album, CatalogSlot::Ready);
        for row in [&own, &song, &album] {
            assert_eq!(row.matches(&disc).count(), 1, "{row}");
            assert_eq!(row.matches("group/play ").count() + row.matches("group/play\"").count(), 1, "{row}");
        }
        assert!(!html(CatalogKind::Song, CatalogSlot::Get).contains(&disc));
        assert_eq!(own.matches("M6.43 4.7Q6.43 2.45").count(), 1, "none on the cover: {own}");
    }

    #[test]
    fn progress_and_failure_stand_in_places_the_row_already_has() {
        let running = html(CatalogKind::Song, CatalogSlot::Getting { percent: Some(42) });
        assert!(running.contains(">42%<") && running.contains("Downloading…"), "{running}");
        assert!(running.contains("width: 42%") && !running.contains("Static Harbor"));
        let failed = html(CatalogKind::Song, CatalogSlot::Failed);
        assert!(failed.contains("Couldn’t download") && failed.contains("· Retry"), "{failed}");
        assert!(failed.contains("aria-label=\"Retry Tidal Memory\""), "{failed}");
        let choose = html(CatalogKind::Song, CatalogSlot::Choose);
        assert!(choose.contains("aria-label=\"Choose a source for Tidal Memory\""), "{choose}");
        let idle = html(CatalogKind::Song, CatalogSlot::Get);
        for html in [&running, &failed, &idle] {
            assert!(html.contains(SONG_ROW), "one size: {html}");
            assert_eq!(html.matches("inline-flex items-center justify-center transition-colors cursor-pointer aria-disabled:cursor-default").count(), 1);
        }
    }

    #[test]
    fn the_folder_is_named_where_the_legend_stands() {
        let legend = |folder| {
            let mut dom = VirtualDom::new_with_props(
                |folder: FolderCheck| rsx! {
                    CatalogLegend { folder, on_check: |_| {}, on_open_settings: |_| {} }
                },
                folder,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        assert!(legend(FolderCheck::Ready).contains("Download &#38; play"));
        assert!(legend(FolderCheck::Checking).contains("Checking…"));
        let unknown = legend(FolderCheck::Unknown);
        assert!(unknown.contains("Music folder not checked") && unknown.contains("Try Again"));
        let missing = legend(FolderCheck::Missing);
        assert!(missing.contains("No music folder yet") && missing.contains("Open Settings"));
    }

    #[test]
    fn the_menu_of_a_row_opens_without_doing_anything_and_names_its_song() {
        let mut dom = VirtualDom::new(|| row(CatalogKind::Song, CatalogSlot::Get, true));
        let dots = Buttons::of(&mut dom).named(DOTS);
        let before = dioxus_ssr::render(&dom).matches("Tidal Memory</p>").count();
        click(&mut dom, dots);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("entries"));
        assert!(html.matches("Tidal Memory</p>").count() > before, "{html}");
        assert_eq!(DONE.take(), [""; 0]);
    }

    #[test]
    fn why_nothing_came_is_read_in_the_menu_and_on_the_page_without_pointing_at_it() {
        const WHY: &str = "The source went offline";
        let mut dom = VirtualDom::new(|| {
            rsx! {
                CatalogRow {
                    kind: CatalogKind::Song,
                    title: "Tidal Memory",
                    artist: "Static Harbor",
                    slot: CatalogSlot::Failed,
                    reason: WHY.to_string(),
                    can_download: true,
                    on_slot: |()| {},
                    "entries"
                }
            }
        });
        let dots = Buttons::of(&mut dom).named(DOTS);
        assert!(!dioxus_ssr::render(&dom).contains(WHY), "the row keeps its two words");
        click(&mut dom, dots);
        assert!(dioxus_ssr::render(&dom).contains(&format!(">{WHY}<")));
        let mut dom = VirtualDom::new(|| {
            rsx! {
                CatalogDetailHead {
                    kind: CatalogKind::Album,
                    title: "Driftwood Codes",
                    artist: "Static Harbor",
                    slot: CatalogSlot::Failed,
                    reason: WHY.to_string(),
                    can_download: true,
                    on_slot: |()| {},
                    "entries"
                }
            }
        });
        dom.rebuild_in_place();
        assert!(dioxus_ssr::render(&dom).contains(&format!(">{WHY}<")));
    }

    #[test]
    fn without_a_folder_a_lost_song_offers_no_retry() {
        let mut dom = VirtualDom::new(|| row(CatalogKind::Song, CatalogSlot::Failed, false));
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Couldn’t download") && !html.contains("· Retry"), "{html}");
    }
}
