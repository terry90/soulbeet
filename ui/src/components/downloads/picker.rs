use std::future::Future;
use std::pin::Pin;

use dioxus::html::{ScrollBehavior, ScrollLogicalPosition, ScrollToOptions};
use dioxus::prelude::*;
use shared::download::{AsIsTagOverrides, ImportChoice, MatchCandidate, MatchChoices, MatchKind};
#[cfg(test)]
use soulbeet_i18n::Locale;
use soulbeet_i18n::{use_i18n, Translator};

use super::use_held;
use crate::{
    use_open_handler, Choice, ChoiceList, Disclosure, DisclosureLook, RowAction, RowActionVariant,
    TextInput,
};

/// Resolves to the matches of the row's item, or to why they did not load.
pub type ChoicesLoader =
    Callback<String, Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>>;

/// How a candidate reads in the list. The source is named only when the
/// list mixes sources.
fn choice_t(t: Translator, candidate: &MatchCandidate, name_source: bool) -> Choice {
    let c = candidate;
    let mut detail: Vec<String> = [
        Some(c.artist.clone()),
        c.album.clone(),
        c.year.map(|y| y.to_string()),
        c.country.clone(),
        c.disambig.clone(),
    ]
    .into_iter()
    .flatten()
    .filter(|value| !value.trim().is_empty())
    .collect();
    if let Some(fit) = c.tracks {
        detail.push(match fit.matched == fit.total {
            true => t.player_track_count(fit.total as u64),
            false => t.downloads_picker_matched_of(fit.total as u64, fit.matched),
        });
        if fit.extra_files > 0 {
            detail.push(t.downloads_picker_left_behind(fit.extra_files as u64));
        }
    }
    if name_source {
        detail.push(c.data_source.clone());
    }
    // Beets also reports internal scoring keys. Only show differences we
    // can name in the listener's language.
    let mut fields = Vec::new();
    for field in &c.differs {
        let label = match field.as_str() {
            "length" | "track_length" => t.library_sort_duration(),
            "title" | "track_title" => t.care_field_title(),
            "artist" | "track_artist" => t.care_field_artist(),
            "album" => t.care_field_album(),
            "year" => t.care_field_year(),
            "index" | "track_index" => t.care_field_track_num(),
            "tracks" | "missing tracks" | "unmatched tracks" => t.library_tracks(),
            "media" => t.player_format_label(),
            _ => continue,
        };
        if !fields.contains(&label) {
            fields.push(label);
        }
    }
    Choice {
        title: c.title.clone(),
        aside: c
            .length_secs
            .map(|secs| format!("{}:{:02}", secs / 60, secs % 60)),
        detail: (!detail.is_empty()).then(|| detail.join(" · ")),
        note: (!fields.is_empty()).then(|| t.downloads_picker_differences(fields.join(", "))),
    }
}

#[cfg(test)]
fn choice(candidate: &MatchCandidate, name_source: bool) -> Choice {
    choice_t(Translator(Locale::En), candidate, name_source)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Suggestions,
    MusicBrainz,
    Tags,
}

fn suggested_choice(
    candidates: &[MatchCandidate],
    picked: Option<&(String, String)>,
) -> Option<ImportChoice> {
    let (data_source, id) = picked?;
    candidates
        .iter()
        .any(|c| c.data_source == *data_source && c.id == *id)
        .then(|| ImportChoice::Candidate {
            data_source: data_source.clone(),
            id: id.clone(),
        })
}

fn tag_choice(kind: MatchKind, tags: &AsIsTagOverrides) -> Option<ImportChoice> {
    let artist = tags.artist.trim().to_owned();
    let album = tags
        .album
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_owned);
    let is_album = kind == MatchKind::Album;
    let title = if is_album {
        String::new()
    } else {
        tags.title.trim().to_owned()
    };
    if artist.is_empty() || (is_album && album.is_none()) || (!is_album && title.is_empty()) {
        return None;
    }
    Some(ImportChoice::AsIsWithTags(AsIsTagOverrides {
        album_artist: is_album.then(|| artist.clone()),
        artist,
        title,
        album,
        year: tags
            .year
            .as_deref()
            .map(str::trim)
            .filter(|y| !y.is_empty())
            .map(str::to_owned),
    }))
}

fn id_label(t: Translator, kind: MatchKind) -> &'static str {
    match kind {
        MatchKind::Track => t.downloads_picker_mb_recording(),
        MatchKind::Album => t.downloads_picker_mb_release(),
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
    pub more: Option<Element>,
    pub details: Option<Element>,
}

