//! Importing a folder that is already on the server.

use super::*;
use crate::{use_i18n, ChangingWords, FieldLook, IconFolder, TextInput};

const PATH: &str = "first-songs-folder-path";
const PATH_MISSING: &str = "first-songs-folder-path-missing";

/// Normalizes an external folder path; whitespace-only input returns `None`.
fn normalize_external_folder_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Enforces `TagAndOrganize` whenever importing from an external folder outside the personal library.
fn effective_disk_mode(
    chosen: LibraryImportMode,
    using_external_folder: bool,
) -> LibraryImportMode {
    if using_external_folder {
        LibraryImportMode::TagAndOrganize
    } else {
        chosen
    }
}

fn disk_mode_radio_id(mode: LibraryImportMode) -> &'static str {
    match mode {
        LibraryImportMode::TagAndOrganize => "onboarding-disk-mode-organize",
        LibraryImportMode::TagInPlace => "onboarding-disk-mode-inplace",
        LibraryImportMode::RegisterAsIs => "onboarding-disk-mode-asis",
        LibraryImportMode::EnrichInPlace => "onboarding-disk-mode-enrich",
    }
}

const ORDER: [LibraryImportMode; 3] = [
    LibraryImportMode::RegisterAsIs,
    LibraryImportMode::TagInPlace,
    LibraryImportMode::TagAndOrganize,
];

/// Steps between enabled disk import modes for radiogroup arrow-key navigation.
fn step_disk_mode(current: LibraryImportMode, forward: bool) -> LibraryImportMode {
    let idx = ORDER.iter().position(|&m| m == current).unwrap_or(0);
    let next_idx = if forward {
        (idx + 1) % ORDER.len()
    } else {
        (idx + ORDER.len() - 1) % ORDER.len()
    };
    ORDER[next_idx]
}

/// What was chosen and typed for a folder import. Held by the guide, so that a look at another way
/// loses nothing.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct DiskDraft {
    mode: Signal<LibraryImportMode>,
    external: Signal<bool>,
    path: Signal<String>,
    path_missing: Signal<bool>,
}

impl DiskDraft {
    pub(super) fn use_new() -> Self {
        Self {
            mode: use_signal(|| LibraryImportMode::RegisterAsIs),
            external: use_signal(|| false),
            path: use_signal(String::new),
            path_missing: use_signal(|| false),
        }
    }

    /// Whether the path of another folder stands in its field.
    pub(super) fn has_path(self) -> bool {
        (self.external)() && !self.path.read().trim().is_empty()
    }
}

