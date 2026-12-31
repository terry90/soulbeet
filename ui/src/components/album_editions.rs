//! Picks one of the editions an album was released in.

use dioxus::prelude::*;
use shared::metadata::AlbumEdition;
use soulbeet_i18n::{format::format_short_iso_date, use_i18n};

use crate::components::search::country_name;
use crate::{IconCheck, IconLoader, IconX};

/// The date and the barcode of `edition`, where another one shows the same without them.
fn told_apart_by(edition: &AlbumEdition, all: &[AlbumEdition]) -> (Option<String>, Option<String>) {
    let shown = |it: &AlbumEdition| AlbumEdition {
        id: String::new(),
        release_group_id: None,
        date: None,
        barcode: None,
        ..it.clone()
    };
    let twins = || all.iter().filter(|it| it.id != edition.id && shown(it) == shown(edition));
    let date = edition.date.clone().filter(|_| twins().any(|twin| twin.date != edition.date));
    let is_same_day = twins().any(|twin| twin.date == edition.date);
    let barcode = edition.barcode.clone().filter(|_| is_same_day);
    (date, barcode)
}

#[derive(Props, PartialEq, Clone)]
pub struct AlbumEditionsPickerPanelProps {
    pub album_title: String,
    pub album_artist: String,
    #[props(default)]
    pub active_edition_id: Option<String>,
    pub editions: Vec<AlbumEdition>,
    #[props(default)]
    pub loading: bool,
    #[props(default)]
    pub error: Option<String>,
    pub on_select: EventHandler<AlbumEdition>,
    pub on_close: EventHandler<()>,
}