// Keep a newly revealed editor or reason in view when the track is near the
// bottom of the list. Leave the scroll position alone if it already fits.
async fn reveal(event: MountedEvent) {
    let _ = event
        .data()
        .scroll_to_with_options(ScrollToOptions {
            behavior: ScrollBehavior::Instant,
            vertical: ScrollLogicalPosition::Nearest,
            horizontal: ScrollLogicalPosition::Nearest,
        })
        .await;
}

#[component]
fn TagFields(
    kind: MatchKind,
    missing: bool,
    mut tags: Signal<AsIsTagOverrides>,
    submit: Callback<()>,
) -> Element {
    let t = use_i18n();
    let is_album = kind == MatchKind::Album;
    let hint = match (kind, missing) {
        (MatchKind::Album, true) => t.downloads_picker_album_missing_tags(),
        (MatchKind::Album, false) => t.downloads_picker_album_stamp_tags(),
        (MatchKind::Track, true) => t.downloads_picker_track_missing_tags(),
        (MatchKind::Track, false) => t.downloads_picker_track_stamp_tags(),
    };
    let artist = if is_album {
        t.downloads_picker_artist_album_artist_req()
    } else {
        t.downloads_picker_artist_req()
    };
    let album = if is_album {
        t.downloads_picker_album_title_req()
    } else {
        t.downloads_picker_album_opt()
    };
    rsx! {
        p { class: "text-[13px] text-beet-text-secondary leading-relaxed", "{hint}" }
        div {
            class: "grid grid-cols-1 sm:grid-cols-2 gap-3 text-[13px] text-beet-text-secondary scroll-mb-16",
            onmounted: reveal,
            label { class: "space-y-1.5",
                span { "{artist}" }
                TextInput {
                    placeholder: "",
                    value: tags.read().artist.clone(),
                    oninput: move |v| tags.write().artist = v,
                    on_enter: move |_| submit.call(()),
                }
            }
            if !is_album {
                label { class: "space-y-1.5",
                    span { "{t.downloads_picker_title_req()}" }
                    TextInput {
                        placeholder: "",
                        value: tags.read().title.clone(),
                        oninput: move |v| tags.write().title = v,
                        on_enter: move |_| submit.call(()),
                    }
                }
            }
            label { class: "space-y-1.5",
                span { "{album}" }
                TextInput {
                    placeholder: "",
                    value: tags.read().album.clone().unwrap_or_default(),
                    oninput: move |v| tags.write().album = Some(v),
                    on_enter: move |_| submit.call(()),
                }
            }
            label { class: "space-y-1.5",
                span { "{t.downloads_picker_year_opt()}" }
                TextInput {
                    placeholder: "",
                    value: tags.read().year.clone().unwrap_or_default(),
                    oninput: move |v| tags.write().year = Some(v),
                    on_enter: move |_| submit.call(()),
                }
            }
        }
    }
}

/// The matches of a row and what its listener has entered so far. Each method keeps its own draft.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PickerDraft {
    found: Signal<Option<MatchChoices>>,
    method: Signal<Method>,
    picked: Signal<Option<(String, String)>>,
    typed: Signal<String>,
    tags: Signal<AsIsTagOverrides>,
}

pub(super) fn use_picker_draft() -> PickerDraft {
    PickerDraft {
        found: use_signal(|| None),
        method: use_signal(|| Method::Suggestions),
        picked: use_signal(|| None),
        typed: use_signal(String::new),
        tags: use_signal(AsIsTagOverrides::default),
    }
}

impl PickerDraft {
    pub(super) fn choices(self) -> Option<MatchChoices> {
        self.found.read().clone()
    }

    pub(super) fn has_choices(self) -> bool {
        self.found.peek().is_some()
    }

    pub(super) fn fill(mut self, choices: MatchChoices, item: &str, batch_label: Option<&str>) {
        let first_load = !self.has_choices();
        if first_load {
            let mut draft = self.tags.write();
            if let Some(best) = choices.candidates.first() {
                draft.artist.clone_from(&best.artist);
                if choices.kind == MatchKind::Album {
                    draft.album = Some(best.title.clone());
                } else {
                    draft.title.clone_from(&best.title);
                    draft.album.clone_from(&best.album);
                }
                draft.year = best.year.map(|year| year.to_string());
            } else {
                let (artist, album) = infer_artist_and_album(batch_label, item);
                draft.artist = artist;
                draft.album = Some(album);
            }
        }
        if first_load && choices.missing_tags {
            self.method.set(Method::Tags);
        } else if choices.candidates.is_empty() && *self.method.peek() == Method::Suggestions {
            self.method.set(Method::MusicBrainz);
        }
        self.found.set(Some(choices));
    }

