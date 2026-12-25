//! "Your first songs": a title row that holds every state in the same places, one card, and the
//! other ways in one row each.

use super::hold::{GUIDE, GUIDE_TITLE};
use super::*;
use assistant::AssistantPanel;
use disk::DiskPanel;
use playlist_link::PlaylistLinkForm;

use crate::{
    use_freshness, use_i18n, ChangingWords, IconChevronRight, IconExternalLink, IconFolder, IconListMusic,
    IconLoader, IconSearch, IconSparkles, FOCUS_RING,
};

const WAY_HEADING: &str = "first-songs-way";
pub(super) const WAY_HEADING_TEXT: &str = "text-[18px] leading-[24px] font-semibold tracking-[-0.02em] outline-none @min-[600px]:text-[20px] @min-[600px]:leading-[26px]";

/// Where the guide stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuidePlace {
    #[default]
    Website,
    /// The desktop app. A folder import and an assistant are set up on the website, so their rows
    /// open it.
    DesktopApp,
}

/// A way to get first songs that takes the place of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartingWay {
    #[default]
    Playlist,
    Search,
    Disk,
    Assistant,
}

/// The listener's own music folder, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GuideFolder {
    #[default]
    Unknown,
    Missing,
    Set(String),
}

/// What is on its way into the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arriving {
    pub songs: usize,
    pub folder: bool,
}

/// The page of Settings that mends what stands in the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideSettings {
    Account,
    Library,
    System,
}