/// Presentational Album Edition Picker card showing each official audio pressing's
/// Title, Disambiguation, Year, Country, Format, and Track Count.
#[component]
pub fn AlbumEditionsPickerPanel(props: AlbumEditionsPickerPanelProps) -> Element {
    let t = use_i18n();
    let edition_count = props.editions.len();
    rsx! {
        div {
            class: "w-full max-w-2xl rounded-[16px] bg-beet-surface-low border border-beet-border-subtle shadow-2xl overflow-hidden flex flex-col max-h-[min(85dvh,100%)]",
            onclick: move |evt: MouseEvent| evt.stop_propagation(),

            // Header
            div { class: "px-5 py-4 border-b border-beet-border-subtle flex items-start justify-between gap-4 bg-beet-sunken/40",
                div { class: "min-w-0",
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text inline-block",
                        "{t.search_select_edition_upper()}"
                    }
                    h2 { class: "text-[18px] font-bold tracking-[-0.015em] text-beet-text-primary mt-1.5 truncate",
                        "{props.album_title}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5 [overflow-wrap:anywhere]",
                        if props.album_artist.trim().is_empty() {
                            "{t.search_select_edition_sub()}"
                        } else {
                            "{t.search_select_edition_artist_sub(&props.album_artist)}"
                        }
                    }
                }
                button {
                    r#type: "button",
                    aria_label: t.search_close_edition_aria(),
                    title: t.modal_close(),
                    class: "min-w-[36px] min-h-[36px] w-9 h-9 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                    onclick: move |_| props.on_close.call(()),
                    IconX { size: 18 }
                }
            }

            // Body
            div { class: "p-4 overflow-y-auto space-y-2.5",
                if props.loading {
                    div { class: "py-10 flex items-center justify-center gap-2.5 text-beet-text-tertiary text-[13px]",
                        IconLoader { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { "{t.search_loading_editions()}" }
                    }
                } else if let Some(ref err) = props.error {
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-4 py-3 text-[13px] text-beet-crimson-text",
                        "{err}"
                    }
                } else if props.editions.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-1",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "{t.search_no_editions_title()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary",
                            "{t.search_no_editions_body()}"
                        }
                    }
                } else {
                    div {
                        role: "listbox",
                        aria_label: t.search_available_editions_aria(),
                        class: "space-y-2",
                        for edition in props.editions.iter() {
                            {
                                let is_selected = props
                                    .active_edition_id
                                    .as_deref()
                                    .is_some_and(|aid| aid == edition.id);
                                let ed_click = edition.clone();
                                let (date, barcode) = told_apart_by(edition, &props.editions);
                                let year = date
                                    .map(|date| format_short_iso_date(t.0, &date))
                                    .or(edition.year.clone());
                                let track_label = t.player_track_count(u64::from(edition.track_count));
                                let card_cls = if is_selected {
                                    "bg-beet-leaf-surface/55 border-beet-leaf-solid/50"
                                } else {
                                    "bg-beet-surface hover:bg-beet-surface-high border-beet-border-subtle hover:border-beet-border-default"
                                };
                                rsx! {
                                    button {
                                        key: "ed-{edition.id}",
                                        r#type: "button",
                                        role: "option",
                                        aria_selected: if is_selected { "true" } else { "false" },
                                        class: "w-full text-left rounded-[12px] border p-3.5 transition-colors cursor-pointer {card_cls}",
                                        onclick: move |_| props.on_select.call(ed_click.clone()),
                                        div { class: "flex items-start justify-between gap-3",
                                            div { class: "min-w-0",
                                                p { class: "text-[14px] font-semibold text-beet-text-primary leading-snug break-words",
                                                    "{edition.title}"
                                                }
                                                if let Some(ref disambig) = edition.disambiguation {
                                                    p { class: "text-[12px] text-beet-accent-text mt-0.5 break-words",
                                                        "{disambig}"
                                                    }
                                                }
                                            }
                                            div { class: "flex items-center gap-1.5 shrink-0",
                                                if is_selected {
                                                    span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text tabular-nums-mono text-[10px] font-semibold uppercase tracking-wide",
                                                        IconCheck { size: 11 }
                                                        span { "{t.search_selected_badge()}" }
                                                    }
                                                }
                                                span { class: "inline-flex items-center px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary tabular-nums-mono text-[11px] font-semibold",
                                                    "{track_label}"
                                                }
                                            }
                                        }
                                        div { class: "flex flex-wrap items-center gap-1.5 mt-2.5",
                                            if let Some(yr) = year {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-secondary",
                                                    "{yr}"
                                                }
                                            }
                                            if let Some(ref country) = edition.country {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-secondary",
                                                    "{country_name(country, t)}"
                                                }
                                            }
                                            if let Some(ref fmt) = edition.format {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{fmt}"
                                                }
                                            }
                                            if let Some(barcode) = barcode {
                                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface border border-beet-border-subtle tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{t.search_edition_barcode(&barcode)}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Footer
            div { class: "px-5 py-3 border-t border-beet-border-subtle bg-beet-sunken/40 flex flex-wrap items-center justify-between gap-2 text-[11px] text-beet-text-tertiary",
                span { class: "tabular-nums-mono uppercase tracking-wide",
                    "{t.search_audio_editions_upper(edition_count as u64)}"
                }
                span { "{t.search_audio_only_note()}" }
            }
        }
    }
}

#[derive(Props, PartialEq, Clone)]
pub struct AlbumEditionsPickerModalProps {
    pub album_title: String,
    pub album_artist: String,
    #[props(default)]
    pub active_edition_id: Option<String>,
    pub editions: Vec<AlbumEdition>,
    #[props(default)]
    pub loading: bool,
    #[props(default)]
    pub error: Option<String>,
    pub on_select: EventHandler<AlbumEdition>,
    pub on_close: EventHandler<()>,
}

/// Modal wrapper around `AlbumEditionsPickerPanel` using native `<dialog>`
/// for browser focus trapping, `inert` background, Escape handling, and focus return.
#[component]
pub fn AlbumEditionsPickerModal(props: AlbumEditionsPickerModalProps) -> Element {
    let t = use_i18n();
    let dialog_id = "album-editions-picker-dialog";
    let shown = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(false)));
    let open = {
        let shown = shown.clone();
        move |_| {
            shown.set(true);
            document::eval(&format!(
                r#"const dialog = document.getElementById("{dialog_id}");
                if (dialog && !dialog.open) {{
                    window["{dialog_id}-return"] = document.activeElement;
                    dialog.showModal();
                }}"#
            ));
        }
    };
    {
        let shown = shown.clone();
        use_drop(move || {
            if shown.get() {
                document::eval(&format!(
                    r#"const dialog = document.getElementById("{dialog_id}");
                    if (dialog && dialog.open) dialog.close();
                    const back = window["{dialog_id}-return"];
                    delete window["{dialog_id}-return"];
                    back?.focus({{ preventScroll: true }});"#
                ));
            }
        });
    }

    rsx! {
        dialog {
            id: "{dialog_id}",
            aria_modal: "true",
            aria_label: t.search_select_edition_dialog_aria(),
            class: "m-0 h-full w-full max-h-none max-w-none bg-transparent text-beet-text-primary backdrop:bg-beet-sunken/75 backdrop:backdrop-blur-md",
            onmounted: open,
            oncancel: move |evt| {
                evt.prevent_default();
                props.on_close.call(());
            },
            div {
                class: "flex h-full w-full items-center justify-center pt-[calc(1rem+env(safe-area-inset-top,0px))] pb-[calc(1rem+env(safe-area-inset-bottom,0px))] pl-[calc(1rem+env(safe-area-inset-left,0px))] pr-[calc(1rem+env(safe-area-inset-right,0px))]",
                onclick: move |_| props.on_close.call(()),
                AlbumEditionsPickerPanel {
                    album_title: props.album_title,
                    album_artist: props.album_artist,
                    active_edition_id: props.active_edition_id,
                    editions: props.editions,
                    loading: props.loading,
                    error: props.error,
                    on_select: props.on_select,
                    on_close: props.on_close,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressings_that_look_the_same_are_told_apart_by_date_and_barcode() {
        let pressing = |id: &str, date: &str, barcode: Option<&str>| AlbumEdition {
            id: id.into(),
            title: "Salt Lines".into(),
            year: Some("1997".into()),
            country: Some("GB".into()),
            disambiguation: None,
            track_count: 12,
            format: Some("CD".into()),
            release_group_id: None,
            date: Some(date.into()),
            barcode: barcode.map(str::to_string),
        };
        let other = AlbumEdition { format: Some("Cassette".into()), ..pressing("4", "1997-05-21", Some("9")) };
        let all = [
            pressing("1", "1997-05-21", Some("0724")),
            pressing("2", "1997-05-21", None),
            pressing("3", "1997-06-16", Some("0731")),
            other,
        ];
        let told = |at: usize| told_apart_by(&all[at], &all);
        assert_eq!(told(0), (Some("1997-05-21".into()), Some("0724".into())));
        assert_eq!(told(1), (Some("1997-05-21".into()), None));
        assert_eq!(told(2), (Some("1997-06-16".into()), None), "the day is enough");
        assert_eq!(told(3), (None, None), "the format says it already");
    }
}