    /// What the visible method would import.
    fn choice(self) -> Option<ImportChoice> {
        (self.found.read().as_ref()).and_then(|choices| match (self.method)() {
            Method::Suggestions => {
                suggested_choice(&choices.candidates, self.picked.read().as_ref())
            }
            Method::MusicBrainz => {
                let link = self.typed.read();
                (!link.trim().is_empty()).then(|| ImportChoice::MusicBrainz(link.trim().to_owned()))
            }
            Method::Tags => tag_choice(choices.kind, &self.tags.read()),
        })
    }
}

/// The match picker behind its own toggle.
#[component]
pub fn MatchPicker(props: MatchPickerProps) -> Element {
    let t = use_i18n();
    let draft = use_picker_draft();
    let on_load = props.on_load;
    let mut notice = props.notice;
    let item = props.item;
    let batch_label = props.batch_label;
    let load = use_open_handler(move || {
        let item = item.clone();
        let batch_label = batch_label.clone();
        async move {
            match on_load.call(item.clone()).await {
                Ok(choices) => {
                    draft.fill(choices, &item, batch_label.as_deref());
                    notice.set(None);
                    true
                }
                // A failed reopen still shows the list it loaded before.
                Err(message) => {
                    notice.set(Some(message));
                    draft.has_choices()
                }
            }
        }
    });

    let busy = props.busy;
    let on_choose = props.on_choose;
    let choices = draft.choices();
    let label = match &choices {
        Some(choices) => t.downloads_picker_matches_n(choices.candidates.len()),
        None => t.downloads_picker_matches().to_string(),
    };

    rsx! {
        Disclosure {
            label, on_open: load, look: DisclosureLook::Prominent, busy,
            more: props.more.map(|extra| rsx! {
                div { class: "mt-2 border-t border-beet-border-subtle pt-2",
                    div { class: "flex flex-wrap gap-2 items-center",
                        RowAction { busy, onclick: move |_| on_choose.call(ImportChoice::Auto), "{t.downloads_match_again()}" }
                        RowAction { busy, onclick: move |_| on_choose.call(ImportChoice::AsIs), "{t.downloads_current_tags()}" }
                        {extra}
                    }
                    {props.details}
                }
            }),
            if let Some(choices) = choices {
                PickerBody { draft, choices, busy, on_choose, on_change: move |()| notice.set(None) }
            }
        }
        PickerNotice { text: notice() }
    }
}

/// Whether the row itself asked, and not the same download on another list or an earlier visit.
#[derive(Clone, Copy)]
pub(super) struct AskedHere(pub CopyValue<bool>);

/// Why the last load or import failed. It is there before it has text, so it is read out.
#[component]
pub fn PickerNotice(
    text: Option<String>,
    /// Nothing went wrong.
    #[props(default)]
    quiet: bool,
) -> Element {
    let asked_here = try_use_context::<AskedHere>();
    let is_awaited = move || asked_here.is_none_or(|asked| *asked.0.peek());
    let tone = match quiet {
        true => "text-beet-text-secondary",
        false => "text-beet-crimson-text",
    };
    rsx! {
        p {
            class: if text.is_some() { "w-full mt-[10px] text-[13px] {tone} break-words" } else { "sr-only" },
            role: "status",
            aria_live: "polite",
            if let Some(text) = &text {
                span {
                    class: "block scroll-mb-[14px]",
                    onmounted: move |event| async move {
                        if is_awaited() {
                            reveal(event).await;
                        }
                    },
                    "{text}"
                }
            }
        }
    }
}