#[component]
pub(super) fn DiskPanel(
    draft: DiskDraft,
    bundled: bool,
    folder: GuideFolder,
    on_disk: Option<EventHandler<DiskImportRequest>>,
    on_settings: EventHandler<GuideSettings>,
) -> Element {
    let t = use_i18n();
    let DiskDraft {
        mut mode,
        mut external,
        mut path,
        mut path_missing,
    } = draft;
    let other_folder = external();
    let shown_mode = effective_disk_mode(mode(), other_folder);
    let has_folder = matches!(folder, GuideFolder::Set(_));
    let compose_path = match &folder {
        GuideFolder::Set(path) if bundled && !other_folder && path.starts_with("/music/") => {
            Some(format!(".{path}"))
        }
        _ => None,
    };

    rsx! {
        p { class: "mt-[4px] text-[13px] leading-[19.5px] text-beet-text-secondary break-words",
            if let Some(path) = &compose_path {
                "{t.home_onboarding_compose_folder(path)}"
            } else {
                "{t.home_onboarding_disk_lead()}"
            }
        }
        div { class: "mt-[16px] flex min-w-0 flex-col gap-[12px] rounded-[12px] border border-beet-border-default bg-beet-sunken p-[14px] @min-[600px]:flex-row @min-[600px]:flex-wrap @min-[600px]:items-center @min-[600px]:justify-between",
            match &folder {
                GuideFolder::Set(folder) => rsx! {
                    div { class: "flex min-w-0 items-center gap-[12px] @min-[600px]:flex-[1_1_12rem]",
                        IconFolder { size: 18, class: "text-beet-gold" }
                        span { class: "min-w-0 tabular-nums-mono text-[13px] leading-[18px] text-beet-text-primary break-all", "{folder}" }
                    }
                    div { class: BUTTONS,
                        button {
                            r#type: "button",
                            class: "{PILL} {PRIMARY}",
                            onclick: move |_| {
                                let source_path = if other_folder {
                                    normalize_external_folder_path(&path.peek())
                                } else {
                                    None
                                };
                                if other_folder && source_path.is_none() {
                                    path_missing.set(true);
                                    focus_element_by_id(PATH);
                                    return;
                                }
                                // The scan finds out whether a typed folder lies outside the library.
                                if let Some(on_disk) = on_disk {
                                    on_disk.call(DiskImportRequest { mode: *mode.peek(), source_path });
                                }
                            },
                            "{t.home_onboarding_disk_scan_btn()}"
                        }
                        button {
                            r#type: "button",
                            class: "{PILL} {SECONDARY}",
                            onclick: move |_| {
                                external.set(!other_folder);
                                path_missing.set(false);
                            },
                            ChangingWords {
                                words: vec![
                                    t.home_onboarding_disk_use_personal_folder().to_string(),
                                    t.home_onboarding_disk_other_folder().to_string(),
                                ],
                                showing: if other_folder {
                                    t.home_onboarding_disk_use_personal_folder()
                                } else {
                                    t.home_onboarding_disk_other_folder()
                                },
                            }
                        }
                    }
                },
                GuideFolder::Unknown => rsx! {
                    p { role: "status", class: "text-[13px] leading-[18px] text-beet-text-secondary", "{t.modal_loading()}" }
                },
                GuideFolder::Missing => rsx! {
                    div { class: "flex min-w-0 items-center gap-[12px] @min-[600px]:flex-[1_1_12rem]",
                        IconFolder { size: 18, class: "text-beet-text-tertiary" }
                        span { class: "min-w-0 text-[13px] leading-[18px] text-beet-text-secondary break-words",
                            "{t.home_onboarding_disk_folder_unset()}"
                        }
                    }
                    button {
                        r#type: "button",
                        class: "{PILL} {PRIMARY}",
                        onclick: move |_| on_settings.call(GuideSettings::Library),
                        "{t.home_onboarding_disk_configure_folder()}"
                    }
                },
            }
        }
        p {
            id: PATH_MISSING,
            role: "alert",
            hidden: compose_path.is_some(),
            class: "mt-[4px] min-h-[18px] text-[13px] leading-[18px] text-beet-crimson-text break-words",
            if path_missing() {
                "{t.home_onboarding_disk_empty_external_hint()}"
            }
        }
        if has_folder && other_folder {
            div { class: "mt-[8px] mb-[16px] min-w-0",
                TextInput {
                    id: PATH,
                    look: FieldLook::Tall,
                    no_autocorrect: true,
                    aria_label: t.home_onboarding_disk_external_aria(),
                    placeholder: t.home_onboarding_disk_external_placeholder(),
                    invalid: path_missing(),
                    described_by: PATH_MISSING,
                    value: path(),
                    oninput: move |text| {
                        path.set(text);
                        if *path_missing.peek() {
                            path_missing.set(false);
                        }
                    },
                }
                p { class: "mt-[8px] text-[13px] leading-[18px] text-beet-text-tertiary break-words",
                    "{t.home_onboarding_disk_external_hint()}"
                }
            }
        }
        // The review dialog already offers every mode. Start with untouched
        // files and let the first listener make this decision only once.
        if compose_path.is_none() {
            div {
                role: "radiogroup",
                aria_label: "{t.home_onboarding_disk_mode_aria()}",
                class: "mt-[4px] grid min-w-0 grid-cols-1 gap-[8px] @min-[600px]:grid-cols-3",
                for option in ORDER {
                    DiskModeRadioCard {
                        key: "{disk_mode_radio_id(option)}",
                        id: disk_mode_radio_id(option).to_string(),
                        selected: shown_mode == option,
                        disabled: other_folder && option != LibraryImportMode::TagAndOrganize,
                        title: match option {
                            LibraryImportMode::TagInPlace => t.home_onboarding_disk_mode_inplace_title(),
                            LibraryImportMode::TagAndOrganize => t.home_onboarding_disk_mode_organize_title(),
                            _ => t.home_onboarding_disk_mode_asis_title(),
                        }.to_string(),
                        description: match option {
                            LibraryImportMode::TagInPlace => t.home_onboarding_disk_mode_inplace_desc(),
                            LibraryImportMode::TagAndOrganize if other_folder => t.home_onboarding_disk_external_mode(),
                            LibraryImportMode::TagAndOrganize => t.home_onboarding_disk_mode_organize_desc(),
                            _ => t.home_onboarding_disk_mode_asis_desc(),
                        }.to_string(),
                        badge: (option == LibraryImportMode::RegisterAsIs && !other_folder)
                            .then(|| t.home_onboarding_disk_default_badge().to_string()),
                        on_select: move |_| {
                            if !*external.peek() {
                                mode.set(option);
                            }
                        },
                        on_step: move |forward| {
                            if *external.peek() {
                                return;
                            }
                            let next = step_disk_mode(option, forward);
                            mode.set(next);
                            focus_element_by_id(disk_mode_radio_id(next));
                        },
                    }
                }
            }
            p { class: "mt-[16px] text-[13px] leading-[18px] text-beet-text-tertiary break-words",
                match &folder {
                    GuideFolder::Set(folder) => t.home_onboarding_disk_empty_hint(folder),
                    _ => t.home_onboarding_disk_empty_hint_generic().to_string(),
                }
            }
        }
    }
}

