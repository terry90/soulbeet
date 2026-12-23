use dioxus::prelude::*;
use shared::download::{AsIsTagOverrides, MatchKind};
use shared::matching::{ImportWay, MatchDraft};
use soulbeet_i18n::{use_i18n, Translator};

use super::super::focus;
use super::{edit_draft, ImportButton, Locks, PickerNotice};
use crate::{
    show_whole, ChangingWords, FieldLook, IconChevronDown, IconChevronUp, IconLink, IconMusic,
    IconPencil, TextInput,
};

/// The field or the fields of a way, with the button that imports it.
#[component]
pub(super) fn WayForm(
    item: String,
    way: ImportWay,
    draft: MatchDraft,
    /// The picker is about this way, so its button is the one that stands out.
    leads: bool,
    locks: Locks,
    working: bool,
    wide: bool,
    autofocus: bool,
    refusal: Option<String>,
    on_import: Callback<ImportWay>,
    on_change: Callback<()>,
) -> Element {
    let t = use_i18n();
    let kind = (draft.found.as_ref()).map_or(MatchKind::Album, |found| found.kind);
    let is_ready = draft.choice(way).is_some();
    let submit = use_callback(move |()| on_import.call(way));
    // The focus alone shows no more than the field, at the edge of the window without its button.
    let id = use_hook(|| format!("match-way-{}", dioxus::core::current_scope_id().0));
    use_effect({
        let id = id.clone();
        move || {
            if autofocus {
                show_whole(&id);
            }
        }
    });
    let hint = (draft.found.as_ref())
        .filter(|found| way == ImportWay::Tags && !leads && found.missing_tags)
        .map(|found| missing_tags_text(t, found.kind));
    let word = match way {
        ImportWay::Tags => t.downloads_picker_tag_import(),
        _ => t.downloads_picker_link_import(),
    };
    rsx! {
        div { id, class: if leads { "scroll-mb-[14px]" } else { "mt-[4px] mb-[12px]" },
            if let Some(hint) = hint {
                p { class: "mb-[12px] text-[13px] leading-[19px] text-beet-text-secondary", "{hint}" }
            }
            if way == ImportWay::Tags {
                TagFields { item: item.clone(), kind, tags: draft.tags.clone(), locked: locks.busy, wide, autofocus, submit, on_change }
            } else {
                Field {
                    label: match kind {
                        MatchKind::Album => t.downloads_picker_mb_release(),
                        MatchKind::Track => t.downloads_picker_mb_recording(),
                    },
                    value: draft.link.clone(),
                    locked: locks.busy,
                    autofocus,
                    is_code: true,
                    submit,
                    oninput: {
                        let item = item.clone();
                        move |text| {
                            edit_draft(&item, |draft| draft.link = text);
                            on_change.call(());
                        }
                    },
                }
            }
            ImportButton {
                word,
                leads,
                ready: is_ready,
                locks,
                working,
                wide,
                class: match (leads, wide) {
                    (false, _) => "mt-[12px]",
                    (true, false) => "mt-[14px]",
                    (true, true) => "mt-[16px]",
                },
                onclick: move |()| submit.call(()),
            }
            PickerNotice { text: refusal }
        }
    }
}

pub(super) fn missing_tags_text(t: Translator, kind: MatchKind) -> &'static str {
    match kind {
        MatchKind::Album => t.downloads_picker_album_missing_tags(),
        MatchKind::Track => t.downloads_picker_track_missing_tags(),
    }
}