/// Only the visible method can submit.
#[component]
pub(super) fn PickerBody(
    draft: PickerDraft,
    choices: MatchChoices,
    busy: bool,
    /// Why the last choice was refused, where the client says so beside the buttons.
    #[props(default)]
    refusal: Option<String>,
    on_choose: Callback<ImportChoice>,
    /// Another choice than the last one is made.
    on_change: Callback<()>,
) -> Element {
    let t = use_i18n();
    let PickerDraft {
        mut method,
        mut picked,
        mut typed,
        tags,
        ..
    } = draft;
    // The drawer and Activity can show the same download at once.
    let group = dioxus::core::current_scope_id().0;
    let disabled = draft.choice().is_none();
    let held = use_held();
    let submit = use_callback(move |()| {
        if !busy && held.is_none() {
            if let Some(choice) = draft.choice() {
                on_choose.call(choice);
            }
        }
    });

    rsx! {
        fieldset {
            class: "mt-3 space-y-3 min-w-0 scroll-mb-4",
            disabled: busy,
            onmounted: reveal,
            div {
                class: "flex flex-wrap gap-x-4 border-b border-beet-border-default",
                role: "radiogroup",
                aria_label: t.downloads_picker_method(),
                for (mode, name) in [
                    (Method::Suggestions, t.downloads_picker_suggestions()),
                    (Method::MusicBrainz, t.downloads_picker_musicbrainz()),
                    (Method::Tags, t.downloads_picker_edit_tags()),
                ] {
                    if mode != Method::Suggestions || !choices.candidates.is_empty() {
                        label {
                            class: "relative flex items-center min-h-10 py-1 text-[13px] font-medium cursor-pointer border-b-2 border-transparent text-beet-text-secondary hover:text-beet-text-primary has-checked:text-beet-accent-text has-checked:border-beet-accent-text has-focus-visible:outline-2 has-focus-visible:outline-beet-accent-text",
                            input {
                                class: "sr-only",
                                r#type: "radio",
                                name: "method-{group}",
                                checked: method() == mode,
                                onchange: move |_| {
                                    method.set(mode);
                                    on_change.call(());
                                }
                            }
                            "{name}"
                        }
                    }
                }
            }
            if choices.candidates.is_empty() && !choices.missing_tags {
                p { class: "text-[13px] text-beet-text-secondary", "{t.downloads_picker_no_matches()}" }
            }
            match method() {
                Method::Suggestions => {
                    let candidates = &choices.candidates;
                    let mixed = candidates.windows(2).any(|p| p[0].data_source != p[1].data_source);
                    let keys: Vec<_> = candidates.iter().map(|c| (c.data_source.clone(), c.id.clone())).collect();
                    let selected = picked.read().as_ref().and_then(|p| keys.iter().position(|k| k == p));
                    rsx! {
                        ChoiceList {
                            class: "max-h-80 overflow-y-auto studio-scrollbar rounded-[8px] bg-beet-surface",
                            name: "matches-{group}",
                            label: t.downloads_picker_suggested(),
                            choices: candidates.iter().map(|c| choice_t(t, c, mixed)).collect(),
                            selected,
                            on_select: move |i: usize| {
                                picked.set(keys.get(i).cloned());
                                on_change.call(());
                            },
                        }
                    }
                },
                Method::MusicBrainz => rsx! {
                    label { class: "block text-[13px] text-beet-text-secondary space-y-1.5",
                        span { "{id_label(t, choices.kind)}" }
                        TextInput {
                            no_autocorrect: true,
                            placeholder: "",
                            aria_label: id_label(t, choices.kind),
                            value: typed(),
                            oninput: move |text| typed.set(text),
                            on_enter: move |_| submit.call(()),
                        }
                    }
                },
                Method::Tags => rsx! {
                    TagFields { kind: choices.kind, missing: choices.missing_tags, tags, submit }
                },
            }
            div {
                div { class: "flex flex-wrap items-center justify-end gap-2 max-sm:[&>button]:flex-1 max-sm:[&>button]:basis-full",
                    if choices.kind == MatchKind::Album {
                        RowAction {
                            busy,
                            held,
                            onclick: move |_| on_choose.call(ImportChoice::AsSingletons),
                            "{t.downloads_picker_import_singletons()}"
                        }
                    }
                    RowAction {
                        busy,
                        disabled,
                        held,
                        variant: RowActionVariant::Primary,
                        onclick: move |_| submit.call(()),
                        if method() == Method::Tags {
                            "{t.downloads_picker_tag_import()}"
                        } else {
                            "{t.downloads_picker_import_match()}"
                        }
                    }
                }
                PickerNotice { text: refusal }
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
                        false => Err(LOAD_FAILED.to_string()),
                    };
                    Box::pin(async move { result })
                        as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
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
        assert!(html.contains("Vesper Bells (Live)"), "{html}");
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
    fn versions_are_title_first_with_duration_and_localized_differences() {
        let mut candidate = track("MusicBrainz", "r1");
        candidate
            .differs
            .extend(["track_length".into(), "unrecognized_key".into()]);
        let c = choice(&candidate, false);
        assert_eq!(c.title, "Vesper Bells (Live)");
        assert_eq!(c.aside.as_deref(), Some("3:42"));
        assert_eq!(
            c.detail.as_deref(),
            Some("Marrow Choir · Live at Somewhere · 2019 · GB · choir version")
        );
        assert_eq!(c.note.as_deref(), Some("Differences · Duration, Title"));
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
        assert_eq!(c.detail.as_deref(), Some("Marrow Choir"));
        assert_eq!(c.note, None);
        assert_eq!(c.aside, None);
    }

    #[test]
    fn an_album_shows_how_the_files_fit_and_the_source_when_mixed() {
        let album = MatchCandidate {
            title: "Live at Somewhere".to_string(),
            differs: vec!["index".to_owned(), "tracks".to_owned()],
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
        assert_eq!(c.title, "Live at Somewhere");
        assert_eq!(c.note.as_deref(), Some("Differences · Track #, Tracks"));
        assert_eq!(
            c.detail.as_deref(),
            Some("Marrow Choir · 2019 · GB · 9 of 10 tracks · 1 file left behind · Discogs")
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
            Some("Marrow Choir · 10 tracks · 2 files left behind")
        );
    }

    #[test]
    fn picking_is_explicit_and_uses_the_source_and_id_after_reordering() {
        let list = [track("MusicBrainz", "r1"), track("MusicBrainz", "r2")];
        let picked = ("MusicBrainz".to_string(), "r2".to_string());
        assert_eq!(suggested_choice(&list, None), None);
        let choice = suggested_choice(&list, Some(&picked));
        assert_eq!(
            choice,
            Some(ImportChoice::Candidate {
                data_source: "MusicBrainz".to_string(),
                id: "r2".to_string(),
            })
        );
        assert_eq!(suggested_choice(&[list[1].clone()], Some(&picked)), choice);
    }

    #[test]
    fn tags_require_an_artist_and_the_right_title_for_the_import() {
        let mut tags = AsIsTagOverrides {
            artist: " Duo ".into(),
            title: " Solo ".into(),
            ..Default::default()
        };
        assert_eq!(tag_choice(MatchKind::Album, &tags), None);
        assert_eq!(
            tag_choice(MatchKind::Track, &tags),
            Some(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Duo".into(),
                title: "Solo".into(),
                ..Default::default()
            }))
        );
        tags.album = Some(" Live ".into());
        assert_eq!(
            tag_choice(MatchKind::Album, &tags),
            Some(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Duo".into(),
                album_artist: Some("Duo".into()),
                album: Some("Live".into()),
                ..Default::default()
            }))
        );
        tags.artist = " ".into();
        assert_eq!(tag_choice(MatchKind::Track, &tags), None);
        assert_eq!(tag_choice(MatchKind::Album, &tags), None);
    }

    #[test]
    fn a_pick_no_longer_listed_is_no_choice() {
        let list = [track("MusicBrainz", "r1")];
        let gone = ("MusicBrainz".to_string(), "r9".to_string());
        assert_eq!(suggested_choice(&list, Some(&gone)), None);
        let other_source = ("Discogs".to_string(), "r1".to_string());
        assert_eq!(suggested_choice(&list, Some(&other_source)), None);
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
                }) as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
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
    fn album_imports_show_prefilled_tag_form_and_allow_separate_tracks() {
        let mut picker = ToggleDriver::new(VirtualDom::new(|| {
            let notice = use_signal(|| None::<String>);
            let on_load: ChoicesLoader = Callback::new(move |_: String| {
                Box::pin(async move {
                    Ok(MatchChoices {
                        kind: MatchKind::Album,
                        candidates: vec![],
                        missing_tags: true,
                    })
                }) as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
            });
            rsx! {
                MatchPicker {
                    item: "album-dir",
                    busy: false,
                    on_load,
                    on_choose: |_| {},
                    notice,
                    batch_label: Some("Burial - Untrue".to_string()),
                }
            }
        }));
        picker.click();
        let html = picker.html();
        assert!(html.contains("Artist / Album Artist (required)"), "{html}");
        assert!(html.contains("Album title (required)"), "{html}");
        assert!(html.contains("Import tracks separately"), "{html}");
        assert!(!html.contains("Discard"), "{html}");
        assert!(html.contains("Tag &#38; Import As-Is"), "{html}");
        assert!(html.contains("inferred from filenames"), "{html}");
        assert!(html.contains("Burial"), "{html}");
        assert!(html.contains("Untrue"), "{html}");
    }
}