#[component]
pub fn FirstSongs(
    #[props(default)] place: GuidePlace,
    /// Held by the caller, so that it outlives the page.
    link: Signal<String>,
    hold: GuideHold,
    #[props(default)] navidrome_state: NavidromeOnboardingState,
    #[props(default)] is_admin: bool,
    #[props(default)] folder: GuideFolder,
    /// What the card starts with.
    #[props(default)]
    first_way: StartingWay,
    #[props(default)] arriving: Option<Arriving>,
    on_preview: EventHandler<String>,
    on_find: EventHandler<()>,
    /// The bundled owner's first search and the sources they just chose.
    #[props(default)] on_search: Option<EventHandler<String>>,
    #[props(default)] sources: Option<Element>,
    /// Where `on_find` leads, for the browser's own ways to open a link.
    #[props(default)]
    find_href: Option<String>,
    on_activity: EventHandler<()>,
    on_settings: EventHandler<GuideSettings>,
    /// Skips the guide with `true` and brings it back with `false`. Without it there is no Skip.
    #[props(default)]
    on_fold: Option<EventHandler<bool>>,
    #[props(default)] on_disk: Option<EventHandler<DiskImportRequest>>,
    /// Opens the window for a new import, in an app whose guide has no step for it.
    #[props(default)]
    on_new_import: Option<EventHandler<()>>,
    /// Opens the page of the website that connects an assistant, in the same way.
    #[props(default)]
    on_assistant: Option<EventHandler<()>>,
    #[props(default)] on_taste: Option<EventHandler<()>>,
    #[props(default)] taste_href: Option<String>,
) -> Element {
    let t = use_i18n();
    let mut chosen = hold.chosen;
    let local = sources.is_some() && on_search.is_none();
    let way = if local { StartingWay::Disk } else { chosen().unwrap_or(first_way) };
    let show = use_callback(move |way: StartingWay| {
        chosen.set(Some(way));
        focus_element_by_id(WAY_HEADING);
    });
    let name = move |way: StartingWay| match way {
        StartingWay::Playlist => t.home_onboarding_tab_playlist_title(),
        StartingWay::Search => t.home_onboarding_find_song(),
        StartingWay::Disk => t.activity_new_import(),
        StartingWay::Assistant => t.home_onboarding_tab_mcp_title(),
    };
    // The chosen way gives its row to the playlist, so there are always the same three rows.
    let row = move |slot: StartingWay| {
        let target = if slot == way { StartingWay::Playlist } else { slot };
        let elsewhere = match target {
            StartingWay::Playlist | StartingWay::Search => None,
            StartingWay::Disk => on_new_import,
            StartingWay::Assistant => on_assistant,
        };
        rsx! {
            WayRow {
                icon: match target {
                    StartingWay::Playlist => rsx! { IconListMusic { size: 20 } },
                    StartingWay::Search => rsx! { IconSearch { size: 20 } },
                    StartingWay::Disk => rsx! { IconFolder { size: 20 } },
                    StartingWay::Assistant => rsx! { IconSparkles { size: 20 } },
                },
                name: name(target),
                leaves: target == StartingWay::Assistant && elsewhere.is_some(),
                onclick: move |()| match elsewhere {
                    Some(open) => open.call(()),
                    None => show.call(target),
                },
            }
        }
    };
    let level = match place {
        GuidePlace::Website => 1,
        GuidePlace::DesktopApp => 3,
    };
    // Skipped: only the title row and Search stay.
    let folded = hold.is_folded();
    use_drop(move || hold.hidden());

    rsx! {
        section {
            id: GUIDE,
            class: "@container min-w-0",
            aria_labelledby: GUIDE_TITLE,
            oninput: move |_| hold.act(),
            onpointerdown: move |_| hold.act(),
            onkeydown: move |_| hold.act(),
            onpointermove: move |_| hold.touch(),
            onfocusin: move |_| hold.focus_in(),
            onfocusout: move |_| hold.focus_out(),
            onmounted: move |_| hold.watch_focus(),
            TitleRow { level, folded, arriving, on_activity, on_fold }
            div {
                class: "mt-[16px] grid grid-cols-1 items-start gap-[24px]",
                class: if !folded { "@min-[800px]:grid-cols-[minmax(0,1fr)_280px] @min-[800px]:gap-[32px] @min-[960px]:grid-cols-[minmax(0,1fr)_320px]" },
                if !folded {
                    div { class: CARD,
                        Heading {
                            level: level + 1,
                            id: WAY_HEADING,
                            tabindex: "-1",
                            class: WAY_HEADING_TEXT,
                            "{name(way)}"
                        }
                        match way {
                            StartingWay::Search => rsx! {
                                if let Some(search) = on_search {
                                    SongSearch { query: hold.search, on_search: search }
                                }
                            },
                            StartingWay::Playlist => rsx! {
                                PlaylistLinkForm { link, navidrome_state, is_admin, no_folder: folder == GuideFolder::Missing, on_preview, on_settings }
                            },
                            StartingWay::Disk => rsx! {
                                DiskPanel { draft: hold.disk, folder: folder.clone(), on_disk, on_settings, bundled: sources.is_some() }
                            },
                            StartingWay::Assistant => rsx! {
                                AssistantPanel { draft: hold.assistant, navidrome_state, is_admin, on_settings }
                            },
                        }
                    }
                }
                div { class: "min-w-0",
                    if !folded && !local {
                        Heading {
                            level: level + 1,
                            class: "flex min-h-[44px] items-center border-b border-beet-border-subtle text-[16px] leading-[24px] font-semibold",
                            "{t.home_onboarding_more_ways()}"
                        }
                    }
                    if !local {
                        ul { class: "divide-y divide-beet-border-subtle",
                            if !folded {
                                li { {row(StartingWay::Disk)} }
                            }
                            li {
                                if on_search.is_some() && !folded {
                                    {row(StartingWay::Search)}
                                } else {
                                    WayRow {
                                        icon: rsx! { IconSearch { size: 20 } },
                                        name: t.home_onboarding_find_song(),
                                        href: find_href,
                                        onclick: on_find,
                                    }
                                }
                            }
                            if !folded {
                                li { {row(StartingWay::Assistant)} }
                            }
                        }
                    }
                    if let Some(sources) = sources {
                        {sources}
                    } else if let Some(on_taste) = on_taste.filter(|_| !folded) {
                        div { class: "mt-[8px]",
                            Destination {
                                href: taste_href,
                                class: "inline-flex min-h-[44px] items-center rounded-[4px] text-left text-[13px] leading-[18px] font-medium text-beet-text-tertiary transition-colors hover:text-beet-text-primary cursor-pointer {FOCUS_RING}",
                                onclick: on_taste,
                                "{t.home_configure_taste_weather()}"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SongSearch(mut query: Signal<String>, on_search: EventHandler<String>) -> Element {
    let t = use_i18n();
    rsx! {
        form {
            class: "@container mt-[16px] min-w-0",
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                let words = query.peek().trim().to_string();
                if words.is_empty() {
                    focus_element_by_id("first-song-search");
                } else {
                    on_search.call(words);
                }
            },
            div { class: "flex min-w-0 flex-col gap-[8px] @min-[440px]:flex-row",
                crate::TextInput {
                    id: "first-song-search",
                    look: crate::FieldLook::Tall,
                    aria_label: t.search_bar_aria(),
                    placeholder: t.library_search_placeholder(),
                    class: "min-w-0 text-ellipsis @min-[440px]:flex-1",
                    enterkeyhint: "search",
                    value: query(),
                    oninput: move |text| query.set(text),
                }
                button { r#type: "submit", class: "{PILL} {PRIMARY} shrink-0",
                    IconSearch { size: 16 }
                    "{t.nav_search()}"
                }
            }
        }
    }
}

/// Title and one button. Every state has its words in the same two cells, which are always as large
/// as the longest of them, so the card below never moves.
#[component]
fn TitleRow(
    level: u8,
    folded: bool,
    arriving: Option<Arriving>,
    on_activity: EventHandler<()>,
    on_fold: Option<EventHandler<bool>>,
) -> Element {
    let t = use_i18n();
    let progress = arriving.map(|arriving| match arriving.songs {
        0 => t.home_onboarding_folder_arriving().to_string(),
        songs => t.home_onboarding_songs_arriving(songs as u64),
    });
    let size = match level {
        1 => "text-[22px] leading-[28px] @min-[600px]:text-[24px] @min-[600px]:leading-[30px]",
        _ => "text-[22px] leading-[28px]",
    };
    let activity = t.home_onboarding_warming_view_activity();
    let action = match (&progress, folded) {
        (Some(_), _) => activity,
        (None, false) => t.home_onboarding_skip(),
        (None, true) => t.home_onboarding_show_again(),
    };
    let words = match on_fold {
        Some(_) => vec![t.home_onboarding_skip(), t.home_onboarding_show_again(), activity],
        None => vec![activity],
    };
    let is_arriving = progress.is_some();
    let is_old = use_freshness().is_reconnecting();
    let status = progress.clone().unwrap_or_default();
    rsx! {
        div { class: "flex min-h-[44px] min-w-0 items-center justify-between gap-[8px]",
            div { class: "flex min-w-0 items-center gap-[12px]",
                span { class: "grid size-[24px] shrink-0 place-items-center text-beet-leaf-text",
                    if is_arriving {
                        IconLoader { size: 20, still: is_old }
                    } else {
                        StudioVinylMark { size: 24 }
                    }
                }
                Heading { level, id: GUIDE_TITLE, tabindex: "-1", class: "grid min-w-0 items-center outline-none",
                    span {
                        class: "col-start-1 row-start-1 min-w-0 break-words font-bold tracking-[-0.025em] {size}",
                        class: if is_arriving { "invisible" },
                        aria_hidden: is_arriving.then_some("true"),
                        "{t.home_onboarding_first_songs()}"
                    }
                    if let Some(progress) = &progress {
                        span { class: "col-start-1 row-start-1 min-w-0 break-words text-[15px] leading-[20px] font-semibold tracking-normal",
                            "{progress}"
                        }
                    }
                }
            }
            if is_arriving || on_fold.is_some() {
                button {
                    r#type: "button",
                    class: "min-h-[44px] max-w-[96px] shrink-0 whitespace-pre-line @min-[340px]:whitespace-normal rounded-[4px] text-right text-[13px] leading-[18px] font-medium text-beet-text-secondary transition-colors hover:text-beet-text-primary cursor-pointer @min-[600px]:max-w-none @min-[600px]:whitespace-nowrap {FOCUS_RING}",
                    onclick: move |_| {
                        if is_arriving {
                            on_activity.call(());
                        } else if let Some(on_fold) = on_fold {
                            on_fold.call(!folded);
                        }
                    },
                    ChangingWords {
                        words: words.into_iter().map(in_two_lines).collect::<Vec<_>>(),
                        showing: in_two_lines(action),
                        align: "items-center justify-items-end",
                    }
                }
            }
            p { role: "status", class: "sr-only", "{status}" }
        }
    }
}

/// Broken where the longer line is the shortest, so that on the narrowest phones the button takes
/// no more room from the title than its words need.
fn in_two_lines(words: &str) -> String {
    let longer = |at: usize| words[..at].chars().count().max(words[at + 1..].chars().count());
    let gaps = words.match_indices(' ').map(|(at, _)| at);
    match gaps.min_by_key(|at| longer(*at)) {
        Some(at) => format!("{}\n{}", &words[..at], &words[at + 1..]),
        None => words.to_string(),
    }
}

#[component]
fn Heading(
    level: u8,
    #[props(default)] id: Option<&'static str>,
    #[props(default)] tabindex: Option<&'static str>,
    #[props(default)] class: &'static str,
    children: Element,
) -> Element {
    let class = format!("font-display text-beet-text-primary {class}");
    match level {
        1 => rsx! { h1 { id, tabindex, class, {children} } },
        2 => rsx! { h2 { id, tabindex, class, {children} } },
        3 => rsx! { h3 { id, tabindex, class, {children} } },
        _ => rsx! { h4 { id, tabindex, class, {children} } },
    }
}

/// One way to start, as a row whose whole width is the target.
#[component]
fn WayRow(
    icon: Element,
    #[props(into)] name: String,
    #[props(default)] href: Option<String>,
    /// Opens the website in the browser.
    #[props(default)]
    leaves: bool,
    onclick: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let opens = leaves.then(|| t.home_onboarding_opens_website(&name));
    rsx! {
        Destination {
            href,
            title: opens,
            class: "group flex min-h-[56px] w-full min-w-0 items-center gap-[12px] rounded-[4px] py-[8px] text-left cursor-pointer {FOCUS_RING}",
            onclick,
            span { class: "grid size-[24px] shrink-0 place-items-center text-beet-accent-text", {icon} }
            span { class: "min-w-0 flex-1 break-words text-[15px] leading-[20px] font-semibold text-beet-text-primary",
                "{name}"
            }
            // The drawn edge ends on the margin, not the box around it.
            span { class: "shrink-0 text-beet-text-tertiary transition-colors group-hover:text-beet-text-primary",
                if leaves {
                    IconExternalLink { size: 16, class: "mr-[-1px]" }
                } else {
                    IconChevronRight { size: 16, class: "mr-[-5px]" }
                }
            }
        }
    }
}

/// A link where there is an address to show, else a button.
#[component]
pub(super) fn Destination(
    #[props(default)] href: Option<String>,
    #[props(default)] title: Option<String>,
    class: String,
    onclick: EventHandler<()>,
    children: Element,
) -> Element {
    match href {
        Some(href) => rsx! {
            a {
                href,
                class,
                onclick: move |event: MouseEvent| {
                    let keys = event.modifiers();
                    if keys.ctrl() || keys.meta() || keys.shift() || keys.alt() {
                        return;
                    }
                    event.prevent_default();
                    onclick.call(());
                },
                {children}
            }
        },
        None => rsx! {
            button { r#type: "button", class, aria_label: title.clone(), title, onclick: move |_| onclick.call(()), {children} }
        },
    }
}
