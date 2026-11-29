use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{AsIsTagOverrides, ImportChoice, MatchCandidate, MatchChoices, MatchKind};

use super::MatchPickerFailure;
use crate::{use_open_handler, Choice, ChoiceList, Disclosure, RowAction, TextInput};

/// Resolves to the matches of the row's item, or to where the failure to
/// load them shows.
pub type ChoicesLoader =
    Callback<String, Pin<Box<dyn Future<Output = Result<MatchChoices, MatchPickerFailure>>>>>;

/// "71.4%" for 714 per mille.
fn percent(per_mille: u16) -> String {
    format!("{}.{}%", per_mille / 10, per_mille % 10)
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// How a candidate reads in the list. The source is named only when the
/// list mixes sources.
fn choice(candidate: &MatchCandidate, name_source: bool) -> Choice {
    let c = candidate;
    let mut detail: Vec<String> = [
        c.album.clone(),
        c.year.map(|y| y.to_string()),
        c.country.clone(),
        c.disambig.clone(),
    ]
    .into_iter()
    .flatten()
    .collect();
    if let Some(secs) = c.length_secs {
        detail.push(format!("{}:{:02}", secs / 60, secs % 60));
    }
    if let Some(fit) = c.tracks {
        detail.push(match fit.matched == fit.total {
            true => plural(fit.total, "track", "tracks"),
            false => format!(
                "{} of {}",
                fit.matched,
                plural(fit.total, "track", "tracks")
            ),
        });
        if fit.extra_files > 0 {
            let files = plural(fit.extra_files, "file", "files");
            detail.push(format!("{files} left behind"));
        }
    }
    if name_source {
        detail.push(c.data_source.clone());
    }
    Choice {
        title: format!("{} - {}", c.artist, c.title),
        aside: Some(percent(c.per_mille)),
        detail: (!detail.is_empty()).then(|| detail.join(" · ")),
        note: (!c.differs.is_empty()).then(|| format!("differs: {}", c.differs.join(", "))),
    }
}

/// What "Import with this match" imports: a typed link or ID, else the
/// picked candidate.
fn chosen(
    candidates: &[MatchCandidate],
    picked: Option<&(String, String)>,
    typed: &str,
) -> Option<ImportChoice> {
    if !typed.trim().is_empty() {
        return Some(ImportChoice::MusicBrainz(typed.to_string()));
    }
    let (data_source, id) = picked?;
    candidates
        .iter()
        .any(|c| c.data_source == *data_source && c.id == *id)
        .then(|| ImportChoice::Candidate {
            data_source: data_source.clone(),
            id: id.clone(),
        })
}

fn id_label(kind: MatchKind) -> &'static str {
    match kind {
        MatchKind::Track => "MusicBrainz recording link or ID",
        MatchKind::Album => "MusicBrainz release link or ID",
    }
}

/// Infers initial `(artist, album)` defaults from a batch label or staged path
/// so the album "Tag & Import As-Is" form starts pre-filled when possible.
fn infer_artist_and_album(batch_label: Option<&str>, item: &str) -> (String, String) {
    if let Some(label) = batch_label.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((artist, album)) = label.split_once(" - ") {
            let a = artist.trim();
            let b = album.trim();
            if !a.is_empty() && !b.is_empty() {
                return (a.to_string(), b.to_string());
            }
        }
        return (String::new(), label.to_string());
    }
    let normalized = item.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let folder = parts[parts.len() - 2];
        if let Some((artist, album)) = folder.split_once(" - ") {
            return (artist.trim().to_string(), album.trim().to_string());
        }
        if parts.len() >= 3 {
            return (parts[parts.len() - 3].to_string(), folder.to_string());
        }
        return (String::new(), folder.to_string());
    }
    (String::new(), String::new())
}

#[derive(Props, Clone, PartialEq)]
pub struct MatchPickerProps {
    pub item: String,
    /// An action of the row is running.
    pub busy: bool,
    pub on_load: ChoicesLoader,
    pub on_choose: Callback<ImportChoice>,
    /// Why the last load or pick failed. The picker sets it for loads.
    pub notice: Signal<Option<String>>,
    /// Optional human-readable batch label (album name) used to pre-fill album tags.
    #[props(default)]
    pub batch_label: Option<String>,
    /// Optional destructive discard handler for download recovery (never set on
    /// existing-library imports, which use non-destructive Dismiss instead).
    #[props(default)]
    pub on_discard: Option<Callback<String>>,
}