#[component]
fn Field(
    label: &'static str,
    value: String,
    locked: bool,
    #[props(default)] autofocus: bool,
    /// No words, so a keyboard must not correct them.
    #[props(default)]
    is_code: bool,
    submit: Callback<()>,
    oninput: EventHandler<String>,
) -> Element {
    // The field keeps its own text. One that changed in another list gets a new field.
    let mut start = use_hook(|| CopyValue::new((0, value.clone())));
    let mut typed = use_hook(|| CopyValue::new(value.clone()));
    if *typed.peek() != value {
        let made = start.peek().0 + 1;
        start.set((made, value.clone()));
        typed.set(value);
    }
    let (made, starts_with) = start.peek().clone();
    // Only what is there when the picker opens takes the focus.
    let takes_focus = use_hook(|| autofocus) && made == 0;
    rsx! {
        label { class: "grid gap-[4px] content-start text-[13px] leading-[19px] text-beet-text-secondary",
            span { "{label}" }
            for made in [made] {
                TextInput {
                    key: "{made}",
                    look: FieldLook::Card,
                    no_autocorrect: is_code,
                    readonly: locked,
                    placeholder: "",
                    starts_with: starts_with.clone(),
                    oninput: move |text: String| {
                        typed.set(text.clone());
                        oninput.call(text);
                    },
                    on_enter: move |()| submit.call(()),
                    onmounted: move |e: MountedEvent| {
                        if takes_focus {
                            focus(Some(e.data()));
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn TagFields(
    item: String,
    kind: MatchKind,
    tags: AsIsTagOverrides,
    locked: bool,
    wide: bool,
    autofocus: bool,
    submit: Callback<()>,
    on_change: Callback<()>,
) -> Element {
    let t = use_i18n();
    let set = use_callback(
        move |(field, text): (fn(&mut AsIsTagOverrides) -> &mut String, String)| {
            edit_draft(&item, |draft| *field(&mut draft.tags) = text);
            on_change.call(());
        },
    );
    let (artist, album) = match kind {
        MatchKind::Album => (
            t.downloads_picker_artist_album_artist_req(),
            t.downloads_picker_album_title_req(),
        ),
        MatchKind::Track => (
            t.downloads_picker_artist_req(),
            t.downloads_picker_album_opt(),
        ),
    };
    rsx! {
        div { class: if wide { "grid grid-cols-2 gap-[12px]" } else { "grid gap-[12px]" },
            Field { label: artist, value: tags.artist, locked, autofocus, submit, oninput: move |text| set.call((|tags| &mut tags.artist, text)) }
            if kind == MatchKind::Track {
                Field { label: t.downloads_picker_title_req(), value: tags.title, locked, submit, oninput: move |text| set.call((|tags| &mut tags.title, text)) }
            }
            Field { label: album, value: tags.album.unwrap_or_default(), locked, submit, oninput: move |text| set.call((|tags| tags.album.get_or_insert_default(), text)) }
            Field { label: t.downloads_picker_year_opt(), value: tags.year.unwrap_or_default(), locked, submit, oninput: move |text| set.call((|tags| tags.year.get_or_insert_default(), text)) }
        }
    }
}

/// A line that unfolds what is below it.
#[component]
pub(super) fn FoldRow(
    label: String,
    /// None for a line that goes once it was pressed.
    open: Option<bool>,
    locked: bool,
    #[props(default)] class: &'static str,
    onclick: EventHandler,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "w-full min-h-[44px] flex items-center justify-between gap-[12px] text-left text-[14px] leading-[20px] font-medium text-beet-text-secondary not-aria-disabled:hover:text-beet-text-primary transition-colors cursor-pointer aria-disabled:cursor-wait {class}",
            aria_expanded: open,
            aria_disabled: locked,
            onclick: move |_| {
                if !locked {
                    onclick.call(());
                }
            },
            span { class: "min-w-0", "{label}" }
            // The arrow, not its icon, ends on the margin.
            if open == Some(true) {
                IconChevronUp { size: 16, class: "-mr-[3.4px]" }
            } else {
                IconChevronDown { size: 16, class: "-mr-[3.4px]" }
            }
        }
    }
}

/// The ways to import besides the one the picker is about.
#[component]
pub(super) fn OtherWays(
    item: String,
    draft: MatchDraft,
    locks: Locks,
    working: Option<ImportWay>,
    wide: bool,
    refusal: Option<String>,
    on_import: Callback<ImportWay>,
    on_change: Callback<()>,
) -> Element {
    let t = use_i18n();
    let is_album = (draft.found.as_ref()).is_some_and(|found| found.kind == MatchKind::Album);
    rsx! {
        div { class: "pb-[8px] flex flex-col gap-[4px]",
            for way in draft.other_ways() {
                {
                    let is_open = draft.open_way == Some(way);
                    let refusal = refusal.clone().filter(|_| draft.asked == Some(way));
                    let (icon, name, hint) = match way {
                        ImportWay::Tags => (
                            rsx! { IconPencil { size: 20 } },
                            t.downloads_picker_edit_tags(),
                            if is_album { t.downloads_picker_edit_tags_hint() } else { t.downloads_picker_edit_tags_hint_song() },
                        ),
                        ImportWay::Separately => (
                            rsx! { IconMusic { size: 20 } },
                            t.downloads_picker_import_singletons(),
                            t.downloads_picker_import_singletons_hint(),
                        ),
                        _ => (
                            rsx! { IconLink { size: 20 } },
                            t.downloads_picker_use_link(),
                            if is_album { t.downloads_picker_use_link_hint() } else { t.downloads_picker_use_link_hint_song() },
                        ),
                    };
                    let item = item.clone();
                    let opens = way != ImportWay::Separately;
                    let is_working = working == Some(way);
                    // What only opens a form works without a connection.
                    let waits = locks.held_back && !opens;
                    let locked = locks.busy || waits;
                    rsx! {
                        div { key: "{way:?}",
                            button {
                                r#type: "button",
                                class: "w-full min-h-[44px] grid grid-cols-[20px_minmax(0,1fr)_auto] gap-x-[24px] items-center py-[6px] pl-[12px] text-left text-beet-text-secondary not-aria-disabled:hover:text-beet-text-primary transition-colors cursor-pointer aria-disabled:cursor-wait",
                                class: if waits && !is_working { "aria-disabled:opacity-50" },
                                aria_expanded: opens.then_some(is_open),
                                aria_busy: (!opens).then_some(is_working),
                                aria_disabled: locked,
                                onclick: {
                                    let item = item.clone();
                                    move |_| match (locked, opens) {
                                        (true, _) => {}
                                        (false, true) => edit_draft(&item, |draft| draft.toggle_way(way)),
                                        (false, false) => on_import.call(way),
                                    }
                                },
                                {icon}
                                span { class: "min-w-0",
                                    span { class: "block text-[14px] leading-[20px] font-medium text-beet-text-primary",
                                        if opens {
                                            "{name}"
                                        } else {
                                            ChangingWords {
                                                words: vec![name.to_string()],
                                                working: t.downloads_importing(),
                                                showing: if is_working { t.downloads_importing() } else { name },
                                                align: "justify-items-start",
                                            }
                                        }
                                    }
                                    span { class: "block text-[12px] leading-[17px] text-beet-text-secondary", "{hint}" }
                                }
                                if opens && is_open {
                                    IconChevronUp { size: 16, class: "-mr-[3.4px]" }
                                } else if opens {
                                    IconChevronDown { size: 16, class: "-mr-[3.4px]" }
                                }
                            }
                            if opens && is_open {
                                WayForm {
                                    item: item.clone(),
                                    way,
                                    draft: draft.clone(),
                                    leads: false,
                                    locks,
                                    working: is_working,
                                    wide,
                                    autofocus: false,
                                    refusal,
                                    on_import,
                                    on_change,
                                }
                            } else {
                                // Under the words of the line, which is the button.
                                div {
                                    class: "pl-[56px]",
                                    class: if refusal.is_some() { "-mt-[8px]" },
                                    PickerNotice { text: refusal.clone() }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