#[component]
fn DiskModeRadioCard(
    id: String,
    selected: bool,
    disabled: bool,
    title: String,
    description: String,
    #[props(default)] badge: Option<String>,
    on_select: EventHandler<()>,
    on_step: EventHandler<bool>,
) -> Element {
    let card_cls = if disabled {
        "bg-beet-sunken/40 border-beet-border-subtle opacity-45 cursor-not-allowed"
    } else if selected {
        "bg-beet-surface border-beet-gold/55 cursor-pointer"
    } else {
        "bg-beet-sunken/60 border-beet-border-subtle hover:border-beet-border-default hover:bg-beet-surface/60 cursor-pointer"
    };
    let dot_cls = if selected {
        "border-beet-gold bg-beet-gold"
    } else {
        "border-beet-border-strong bg-transparent"
    };

    rsx! {
        button {
            id: "{id}",
            r#type: "button",
            role: "radio",
            aria_checked: "{selected}",
            aria_disabled: "{disabled}",
            disabled: disabled,
            tabindex: if selected { "0" } else { "-1" },
            class: "flex flex-col items-start gap-[8px] text-left rounded-[12px] border p-[14px] transition-colors duration-150 min-w-0 {card_cls}",
            onclick: move |_| {
                if !disabled {
                    on_select.call(());
                }
            },
            onkeydown: move |evt: KeyboardEvent| {
                if disabled {
                    return;
                }
                match evt.key() {
                    Key::ArrowRight | Key::ArrowDown => {
                        evt.prevent_default();
                        on_step.call(true);
                    }
                    Key::ArrowLeft | Key::ArrowUp => {
                        evt.prevent_default();
                        on_step.call(false);
                    }
                    _ => {}
                }
            },
            div { class: "flex flex-wrap items-center justify-between gap-[8px] w-full min-w-0",
                div { class: "flex items-center gap-[8px] min-w-0",
                    span {
                        "aria-hidden": "true",
                        class: "size-[14px] rounded-full border-2 shrink-0 flex items-center justify-center transition-colors {dot_cls}",
                        if selected {
                            span { class: "size-[6px] rounded-full bg-beet-sunken" }
                        }
                    }
                    span { class: "font-display text-[13px] font-semibold leading-[1.3] text-beet-text-primary min-w-0 break-words",
                        "{title}"
                    }
                }
                if let Some(badge_text) = badge {
                    span { class: "inline-flex items-center px-[8px] py-[2px] rounded-full bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold leading-[1.2] max-w-full break-words",
                        "{badge_text}"
                    }
                }
            }
            p { class: "text-[12px] leading-[1.45] text-beet-text-secondary break-words",
                "{description}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_disk_mode_forces_organize_for_external_folder() {
        assert_eq!(
            effective_disk_mode(LibraryImportMode::TagInPlace, true),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            effective_disk_mode(LibraryImportMode::RegisterAsIs, true),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            effective_disk_mode(LibraryImportMode::TagInPlace, false),
            LibraryImportMode::TagInPlace
        );
        assert_eq!(
            effective_disk_mode(LibraryImportMode::RegisterAsIs, false),
            LibraryImportMode::RegisterAsIs
        );
    }

    #[test]
    fn normalize_external_folder_path_trims_and_rejects_blank() {
        assert_eq!(normalize_external_folder_path(""), None);
        assert_eq!(normalize_external_folder_path("   \t\n "), None);
        assert_eq!(
            normalize_external_folder_path("  /mnt/incoming/music  "),
            Some("/mnt/incoming/music".to_string())
        );
    }

    #[test]
    fn arrow_keys_walk_the_choices_in_a_ring() {
        use LibraryImportMode::*;
        assert_eq!(step_disk_mode(RegisterAsIs, true), TagInPlace);
        assert_eq!(step_disk_mode(RegisterAsIs, false), TagAndOrganize);
        assert_eq!(step_disk_mode(TagAndOrganize, true), RegisterAsIs);
    }
}
