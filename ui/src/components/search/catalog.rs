//! What Search shows of the catalog: its headings and one row for songs and albums. Everything on it
//! but the action slot only opens something. The slot alone downloads.

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use super::FolderCheck;
use crate::components::song_rows::SONG_ROW;
use crate::components::track_row::{TrackIndex, ROW_BUTTON};
use crate::{
    use_press_place, IconChevronLeft, IconChevronRight, IconCloudPlay, IconDisc3,
    IconDownload, IconLoader, IconMusic, IconPlay, IconRefreshCw, IconSlidersHorizontal,
    StudioMenuButton,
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
pub fn CatalogSubheading(#[props(into)] title: String, children: Element) -> Element {
    rsx! {
        div { class: "flex items-center justify-between gap-[12px] h-[44px]",
            h3 { class: "shrink-0 text-[14px] leading-[20px] font-semibold text-beet-text-primary", "{title}" }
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
                span { role: "status", class: "text-[13px] leading-[18px] text-right text-beet-text-tertiary",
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
    /// It is in the library now.
    Ready,
}

impl CatalogSlot {
    fn label(&self, kind: CatalogKind, title: &str, t: Translator) -> String {
        match (self, kind) {
            (Self::Get, CatalogKind::Song) => t.search_download_play_song(title),
            (Self::Get, CatalogKind::Album) => t.search_download_named(title),
            (Self::Getting { percent }, _) => match percent {
                Some(percent) => format!("{}, {percent}%", t.search_downloading_named(title)),
                None => t.search_downloading_named(title),
            },
            (Self::Choose, _) => format!("{}: {title}", t.search_pick_a_source()),
            (Self::Failed, _) => format!("{}: {title}", t.modal_retry()),
            (Self::Ready, _) => t.player_play_track_aria(title),
        }
    }

    /// Takes the place of the artist.
    fn note(&self, t: Translator) -> Option<(String, Option<&'static str>)> {
        match self {
            Self::Get | Self::Ready => None,
            Self::Getting { .. } => Some((t.search_desktop_downloading().to_string(), None)),
            Self::Choose => Some((t.search_pick_a_source().to_string(), None)),
            Self::Failed => Some((t.search_download_failed().to_string(), Some(t.modal_retry()))),
        }
    }
}

/// The only place that downloads. It stays where it is while what it does changes.
#[component]
fn CatalogSlotButton(
    kind: CatalogKind,
    #[props(into)] title: String,
    slot: CatalogSlot,
    /// There is a folder to download to.
    can_download: bool,
    on_press: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut place = use_press_place();
    let getting = matches!(slot, CatalogSlot::Getting { .. });
    // Nothing starts without a folder, but what is in the library plays.
    let waits = getting || (!can_download && slot != CatalogSlot::Ready);
    let tone = match slot {
        CatalogSlot::Failed | CatalogSlot::Choose => "text-beet-gold",
        _ => "text-beet-leaf-text",
    };
    let label = slot.label(kind, &title, t);

    rsx! {
        button {
            r#type: "button",
            aria_label: "{label}",
            title: "{label}",
            aria_disabled: waits,
            aria_busy: getting,
            class: "shrink-0 w-[44px] h-[44px] rounded-[8px] inline-flex items-center justify-center hover:bg-beet-surface-high transition-colors cursor-pointer aria-disabled:cursor-default aria-disabled:hover:bg-transparent {tone}",
            class: if waits && !getting { "opacity-40" },
            onclick: move |_| {
                // Play may come under the finger that pressed the cloud a second time.
                if place.press() && !waits {
                    on_press.call(());
                }
            },
            match &slot {
                CatalogSlot::Get if kind == CatalogKind::Song => rsx! { IconCloudPlay { size: 22 } },
                CatalogSlot::Get => rsx! { IconDownload { size: 22 } },
                CatalogSlot::Getting { percent: Some(percent) } => rsx! {
                    span { class: "tabular-nums-mono text-[12px]", "{percent}%" }
                },
                CatalogSlot::Getting { percent: None } => rsx! { IconLoader { size: 18 } },
                CatalogSlot::Choose => rsx! { IconSlidersHorizontal { size: 22 } },
                CatalogSlot::Failed => rsx! { IconRefreshCw { size: 22 } },
                CatalogSlot::Ready => rsx! { IconPlay { size: 22, filled: true } },
            }
        }
    }
}

/// What the slot is doing, in the place of the artist.
#[component]
fn SlotNote(slot: CatalogSlot, reason: Option<String>) -> Element {
    let t = use_i18n();
    let getting = matches!(slot, CatalogSlot::Getting { .. });
    let Some((note, more)) = slot.note(t) else {
        return rsx! {};
    };
    rsx! {
        // What does not fit beside the words goes away whole.
        p {
            role: "status",
            title: reason,
            class: "flex flex-wrap h-[18px] overflow-hidden text-[13px] leading-[18px]",
            class: if getting { "text-beet-leaf-text" } else { "text-beet-gold" },
            span { class: "whitespace-nowrap", "{note}" }
            if let Some(more) = more {
                span { class: "whitespace-nowrap", aria_hidden: "true", "\u{a0}· {more}" }
            }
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
    #[props(default)] slot: CatalogSlot,
    /// Why it went wrong, as a tooltip over what the row says about it.
    #[props(default)]
    reason: Option<String>,
    /// There is a folder to download to.
    can_download: bool,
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
    let mut failed_cover = use_signal(|| None::<String>);
    let cover = cover_url
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty() && failed_cover.read().as_ref() != Some(url));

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
                    class: "relative w-[44px] h-[44px] shrink-0 rounded-[6px] overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center text-beet-text-disabled cursor-pointer",
                    onclick: move |_| {
                        if let Some(open) = on_open {
                            open.call(());
                        }
                    },
                    if let Some(url) = cover {
                        img {
                            key: "{url}",
                            src: "{url}",
                            alt: "",
                            loading: "lazy",
                            class: "w-full h-full object-cover",
                            onerror: move |_| failed_cover.set(Some(url.clone())),
                        }
                    } else if kind == CatalogKind::Album {
                        IconDisc3 { size: 18 }
                    } else {
                        IconMusic { size: 18 }
                    }
                }
            }
            div { class: "flex-1 min-w-0",
                // A long title is whole on a phone and has a tooltip where it is one line.
                if let Some(open) = on_open {
                    button {
                        r#type: "button",
                        title: "{title}",
                        onmounted: move |evt: MountedEvent| async move {
                            if returned {
                                let _ = evt.set_focus(true).await;
                            }
                        },
                        class: "{TITLE} cursor-pointer hover:text-beet-leaf-text transition-colors",
                        onclick: move |_| open.call(()),
                        "{title}"
                    }
                } else {
                    p { title: "{title}", class: TITLE, "{title}" }
                }
                if slot.note(t).is_some() {
                    SlotNote { slot: slot.clone(), reason }
                } else {
                    div { class: "flex items-center min-w-0 text-[13px] leading-[18px] text-beet-text-secondary",
                        if let Some(open) = on_artist {
                            button {
                                r#type: "button",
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
            if let Some(length) = length {
                span { class: "hidden sm:block shrink-0 text-right tabular-nums-mono text-[12px] text-beet-text-tertiary",
                    "{length}"
                }
            }
            div { class: "shrink-0 flex items-center -ml-[4px] sm:ml-0",
                CatalogSlotButton { kind, title: title.clone(), slot: slot.clone(), can_download, on_press: on_slot }
                StudioMenuButton {
                    label: t.search_more_options_for(&title),
                    class: "{ROW_BUTTON} pointer-coarse:w-[44px] pointer-coarse:h-[44px] -mr-[10px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high",
                    size: 16,
                    title: title.clone(),
                    subtitle: artist.clone(),
                    {children}
                }
            }
            if let CatalogSlot::Getting { percent } = slot {
                div {
                    aria_hidden: "true",
                    class: "absolute bottom-0 inset-x-[9px] md:inset-x-[12px] h-[2px] rounded-full overflow-hidden",
                    if let Some(percent) = percent {
                        div {
                            class: "h-full bg-gradient-to-r from-beet-accent-solid to-beet-leaf-solid transition-[width] duration-300 motion-reduce:transition-none",
                            style: "width: {percent.min(100)}%",
                        }
                    } else {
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
    #[props(default)] slot: CatalogSlot,
    #[props(default)] reason: Option<String>,
    can_download: bool,
    on_slot: EventHandler<()>,
    #[props(default)] on_artist: Option<EventHandler<()>>,
    /// The entries behind the dots.
    children: Element,
) -> Element {
    let t = use_i18n();
    let mut failed_cover = use_signal(|| None::<String>);
    let cover = cover_url
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty() && failed_cover.read().as_ref() != Some(url));
    let artist_line = "block max-w-full text-left text-[14px] leading-[20px] text-beet-text-secondary [overflow-wrap:anywhere]";

    rsx! {
        header { class: "flex items-center gap-[12px] sm:gap-[16px]",
            div {
                aria_hidden: "true",
                class: "w-[64px] h-[64px] sm:w-[96px] sm:h-[96px] shrink-0 rounded-[8px] overflow-hidden bg-beet-surface border border-beet-border-subtle flex items-center justify-center text-beet-text-disabled",
                if let Some(url) = cover {
                    img {
                        key: "{url}",
                        src: "{url}",
                        alt: "",
                        class: "w-full h-full object-cover",
                        onerror: move |_| failed_cover.set(Some(url.clone())),
                    }
                } else if kind == CatalogKind::Album {
                    IconDisc3 { size: 28 }
                } else {
                    IconMusic { size: 28 }
                }
            }
            div { class: "flex-1 min-w-0",
                h2 { class: "text-[18px] leading-[24px] sm:text-[20px] sm:leading-[28px] font-semibold text-beet-text-primary [overflow-wrap:anywhere]",
                    "{title}"
                }
                if let Some(open) = on_artist {
                    button {
                        r#type: "button",
                        class: "{artist_line} hover:text-beet-text-primary hover:underline cursor-pointer",
                        onclick: move |_| open.call(()),
                        "{artist}"
                    }
                } else {
                    p { class: "{artist_line}", "{artist}" }
                }
                if slot.note(t).is_some() {
                    SlotNote { slot: slot.clone(), reason }
                } else if let Some(facts) = facts {
                    p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{facts}" }
                }
            }
            div { class: "shrink-0 flex items-center -ml-[4px] sm:ml-0",
                CatalogSlotButton { kind, title: title.clone(), slot, can_download, on_press: on_slot }
                StudioMenuButton {
                    label: t.search_more_options_for(&title),
                    class: "{ROW_BUTTON} pointer-coarse:w-[44px] pointer-coarse:h-[44px] -mr-[10px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high",
                    size: 16,
                    title,
                    subtitle: artist,
                    {children}
                }
            }
        }
    }
}

/// Leads back from what was opened on Search. It gets the focus, which also brings the head of a
/// page into view that was opened from far down a list.
#[component]
pub fn SearchBack(
    #[props(into)] label: String,
    /// The label and where it leads, when the label only says what is open.
    #[props(default, into)]
    name: Option<String>,
    on_back: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            aria_label: name,
            class: "inline-flex items-center gap-[4px] max-w-full h-[44px] -ml-[5px] pr-[8px] rounded-[8px] text-[14px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
            onmounted: move |evt: MountedEvent| async move {
                let _ = evt.set_focus(true).await;
            },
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
    use crate::components::simple::{click, Buttons};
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
            }
        });
        let buttons = Buttons::of(&mut dom);
        click(&mut dom, buttons.named("Downloading Tidal Memory, 42%"));
        click(&mut dom, buttons.named(GET));
        assert_eq!(DONE.take(), [""; 0]);
        click(&mut dom, buttons.named("Play Tidal Memory"));
        assert_eq!(DONE.take(), ["slot"], "what is in the library plays without a folder");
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
    fn progress_and_failure_stand_in_places_the_row_already_has() {
        let running = html(CatalogKind::Song, CatalogSlot::Getting { percent: Some(42) });
        assert!(running.contains(">42%<") && running.contains("Downloading…"), "{running}");
        assert!(running.contains("width: 42%") && !running.contains("Static Harbor"));
        let failed = html(CatalogKind::Song, CatalogSlot::Failed);
        assert!(failed.contains("Couldn’t download") && failed.contains("· Retry"), "{failed}");
        let idle = html(CatalogKind::Song, CatalogSlot::Get);
        for html in [&running, &failed, &idle] {
            assert!(html.contains(SONG_ROW), "one size: {html}");
            assert_eq!(html.matches("shrink-0 w-[44px] h-[44px] rounded-[8px] inline-flex").count(), 1);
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
    fn the_row_that_leads_back_says_so_after_what_it_shows() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                SearchBack { label: "Direct search", name: "Direct search, back to search", on_back: |()| done("back") }
            }
        });
        let back = Buttons::of(&mut dom).named("Direct search, back to search");
        click(&mut dom, back);
        assert_eq!(DONE.take(), ["back"]);
        assert!(dioxus_ssr::render(&dom).contains(">Direct search<"));
    }

    #[test]
    fn the_menu_of_a_row_opens_without_doing_anything() {
        let mut dom = VirtualDom::new(|| row(CatalogKind::Song, CatalogSlot::Get, true));
        let dots = Buttons::of(&mut dom).named(DOTS);
        click(&mut dom, dots);
        assert!(dioxus_ssr::render(&dom).contains("entries"));
        assert_eq!(DONE.take(), [""; 0]);
    }
}