/// The matches beets weighed for a skipped import, loaded on open, plus
/// recovery escape hatches (MusicBrainz link/ID, Tag & Import As-Is for both
/// tracks and albums, Import as singletons for albums, and Discard).
#[component]
pub fn MatchPicker(props: MatchPickerProps) -> Element {
    let mut found = use_signal(|| None::<MatchChoices>);
    // (data_source, id) of the picked candidate, so a reload keeps the pick.
    let mut picked = use_signal(|| None::<(String, String)>);
    let mut typed = use_signal(String::new);
    // Inline "Tag & Import As-Is" escape hatch state.
    let mut tag_form_open = use_signal(|| false);
    let mut tag_artist = use_signal(String::new);
    let mut tag_title = use_signal(String::new);
    let mut tag_album = use_signal(String::new);
    let mut tag_year = use_signal(String::new);
    let mut confirm_discard = use_signal(|| false);

    let on_load = props.on_load;
    let mut notice = props.notice;
    let item = props.item.clone();
    let batch_label = props.batch_label.clone();
    let load = use_open_handler(move || {
        let item = item.clone();
        let batch_label = batch_label.clone();
        async move {
            match on_load.call(item.clone()).await {
                Ok(choices) => {
                    if choices.missing_tags {
                        tag_form_open.set(true);
                    }
                    // Pre-fill tag fields once from best candidate or batch label/path.
                    if tag_artist.peek().trim().is_empty() && tag_album.peek().trim().is_empty() {
                        if let Some(best) = choices.candidates.first() {
                            tag_artist.set(best.artist.clone());
                            match choices.kind {
                                MatchKind::Album => {
                                    tag_album.set(best.title.clone());
                                }
                                MatchKind::Track => {
                                    if tag_title.peek().trim().is_empty() {
                                        tag_title.set(best.title.clone());
                                    }
                                    if let Some(alb) = &best.album {
                                        tag_album.set(alb.clone());
                                    }
                                }
                            }
                            if let Some(year) = best.year {
                                if tag_year.peek().trim().is_empty() {
                                    tag_year.set(year.to_string());
                                }
                            }
                        } else {
                            let (inferred_artist, inferred_album) =
                                infer_artist_and_album(batch_label.as_deref(), &item);
                            if !inferred_artist.is_empty() {
                                tag_artist.set(inferred_artist);
                            }
                            if !inferred_album.is_empty() {
                                tag_album.set(inferred_album);
                            }
                        }
                    }
                    found.set(Some(choices));
                    notice.set(None);
                    true
                }
                // A failed reopen still shows the list it loaded before.
                Err(MatchPickerFailure::InPicker(message)) => {
                    notice.set(Some(message));
                    found.read().is_some()
                }
                // The row took the picker away and says why.
                Err(MatchPickerFailure::OnRow) => false,
            }
        }
    });

    let label = match &*found.read() {
        Some(choices) => format!("matches ({})", choices.candidates.len()),
        None => "matches".to_string(),
    };
    let on_choose = props.on_choose;
    let on_discard = props.on_discard;
    let item_for_discard = props.item.clone();

    rsx! {
        div { class: "mt-2",
            Disclosure { label, on_open: load,
                if let Some(choices) = found() {
                    {
                        let keys: Vec<(String, String)> = choices
                            .candidates
                            .iter()
                            .map(|c| (c.data_source.clone(), c.id.clone()))
                            .collect();
                        let selected = picked.read().as_ref().and_then(|p| keys.iter().position(|k| k == p));
                        let name_source = keys.windows(2).any(|pair| pair[0].0 != pair[1].0);
                        let list: Vec<Choice> = choices
                            .candidates
                            .iter()
                            .map(|c| choice(c, name_source))
                            .collect();
                        let choice = chosen(&choices.candidates, picked.read().as_ref(), &typed.read());
                        let on_enter = choice.clone();
                        let id_label = id_label(choices.kind);
                        let busy = props.busy;
                        let is_album = choices.kind == MatchKind::Album;
                        rsx! {
                            div { class: "mt-2 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle space-y-2.5",
                                if list.is_empty() {
                                    p { class: "text-[12px] text-beet-text-tertiary", "No automatic matches found." }
                                } else {
                                    ChoiceList {
                                        class: "max-h-80 overflow-y-auto studio-scrollbar",
                                        name: "matches-{props.item}",
                                        label: "Suggested matches",
                                        choices: list,
                                        selected,
                                        on_select: move |i: usize| {
                                            picked.set(keys.get(i).cloned());
                                            typed.set(String::new());
                                        },
                                    }
                                }
                                TextInput {
                                    class: "text-[13px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled tabular-nums-mono",
                                    placeholder: id_label,
                                    aria_label: id_label,
                                    value: typed(),
                                    oninput: move |text: String| {
                                        if !text.trim().is_empty() {
                                            picked.set(None);
                                        }
                                        typed.set(text);
                                    },
                                    on_enter: move |_| {
                                        if !busy {
                                            if let Some(choice) = on_enter.clone() {
                                                on_choose.call(choice);
                                            }
                                        }
                                    },
                                }
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    div { class: "flex flex-wrap items-center gap-2",
                                        RowAction {
                                            busy,
                                            disabled: choice.is_none(),
                                            onclick: move |_| {
                                                if !busy {
                                                    if let Some(choice) = choice.clone() {
                                                        on_choose.call(choice);
                                                    }
                                                }
                                            },
                                            "Import with this match"
                                        }
                                        if is_album {
                                            RowAction {
                                                busy,
                                                onclick: move |_| {
                                                    if !busy {
                                                        on_choose.call(ImportChoice::AsSingletons);
                                                    }
                                                },
                                                "Import as singletons"
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "text-[11px] font-medium text-beet-accent-text hover:underline cursor-pointer",
                                        onclick: move |_| {
                                            let next = !*tag_form_open.peek();
                                            tag_form_open.set(next);
                                        },
                                        if tag_form_open() { "Hide tag form" } else { "Tag & Import As-Is" }
                                    }
                                }
                                if tag_form_open() {
                                    {
                                        let can_stamp = if is_album {
                                            !tag_artist.read().trim().is_empty()
                                                && !tag_album.read().trim().is_empty()
                                        } else {
                                            !tag_artist.read().trim().is_empty()
                                                && !tag_title.read().trim().is_empty()
                                        };
                                        let submit_tags = move || {
                                            if busy {
                                                return;
                                            }
                                            let artist = tag_artist.read().trim().to_string();
                                            let title = tag_title.read().trim().to_string();
                                            let album = {
                                                let a = tag_album.read().trim().to_string();
                                                (!a.is_empty()).then_some(a)
                                            };
                                            let year = {
                                                let y = tag_year.read().trim().to_string();
                                                (!y.is_empty()).then_some(y)
                                            };
                                            if is_album {
                                                if artist.is_empty() || album.is_none() {
                                                    return;
                                                }
                                                on_choose.call(ImportChoice::AsIsWithTags(
                                                    AsIsTagOverrides {
                                                        artist: artist.clone(),
                                                        title: String::new(),
                                                        album,
                                                        album_artist: Some(artist),
                                                        year,
                                                    },
                                                ));
                                            } else {
                                                if artist.is_empty() || title.is_empty() {
                                                    return;
                                                }
                                                on_choose.call(ImportChoice::AsIsWithTags(
                                                    AsIsTagOverrides {
                                                        artist,
                                                        title,
                                                        album,
                                                        album_artist: None,
                                                        year,
                                                    },
                                                ));
                                            }
                                        };
                                        rsx! {
                                            div { class: "pt-2.5 border-t border-beet-border-subtle space-y-2",
                                                p { class: "text-[11px] text-beet-text-secondary leading-relaxed",
                                                    if is_album {
                                                        if choices.missing_tags {
                                                            "One or more files lack embedded tags. Enter album details below; missing track titles and numbers will be inferred from filenames."
                                                        } else {
                                                            "Stamp shared album tags onto staged files and import directly without MusicBrainz. Missing track titles and numbers will be inferred from filenames."
                                                        }
                                                    } else if choices.missing_tags {
                                                        "This file has no artist or title tags. Enter them below to tag and import directly."
                                                    } else {
                                                        "Add artist and title tags and import directly to your library without MusicBrainz."
                                                    }
                                                }
                                                if is_album {
                                                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2",
                                                        TextInput {
                                                            class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                            placeholder: "Artist / Album Artist (required)",
                                                            aria_label: "Artist / Album Artist",
                                                            value: tag_artist(),
                                                            oninput: move |v: String| tag_artist.set(v),
                                                            on_enter: move |_| submit_tags(),
                                                        }
                                                        TextInput {
                                                            class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                            placeholder: "Album title (required)",
                                                            aria_label: "Album title",
                                                            value: tag_album(),
                                                            oninput: move |v: String| tag_album.set(v),
                                                            on_enter: move |_| submit_tags(),
                                                        }
                                                    }
                                                    TextInput {
                                                        class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                        placeholder: "Year (optional)",
                                                        aria_label: "Year",
                                                        value: tag_year(),
                                                        oninput: move |v: String| tag_year.set(v),
                                                        on_enter: move |_| submit_tags(),
                                                    }
                                                } else {
                                                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2",
                                                        TextInput {
                                                            class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                            placeholder: "Artist (required)",
                                                            aria_label: "Artist",
                                                            value: tag_artist(),
                                                            oninput: move |v: String| tag_artist.set(v),
                                                            on_enter: move |_| submit_tags(),
                                                        }
                                                        TextInput {
                                                            class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                            placeholder: "Title (required)",
                                                            aria_label: "Title",
                                                            value: tag_title(),
                                                            oninput: move |v: String| tag_title.set(v),
                                                            on_enter: move |_| submit_tags(),
                                                        }
                                                    }
                                                    div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2",
                                                        TextInput {
                                                            class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                            placeholder: "Album (optional)",
                                                            aria_label: "Album",
                                                            value: tag_album(),
                                                            oninput: move |v: String| tag_album.set(v),
                                                            on_enter: move |_| submit_tags(),
                                                        }
                                                        TextInput {
                                                            class: "text-[12px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-disabled",
                                                            placeholder: "Year (optional)",
                                                            aria_label: "Year",
                                                            value: tag_year(),
                                                            oninput: move |v: String| tag_year.set(v),
                                                            on_enter: move |_| submit_tags(),
                                                        }
                                                    }
                                                }
                                                RowAction {
                                                    busy: props.busy,
                                                    disabled: !can_stamp,
                                                    onclick: move |_| submit_tags(),
                                                    "Tag & Import As-Is"
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(discard_cb) = on_discard {
                                    div { class: "pt-2.5 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-2",
                                        span { class: "text-[11px] text-beet-text-tertiary",
                                            "Or remove this skipped download and free disk space."
                                        }
                                        if confirm_discard() {
                                            div { class: "flex items-center gap-1.5",
                                                button {
                                                    r#type: "button",
                                                    disabled: busy,
                                                    class: "text-[11px] font-semibold px-2.5 py-1 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/40 text-beet-crimson-text hover:bg-beet-crimson-text/20 transition-colors cursor-pointer disabled:opacity-50",
                                                    onclick: move |_| {
                                                        if !busy {
                                                            confirm_discard.set(false);
                                                            discard_cb.call(item_for_discard.clone());
                                                        }
                                                    },
                                                    if busy { "Deleting..." } else { "Confirm delete" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    disabled: busy,
                                                    class: "text-[11px] font-medium px-2 py-1 rounded-[8px] bg-beet-surface border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer disabled:opacity-50",
                                                    onclick: move |_| confirm_discard.set(false),
                                                    "Cancel"
                                                }
                                            }
                                        } else {
                                            button {
                                                r#type: "button",
                                                disabled: busy,
                                                class: "text-[11px] font-medium px-2.5 py-1 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text hover:bg-beet-crimson-text/15 transition-colors cursor-pointer disabled:opacity-50",
                                                onclick: move |_| confirm_discard.set(true),
                                                "Discard & delete files"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Always present, so a screen reader announces the text it gets.
            p {
                class: if notice.read().is_some() { "mt-2 text-[12px] tabular-nums-mono text-beet-crimson-text break-words" },
                role: "status",
                aria_live: "polite",
                if let Some(text) = notice() {
                    "{text}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MatchPickerFailure as Failure;
    use super::*;
    use crate::components::simple::ToggleDriver;
    use shared::download::TrackFit;

    fn track(source: &str, id: &str) -> MatchCandidate {
        MatchCandidate {
            data_source: source.to_string(),
            id: id.to_string(),
            artist: "Marrow Choir".to_string(),
            title: "Vesper Bells (Live)".to_string(),
            album: Some("Live at Somewhere".to_string()),
            year: Some(2019),
            country: Some("GB".to_string()),
            disambig: Some("choir version".to_string()),
            per_mille: 714,
            differs: vec!["length".to_string(), "title".to_string()],
            length_secs: Some(222),
            tracks: None,
        }
    }

    const LOAD_FAILED: &str = "Could not reach the server. Check your connection.";

    /// A picker whose first `good_loads` loads find one match and whose
    /// later loads fail in the picker.
    fn picker(notice: Option<&'static str>, good_loads: u32) -> VirtualDom {
        VirtualDom::new_with_props(
            |(notice, good_loads): (Option<&'static str>, u32)| {
                let notice = use_signal(|| notice.map(str::to_string));
                let loads = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(0)));
                let on_load: ChoicesLoader = Callback::new(move |_: String| {
                    loads.set(loads.get() + 1);
                    let result = match loads.get() <= good_loads {
                        true => Ok(MatchChoices {
                            kind: MatchKind::Track,
                            candidates: vec![track("MusicBrainz", "r1")],
                            missing_tags: false,
                        }),
                        false => Err(Failure::InPicker(LOAD_FAILED.to_string())),
                    };
                    Box::pin(async move { result })
                        as Pin<Box<dyn Future<Output = Result<MatchChoices, Failure>>>>
                });
                rsx! {
                    MatchPicker { item: "a", busy: false, on_load, on_choose: |_| {}, notice }
                }
            },
            (notice, good_loads),
        )
    }

    fn render_picker(notice: Option<&'static str>) -> String {
        let mut dom = picker(notice, 0);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_failed_first_load_stays_closed_and_says_why() {
        let mut picker = ToggleDriver::new(picker(None, 0));
        picker.click();
        let html = picker.html();
        assert!(html.contains(LOAD_FAILED), "{html}");
        assert!(html.contains("Show matches<"), "{html}");
        assert!(!html.contains("Import with this match"), "{html}");
    }

    #[test]
    fn a_failed_reload_opens_with_the_list_loaded_before_and_says_why() {
        let mut picker = ToggleDriver::new(picker(None, 1));
        picker.click();
        let html = picker.html();
        assert!(html.contains("Hide matches (1)"), "{html}");
        assert!(!html.contains(LOAD_FAILED), "{html}");
        picker.click();
        assert!(picker.html().contains("Show matches (1)"));
        picker.click();
        let html = picker.html();
        assert!(html.contains(LOAD_FAILED), "{html}");
        assert!(html.contains("Hide matches (1)"), "{html}");
        assert!(
            html.contains("Marrow Choir - Vesper Bells (Live)"),
            "{html}"
        );
        assert!(html.contains("Import with this match"), "{html}");
    }

    #[test]
    fn the_notice_is_a_live_region_present_before_it_has_text() {
        let quiet = render_picker(None);
        assert!(quiet.contains("role=\"status\""), "{quiet}");
        assert!(quiet.contains("aria-live=\"polite\""), "{quiet}");

        let told = render_picker(Some(LOAD_FAILED));
        assert!(told.contains(LOAD_FAILED), "{told}");
        // Closed, the picker shows only its toggle and the notice.
        assert!(told.contains("Show matches"), "{told}");
        assert!(!told.contains("Import with this match"), "{told}");
    }

    #[test]
    fn percent_keeps_one_decimal() {
        assert_eq!(percent(714), "71.4%");
        assert_eq!(percent(1000), "100.0%");
        assert_eq!(percent(5), "0.5%");
        assert_eq!(percent(0), "0.0%");
    }

    #[test]
    fn a_track_reads_artist_title_then_album_year_country_disambig_length() {
        let c = choice(&track("MusicBrainz", "r1"), false);
        assert_eq!(c.title, "Marrow Choir - Vesper Bells (Live)");
        assert_eq!(c.aside.as_deref(), Some("71.4%"));
        assert_eq!(
            c.detail.as_deref(),
            Some("Live at Somewhere · 2019 · GB · choir version · 3:42")
        );
        assert_eq!(c.note.as_deref(), Some("differs: length, title"));
    }

    #[test]
    fn missing_parts_are_left_out() {
        let bare = MatchCandidate {
            album: None,
            year: None,
            country: None,
            disambig: None,
            length_secs: None,
            differs: vec![],
            per_mille: 1000,
            ..track("MusicBrainz", "r1")
        };
        let c = choice(&bare, false);
        assert_eq!(c.detail, None);
        assert_eq!(c.note, None);
        assert_eq!(c.aside.as_deref(), Some("100.0%"));
    }

    #[test]
    fn an_album_shows_how_the_files_fit_and_the_source_when_mixed() {
        let album = MatchCandidate {
            title: "Live at Somewhere".to_string(),
            album: None,
            disambig: None,
            length_secs: None,
            tracks: Some(TrackFit {
                matched: 9,
                total: 10,
                extra_files: 1,
            }),
            ..track("Discogs", "123")
        };
        let c = choice(&album, true);
        assert_eq!(c.title, "Marrow Choir - Live at Somewhere");
        assert_eq!(
            c.detail.as_deref(),
            Some("2019 · GB · 9 of 10 tracks · 1 file left behind · Discogs")
        );
        let whole = MatchCandidate {
            tracks: Some(TrackFit {
                matched: 10,
                total: 10,
                extra_files: 2,
            }),
            year: None,
            country: None,
            ..album
        };
        assert_eq!(
            choice(&whole, false).detail.as_deref(),
            Some("10 tracks · 2 files left behind")
        );
    }

    #[test]
    fn a_typed_id_wins_over_the_picked_candidate() {
        let list = [track("MusicBrainz", "r1"), track("MusicBrainz", "r2")];
        let picked = ("MusicBrainz".to_string(), "r2".to_string());
        assert_eq!(chosen(&list, None, ""), None);
        assert_eq!(chosen(&list, None, "   "), None);
        assert_eq!(
            chosen(&list, Some(&picked), " "),
            Some(ImportChoice::Candidate {
                data_source: "MusicBrainz".to_string(),
                id: "r2".to_string(),
            })
        );
        assert_eq!(
            chosen(
                &list,
                Some(&picked),
                " https://musicbrainz.org/recording/x "
            ),
            Some(ImportChoice::MusicBrainz(
                " https://musicbrainz.org/recording/x ".to_string()
            ))
        );
    }

    #[test]
    fn a_pick_no_longer_listed_is_no_choice() {
        let list = [track("MusicBrainz", "r1")];
        let gone = ("MusicBrainz".to_string(), "r9".to_string());
        assert_eq!(chosen(&list, Some(&gone), ""), None);
        let other_source = ("Discogs".to_string(), "r1".to_string());
        assert_eq!(chosen(&list, Some(&other_source), ""), None);
    }

    #[test]
    fn missing_tags_opens_inline_tag_and_import_as_is_form() {
        let mut picker = ToggleDriver::new(VirtualDom::new(|| {
            let notice = use_signal(|| None::<String>);
            let on_load: ChoicesLoader = Callback::new(move |_: String| {
                Box::pin(async move {
                    Ok(MatchChoices {
                        kind: MatchKind::Track,
                        candidates: vec![],
                        missing_tags: true,
                    })
                }) as Pin<Box<dyn Future<Output = Result<MatchChoices, Failure>>>>
            });
            rsx! {
                MatchPicker { item: "bootleg", busy: false, on_load, on_choose: |_| {}, notice }
            }
        }));
        picker.click();
        let html = picker.html();
        assert!(html.contains("Artist (required)"), "{html}");
        assert!(html.contains("Title (required)"), "{html}");
        assert!(html.contains("Album (optional)"), "{html}");
        assert!(html.contains("Tag &#38; Import As-Is"), "{html}");
    }

    #[test]
    fn album_imports_show_album_tag_form_singletons_and_discard_controls() {
        let mut picker = ToggleDriver::new(VirtualDom::new(|| {
            let notice = use_signal(|| None::<String>);
            let on_load: ChoicesLoader = Callback::new(move |_: String| {
                Box::pin(async move {
                    Ok(MatchChoices {
                        kind: MatchKind::Album,
                        candidates: vec![],
                        missing_tags: true,
                    })
                }) as Pin<Box<dyn Future<Output = Result<MatchChoices, Failure>>>>
            });
            rsx! {
                MatchPicker {
                    item: "album-dir",
                    busy: false,
                    on_load,
                    on_choose: |_| {},
                    notice,
                    batch_label: Some("Burial - Untrue".to_string()),
                    on_discard: Some(Callback::new(|_| {})),
                }
            }
        }));
        picker.click();
        let html = picker.html();
        assert!(html.contains("Artist / Album Artist (required)"), "{html}");
        assert!(html.contains("Album title (required)"), "{html}");
        assert!(html.contains("Import as singletons"), "{html}");
        assert!(html.contains("Discard &#38; delete files"), "{html}");
        assert!(html.contains("Tag &#38; Import As-Is"), "{html}");
        assert!(html.contains("inferred from filenames"), "{html}");
        assert!(html.contains("Burial"), "{html}");
        assert!(html.contains("Untrue"), "{html}");
    }
}
